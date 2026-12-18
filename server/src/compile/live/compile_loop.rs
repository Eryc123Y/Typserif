use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::watch;

use super::changes::{self, ChangeCounts};
use super::drawing::{self, LiveInput};
use super::inputs::{self, Drafts, LiveBase, Prepared, Texts};
use super::pages::{self, DrawnPages};
use super::session::{PreviewState, Snapshot};
use super::shared_compiles::{self, CompiledPages, RenderOutcome, SharedCompiles};
use super::thumbnails::{sleep_until, ThumbnailSaver};
use super::{LiveTarget, Viewer};
use crate::compile::handlers::{single_error, Diagnostic};
use crate::compile::prepared_files::SourceCache;
use crate::compile::render::RenderFailure;
use crate::metrics::{self, Metric};
use crate::AppState;

const BUSY_RETRY: Duration = Duration::from_secs(1);
const LATEX_SETTLE: Duration = Duration::from_millis(1500);
const BASE_MAX_AGE: Duration = Duration::from_secs(15);
const FAILED_BASE_MAX_AGE: Duration = Duration::from_secs(1);

enum Step {
    Published,
    Busy,
    AccessChanged,
}

pub struct CompileLoop {
    state: AppState,
    target: LiveTarget,
    viewer: Viewer,
    states: watch::Sender<PreviewState>,
    changes: watch::Receiver<ChangeCounts>,
    drafts: watch::Receiver<Option<Drafts>>,
    base: Option<LiveBase>,
    drawings: BTreeSet<String>,
    seen_files: u64,
    sources: SourceCache,
    drawn: DrawnPages,
    shared: Arc<SharedCompiles>,
    latest: Option<Arc<Snapshot>>,
    version: u64,
    pages_version: u64,
    thumbnail: ThumbnailSaver,
}

impl CompileLoop {
    pub fn new(
        state: &AppState,
        target: &LiveTarget,
        viewer: &Viewer,
        states: watch::Sender<PreviewState>,
        drafts: watch::Receiver<Option<Drafts>>,
    ) -> Self {
        Self {
            state: state.clone(),
            target: target.clone(),
            viewer: viewer.clone(),
            states,
            changes: changes::subscribe(target),
            drafts,
            base: None,
            drawings: BTreeSet::new(),
            seen_files: 0,
            sources: SourceCache::default(),
            drawn: HashMap::new(),
            shared: shared_compiles::for_target(target),
            latest: None,
            version: 0,
            pages_version: 0,
            thumbnail: ThumbnailSaver::default(),
        }
    }

    pub async fn run(mut self) {
        let viewer = self.viewer.clone();
        loop {
            let files = self.changes.borrow_and_update().files;
            if files != self.seen_files {
                self.seen_files = files;
                self.base = None;
            }
            let drafts = self.drafts.borrow_and_update().clone();
            match viewer.scoped(self.compile(drafts)).await {
                Step::AccessChanged => {
                    self.states.send_replace(PreviewState::AccessChanged);
                    return;
                }
                Step::Busy => {
                    tokio::time::sleep(BUSY_RETRY).await;
                    continue;
                }
                Step::Published => {}
            }
            if !self.wait_for_change().await {
                return;
            }
        }
    }

    async fn compile(&mut self, drafts: Option<Drafts>) -> Step {
        let started = Instant::now();
        let kept_texts = self.texts_for_kept_base(drafts.clone()).await;
        let reloaded = kept_texts.is_none();
        let texts = match kept_texts {
            Some(texts) => texts,
            None => match self.load_base(drafts.clone()).await {
                Some(texts) => texts,
                None => return Step::AccessChanged,
            },
        };
        let mut load_time = started.elapsed();
        let mut result = self.render(texts).await;

        if let Some(asked) = self.drawings_to_add(&result) {
            self.drawings = asked;
            let reload_started = Instant::now();
            let Some(texts) = self.load_base(drafts.clone()).await else {
                return Step::AccessChanged;
            };
            load_time += reload_started.elapsed();
            result = self.render(texts).await;
        }
        if let RenderOutcome::Pages(live) = &result {
            self.drawings = live.drawings.iter().cloned().collect();
        }

        let base_is_old = self.base.as_ref().is_some_and(|base| base.age() > FAILED_BASE_MAX_AGE);
        let input_missing = matches!(&result, RenderOutcome::Failed(errors) if errors.missing_input);
        if input_missing && !reloaded && base_is_old {
            let reload_started = Instant::now();
            let Some(texts) = self.load_base(drafts).await else {
                return Step::AccessChanged;
            };
            load_time += reload_started.elapsed();
            result = self.render(texts).await;
        }

        let failed = !matches!(result, RenderOutcome::Pages(_));
        match result {
            RenderOutcome::Busy => return Step::Busy,
            RenderOutcome::Failed(errors) => self.publish_errors(errors.diagnostics.clone()),
            RenderOutcome::Pages(live) => self.publish_pages(live),
        }
        metrics::record(Metric::LivePreviewLoad, load_time, false);
        metrics::record(Metric::LivePreviewUpdate, started.elapsed(), failed);
        Step::Published
    }

