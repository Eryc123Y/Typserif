use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use tokio::sync::OnceCell;

use super::pages::{DrawnPages, PageEntry};
use super::LiveTarget;
use crate::compile::compiler::{CompiledDocument, DocumentStats};
use crate::compile::handlers::{failure_diagnostics, Diagnostic};
use crate::compile::render::RenderFailure;
use crate::compile::speaker_notes::Note;

const RECENT_COMPILES: usize = 4;
const MISSING_INPUT_MESSAGES: [&str; 4] = ["file not found", "failed to load file", "package not found", "package found, but version"];

pub struct CompiledPages {
    pub pages: Arc<Vec<Arc<PageEntry>>>,
    pub drawn: DrawnPages,
    pub stats: DocumentStats,
    pub notes: Option<Vec<Option<Note>>>,
    pub compiled: Option<Arc<CompiledDocument>>,
    pub drawings: Vec<String>,
}

pub struct CompileErrors {
    pub missing_input: bool,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone)]
pub enum RenderOutcome {
    Pages(Arc<CompiledPages>),
    Failed(Arc<CompileErrors>),
    Busy,
}

impl RenderOutcome {
    pub fn from_failure(failure: RenderFailure) -> Self {
        if matches!(failure, RenderFailure::Busy) {
            return Self::Busy;
        }
        let from_typst = matches!(failure, RenderFailure::Typst(_));
        let diagnostics = failure_diagnostics(failure);
        let missing_input = from_typst && diagnostics.iter().any(|diagnostic| is_missing_input(&diagnostic.message));
        Self::Failed(Arc::new(CompileErrors { missing_input, diagnostics }))
    }

    pub fn is_reusable(failure: &RenderFailure) -> bool {
        !matches!(failure, RenderFailure::Busy | RenderFailure::Stopped)
    }
}

fn is_missing_input(message: &str) -> bool {
    MISSING_INPUT_MESSAGES.iter().any(|start| message.starts_with(start))
}

type CompileSlot = Arc<OnceCell<RenderOutcome>>;

#[derive(Default)]
pub struct SharedCompiles {
    recent: Mutex<VecDeque<(u128, CompileSlot)>>,
}

static TARGETS: LazyLock<Mutex<HashMap<LiveTarget, Weak<SharedCompiles>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn for_target(target: &LiveTarget) -> Arc<SharedCompiles> {
    let mut targets = TARGETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(existing) = targets.get(target).and_then(Weak::upgrade) {
        return existing;
    }
    targets.retain(|_, shared| shared.strong_count() > 0);
    let shared = Arc::new(SharedCompiles::default());
    targets.insert(target.clone(), Arc::downgrade(&shared));
    shared
}

impl SharedCompiles {
    fn slot(&self, input_key: u128) -> CompileSlot {
        let mut recent = self.recent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, slot)) = recent.iter().find(|(key, _)| *key == input_key) {
            return slot.clone();
        }
        let slot = CompileSlot::default();
        recent.push_back((input_key, slot.clone()));
        while recent.len() > RECENT_COMPILES {
            recent.pop_front();
        }
        slot
    }

    pub async fn run<F, Fut>(&self, input_key: u128, compile: F) -> RenderOutcome
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<RenderOutcome, RenderOutcome>>,
    {
        let slot = self.slot(input_key);
        match slot.get_or_try_init(compile).await {
            Ok(outcome) => outcome.clone(),
            Err(outcome) => outcome,
        }
    }
}