    fn drawings_to_add(&self, result: &RenderOutcome) -> Option<BTreeSet<String>> {
        let (RenderOutcome::Pages(live), Some(base)) = (result, &self.base) else {
            return None;
        };
        let asked: BTreeSet<String> = live.drawings.iter().cloned().collect();
        (!asked.is_subset(&base.drawings)).then_some(asked)
    }

    async fn texts_for_kept_base(&self, drafts: Option<Drafts>) -> Option<Texts> {
        let base = self.base.as_ref().filter(|base| base.age() < BASE_MAX_AGE)?;
        let texts = base.current_texts(&self.state, drafts).await;
        base.still_matches(&texts).then_some(texts)
    }

    async fn load_base(&mut self, drafts: Option<Drafts>) -> Option<Texts> {
        let previous = self.base.take();
        let (base, texts) = inputs::load(&self.state, &self.target, &self.viewer, drafts, &self.drawings, previous).await?;
        self.base = Some(base);
        Some(texts)
    }

    async fn render(&mut self, texts: Texts) -> RenderOutcome {
        let Some(base) = &self.base else {
            return RenderOutcome::from_failure(RenderFailure::Stopped);
        };
        let input_key = base.input_key(&texts);
        let compile = || compile_pages(base.entrypoint.clone(), base.with_texts(texts), self.sources.clone(), self.drawn.clone());
        let outcome = self.shared.run(input_key, compile).await;
        if let RenderOutcome::Pages(live) = &outcome {
            self.drawn = live.drawn.clone();
        }
        outcome
    }

    fn entrypoint(&self) -> String {
        self.base.as_ref().map(|base| base.entrypoint.clone()).unwrap_or_default()
    }

    fn publish_pages(&mut self, live: Arc<CompiledPages>) {
        let thumbnail_target = self.base.as_ref().and_then(|base| base.thumbnail.clone());
        if let (Some(target), Some(first_page)) = (thumbnail_target, live.pages.first()) {
            self.thumbnail.offer(target, &first_page.svg);
        }
        let unchanged_pages = self.latest.as_ref().filter(|latest| pages::same_pages(&latest.pages, &live.pages)).map(|latest| latest.pages.clone());
        let pages = unchanged_pages.unwrap_or_else(|| {
            self.pages_version += 1;
            live.pages.clone()
        });
        self.publish(Snapshot {
            version: 0,
            pages_version: self.pages_version,
            entrypoint: self.entrypoint(),
            pages,
            stats: Some(live.stats.clone()),
            notes: live.notes.clone(),
            errors: Vec::new(),
            compiled: live.compiled.clone(),
        });
    }

    fn publish_errors(&mut self, errors: Vec<Diagnostic>) {
        let previous = self.latest.clone();
        self.publish(Snapshot {
            version: 0,
            pages_version: self.pages_version,
            entrypoint: self.entrypoint(),
            pages: previous.as_ref().map(|latest| latest.pages.clone()).unwrap_or_default(),
            stats: previous.as_ref().and_then(|latest| latest.stats.clone()),
            notes: previous.as_ref().and_then(|latest| latest.notes.clone()),
            errors,
            compiled: previous.as_ref().and_then(|latest| latest.compiled.clone()),
        });
    }

    fn publish(&mut self, mut snapshot: Snapshot) {
        self.version += 1;
        snapshot.version = self.version;
        let snapshot = Arc::new(snapshot);
        self.latest = Some(snapshot.clone());
        self.states.send_replace(PreviewState::Ready(snapshot));
    }

    async fn wait_for_change(&mut self) -> bool {
        loop {
            let due = self.thumbnail.due();
            tokio::select! {
                changed = self.changes.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                    break;
                }
                changed = self.drafts.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                    break;
                }
                _ = sleep_until(due) => self.thumbnail.save(&self.state).await,
            }
        }
        let delay = if self.base.as_ref().is_some_and(LiveBase::is_latex) { LATEX_SETTLE } else { super::policy::compile_delay() };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        true
    }
}

async fn compile_pages(entrypoint: String, prepared: Prepared, sources: SourceCache, drawn: DrawnPages) -> Result<RenderOutcome, RenderOutcome> {
    let result = match prepared {
        Prepared::Typst(files) => drawing::compile(LiveInput { entrypoint, files, sources }, drawn.keys().copied().collect()).await,
        Prepared::Latex(input) => drawing::compile_latex(input).await,
    };
    let live = match result {
        Ok(live) => live,
        Err(failure) if RenderOutcome::is_reusable(&failure) => return Ok(RenderOutcome::from_failure(failure)),
        Err(failure) => return Err(RenderOutcome::from_failure(failure)),
    };
    let pages = live.pages;
    let Ok((entries, drawn)) = tokio::task::spawn_blocking(move || pages::assemble(pages, drawn)).await else {
        return Err(RenderOutcome::Failed(Arc::new(shared_compiles::CompileErrors {
            missing_input: false,
            diagnostics: single_error("Compilation stopped unexpectedly"),
        })));
    };
    Ok(RenderOutcome::Pages(Arc::new(CompiledPages {
        pages: Arc::new(entries),
        drawn,
        stats: live.stats,
        notes: live.notes,
        compiled: live.compiled.map(Arc::new),
        drawings: live.drawings,
    })))
}
