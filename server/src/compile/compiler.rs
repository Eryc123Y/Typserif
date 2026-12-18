use crate::compile::positions;
use crate::compile::speaker_notes::Note;
use crate::compile::world::{MemoryWorld, TodayAnswer, UsedResources};
use crate::drive::drawing_images::{DrawingSource, REQUEST_LABEL};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use typst::diag::{SourceDiagnostic, Warned};
use typst::format::Complete;
use typst::layout::{Frame, FrameItem};
use typst::utils::Scalar;
use typst::model::Document;
use typst_html::{HtmlDocument, HtmlOptions};
use typst_layout::PagedDocument;
use typst_pdf::{pdf, PdfOptions};
use typst_render::{render, PngFormat, RenderOptions};
use typst_svg::{SvgFormat, SvgOptions};

pub struct Preview {
    pub svgs: Vec<String>,
    pub thumbnail: String,
    pub stats: DocumentStats,
    pub notes: Option<Vec<Option<Note>>>,
    pub outside_dependencies: Option<Vec<TodayAnswer>>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct DocumentStats {
    pub pages: usize,
    pub words: usize,
    pub characters: usize,
    pub characters_excluding_spaces: usize,
}

pub(crate) fn extract_stats(doc: &PagedDocument) -> DocumentStats {
    let mut text = String::new();
    let pages = doc.pages().len();
    for page in doc.pages() {
        extract_frame_text(&page.frame, &mut text);
    }

    let words = text.split_whitespace().count();
    let characters = text.chars().count();
    let characters_excluding_spaces = text.chars().filter(|c| !c.is_whitespace()).count();

    DocumentStats {
        pages,
        words,
        characters,
        characters_excluding_spaces,
    }
}

fn extract_frame_text(frame: &Frame, text: &mut String) {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Text(text_item) => {
                text.push_str(&text_item.text);
                text.push(' ');
            }
            FrameItem::Group(group) => {
                extract_frame_text(&group.frame, text);
            }
            _ => {}
        }
    }
}

pub(crate) fn svg_options(doc: &PagedDocument) -> SvgOptions<Complete> {
    let requested: SvgOptions = SvgOptions::default();
    requested.resolve(doc.options().get::<SvgFormat>())
}

pub(crate) fn export_svg_pages(pages: &[&typst_layout::Page], options: &SvgOptions<Complete>) -> Vec<String> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8)
        .min(pages.len());
    if threads <= 1 {
        return pages.iter().map(|page| typst_svg::svg(page, options)).collect();
    }
    let mut svgs = vec![String::new(); pages.len()];
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                scope.spawn(move || {
                    (worker..pages.len())
                        .step_by(threads)
                        .map(|index| (index, typst_svg::svg(pages[index], options)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for worker in workers {
            for (index, svg) in worker.join().expect("SVG export thread panicked") {
                svgs[index] = svg;
            }
        }
    });
    svgs
}

fn png_options(doc: &PagedDocument) -> RenderOptions<Complete> {
    let requested: RenderOptions = RenderOptions::default();
    requested.resolve(doc.options().get::<PngFormat>())
}

#[derive(Clone)]
pub struct ProjectInput {
    pub entrypoint: String,
    pub files: HashMap<String, Vec<u8>>,
    pub packages: HashMap<String, HashMap<String, Vec<u8>>>,
    /// Values for `sys.inputs`, such as the images of the drawings a document shows.
    pub inputs: HashMap<String, Vec<u8>>,
    /// Whose drawings the document may show; `drawing_images::resolve` adds the ones it
    /// does show to `inputs`.
    pub drawings: Option<DrawingSource>,
}

impl ProjectInput {
    pub fn single(text: String, files: HashMap<String, Vec<u8>>) -> Self {
        let mut project_files = files;
        project_files.insert("main.typ".to_string(), text.into_bytes());
        Self {
            entrypoint: "main.typ".to_string(),
            files: project_files,
            packages: HashMap::new(),
            inputs: HashMap::new(),
            drawings: None,
        }
    }

    pub fn single_named(entrypoint: &str, text: String, files: HashMap<String, Vec<u8>>) -> Self {
        let mut project_files = files;
        project_files.insert(entrypoint.to_string(), text.into_bytes());
        Self {
            entrypoint: entrypoint.to_string(),
            files: project_files,
            packages: HashMap::new(),
            inputs: HashMap::new(),
            drawings: None,
        }
    }

    fn into_world(self, enable_html: bool) -> MemoryWorld {
        MemoryWorld::new_project(self.entrypoint, self.files, self.packages, self.inputs, enable_html)
    }
}

#[derive(Serialize)]
pub struct PagePoint {
    pub page: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ClickTarget {
    Source { path: String, offset: usize, editable: bool },
    Page(PagePoint),
}

pub struct CompiledDocument {
    pub world: MemoryWorld,
    pub document: PagedDocument,
}

fn compiled(input: ProjectInput) -> Option<CompiledDocument> {
    let world = input.into_world(false);
    let document = typst::compile::<PagedDocument>(&world).output.ok()?;
    Some(CompiledDocument { world, document })
}

/// The `sys.inputs` keys of the drawings that the `utils` package's `drawing` helper was
/// asked to show, read from the `metadata` it places. Only the helper itself places it,
/// so a function of the user's that is also called `drawing` asks for nothing.
pub fn requested_drawings(document: &PagedDocument) -> Vec<String> {
    use typst::foundations::{Label, Selector, Value};
    use typst::introspection::Introspector;
    let Some(label) = Label::new(typst::utils::PicoStr::intern(REQUEST_LABEL)) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = document
        .introspector()
        .query(&Selector::Label(label))
        .iter()
        .filter_map(|content| match content.get_by_name("value").ok()? {
            Value::Str(key) => Some(key.to_string()),
            _ => None,
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

pub type CompileFailure = Vec<(SourceDiagnostic, Option<std::ops::Range<usize>>)>;

const CACHE_TICK: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

pub(crate) fn resident_bytes() -> Option<usize> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: usize = statm.split_whitespace().nth(1)?.parse().ok()?;
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (page_size > 0).then(|| pages * page_size as usize)
}

pub(crate) fn cache_max_idle() -> std::time::Duration {
    CACHE_TICK * env_usize("TYPST_CACHE_MAX_IDLE_MINUTES", 60).max(1) as u32
}

const DEFAULT_CACHE_MEMORY_MB: usize = 2560;

fn container_memory_limit() -> Option<usize> {
    let limit = std::fs::read_to_string("/sys/fs/cgroup/memory.max").ok()?;
    limit.trim().parse().ok()
}

pub(crate) fn cache_memory_budget() -> usize {
    let default_budget = DEFAULT_CACHE_MEMORY_MB * 1_000_000;
    let default_budget = container_memory_limit().map_or(default_budget, |limit| default_budget.min(limit / 10 * 7));
    std::env::var("TYPST_CACHE_MAX_MEMORY_MB")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map_or(default_budget, |megabytes| megabytes.saturating_mul(1_000_000))
}

pub fn spawn_cache_eviction() {
    let max_idle_ticks = env_usize("TYPST_CACHE_MAX_IDLE_MINUTES", 60).max(1);
    let max_memory = cache_memory_budget();
    tracing::info!(
        "Typst cache: entries dropped after {max_idle_ticks} min unused, or after 1 min above {} MB resident",
        max_memory / 1_000_000
    );
    std::thread::Builder::new()
        .name("typst-cache-eviction".into())
        .spawn(move || loop {
            std::thread::sleep(CACHE_TICK);
            let over_budget = resident_bytes().is_some_and(|rss| rss > max_memory);
            if over_budget {
                tracing::info!("Typst cache: over the memory budget, dropping entries unused for 1 min");
            }
            typst::comemo::evict(if over_budget { 1 } else { max_idle_ticks });
        })
        .expect("failed to start the Typst cache eviction thread");
}

pub struct TypstCompiler;

pub enum PageOutput<T> {
    Page(T),
    Missing { pages: usize },
}

pub(crate) fn compile_paged(world: &MemoryWorld) -> Result<PagedDocument, CompileFailure> {
    let Warned { output, warnings: _ } = typst::compile::<PagedDocument>(world);
    output.map_err(|errors| {
        use typst::WorldExt;
        errors.into_iter().map(|diagnostic| {
            let range = world.range(diagnostic.span);
            (diagnostic, range)
        }).collect()
    })
}

fn paged_document(input: ProjectInput) -> Result<PagedDocument, CompileFailure> {
    compile_paged(&input.into_world(false))
}

pub enum JobError {
    Busy,
    TimedOut,
    Failed,
}

pub async fn run_blocking<T, F>(job: F) -> Result<T, JobError>
where
    F: FnOnce(&TypstCompiler) -> T + Send + 'static,
    T: Send + 'static,
{
    let permit = crate::compile::limits::acquire().await.map_err(|_| JobError::Busy)?;
    let started = std::time::Instant::now();
    let handle = tokio::task::spawn_blocking(move || {
        let output = job(&TypstCompiler);
        let elapsed = started.elapsed();
        if elapsed > crate::compile::limits::time_limit() {
            tracing::warn!("A Typst compile finished after {} s, past the time limit", elapsed.as_secs());
        }
        drop(permit);
        output
    });
    match tokio::time::timeout(crate::compile::limits::time_limit(), handle).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(error)) => {
            tracing::error!("Typst compilation task failed: {error}");
            Err(JobError::Failed)
        }
        Err(_) => {
            tracing::warn!("A Typst compile passed the {} s time limit and keeps its compile slot until it ends", crate::compile::limits::time_limit().as_secs());
            Err(JobError::TimedOut)
        }
    }
}

impl TypstCompiler {
    /// Compiles without drawings to find out which drawings the document shows.
    pub fn drawing_requests(&self, mut input: ProjectInput) -> Vec<String> {
        input.inputs.retain(|key, _| !key.ends_with(crate::drive::drawing_images::INPUT_SUFFIX) && key != crate::drive::drawing_images::LOOKED_UP_INPUT);
        paged_document(input).map(|document| requested_drawings(&document)).unwrap_or_default()
    }

    pub fn used_resources(&self, input: ProjectInput) -> UsedResources {
        let world = input.into_world(false);
        let _ = typst::compile::<PagedDocument>(&world);
        world.used_resources()
    }

    pub fn compile_svg(&self, input: ProjectInput) -> Result<Preview, CompileFailure> {
        let world = input.into_world(false);
        let document = compile_paged(&world)?;
        let stats = extract_stats(&document);
        let options = svg_options(&document);
        let pages: Vec<&typst_layout::Page> = document.pages().iter().collect();
        let svgs = export_svg_pages(&pages, &options);
        let thumbnail = svgs.first().cloned().unwrap_or_default();
        let notes = crate::compile::speaker_notes::page_notes(&world, &document);
        Ok(Preview { svgs, thumbnail, stats, notes, outside_dependencies: world.outside_dependencies() })
    }

    pub fn cursor_positions(&self, input: ProjectInput, path: &str, utf16_offset: usize) -> Vec<PagePoint> {
        compiled(input).map_or_else(Vec::new, |compiled| positions::cursor_positions(&compiled.world, &compiled.document, path, utf16_offset))
    }

    pub fn click_target(&self, input: ProjectInput, page: usize, x: f64, y: f64) -> Option<ClickTarget> {
        let compiled = compiled(input)?;
        positions::click_target(&compiled.world, &compiled.document, page, x, y)
    }

    pub fn export_png_page(&self, input: ProjectInput, page_number: usize, scale: f32) -> Result<PageOutput<Vec<u8>>, CompileFailure> {
        let document = paged_document(input)?;
        let Some(page) = page_number.checked_sub(1).and_then(|index| document.pages().get(index)) else {
            return Ok(PageOutput::Missing { pages: document.pages().len() });
        };
        let mut options = png_options(&document);
        options.format.ppi.v = Scalar::new(options.format.ppi.v.get() * scale as f64);
        Ok(PageOutput::Page(render(page, &options).encode_png().unwrap_or_default()))
    }

    pub fn export_svg_page(&self, input: ProjectInput, page_number: usize) -> Result<PageOutput<String>, CompileFailure> {
        let document = paged_document(input)?;
        let Some(page) = page_number.checked_sub(1).and_then(|index| document.pages().get(index)) else {
            return Ok(PageOutput::Missing { pages: document.pages().len() });
        };
        Ok(PageOutput::Page(typst_svg::svg(page, &svg_options(&document))))
    }

    pub fn page_count(&self, input: ProjectInput) -> Result<usize, CompileFailure> {
        paged_document(input).map(|document| document.pages().len())
    }

    pub fn export_pdf(
        &self,
        input: ProjectInput,
    ) -> Result<Vec<u8>, CompileFailure> {
        let world = input.into_world(false);
        match typst::compile::<PagedDocument>(&world) {
            Warned {
                output: Ok(doc),
                warnings: _,
            } => {
                let opts = PdfOptions::default();
                pdf(&doc, &opts).output.map_err(|errors| {
                    use typst::WorldExt;
                    errors.into_iter().map(|d| {
                        let range = world.range(d.span);
                        (d, range)
                    }).collect()
                })
            }
            Warned {
                output: Err(errors),
                warnings: _,
            } => {
                use typst::WorldExt;
                Err(errors
                    .into_iter()
                    .map(|d| {
                        let range = world.range(d.span);
                        (d, range)
                    })
                    .collect())
            }
        }
    }

    pub fn export_png(
        &self,
        input: ProjectInput,
    ) -> Result<Vec<u8>, CompileFailure> {
        let world = input.into_world(false);
        match typst::compile::<PagedDocument>(&world) {
            Warned {
                output: Ok(doc),
                warnings: _,
            } => {
                if let Some(page) = doc.pages().first() {
                    let options = png_options(&doc);
                    let pixmap = render(page, &options);
                    if let Ok(encoded) = pixmap.encode_png() {
                        return Ok(encoded);
                    }
                }
                Ok(vec![])
            }
            Warned {
                output: Err(errors),
                warnings: _,
            } => {
                use typst::WorldExt;
                Err(errors
                    .into_iter()
                    .map(|d| {
                        let range = world.range(d.span);
                        (d, range)
                    })
                    .collect())
            }
        }
    }

    pub fn export_html(
        &self,
        input: ProjectInput,
    ) -> Result<String, CompileFailure> {
        let world = input.into_world(true);
        let document = match typst::compile::<HtmlDocument>(&world) {
            Warned {
                output: Ok(document),
                warnings: _,
            } => document,
            Warned {
                output: Err(errors),
                warnings: _,
            } => {
                use typst::WorldExt;
                return Err(errors
                    .into_iter()
                    .map(|d| {
                        let range = world.range(d.span);
                        (d, range)
                    })
                    .collect());
            }
        };

        match typst_html::html(&document, &HtmlOptions::default()) {
            Ok(html) => Ok(html),
            Err(errors) => {
                use typst::WorldExt;
                Err(errors
                    .into_iter()
                    .map(|d| {
                        let range = world.range(d.span);
                        (d, range)
                    })
                    .collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{paged_document, ProjectInput, TypstCompiler};
    use crate::drive::drawing_images::LOOKED_UP_INPUT;

    const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#;

    fn with_utils(text: &str) -> ProjectInput {
        let mut input = ProjectInput::single(text.to_string(), HashMap::new());
        input.packages.extend([("typserif/utils:0.1.0".to_string(), crate::packages::builtin::files(&crate::packages::imports::PackageImport::new("typserif", "utils", "0.1.0")).unwrap())]);
        input
    }

    fn with_drawing(text: &str) -> ProjectInput {
        let mut input = with_utils(text);
        input.inputs.insert("/Folder/My file.drawing".to_string(), DRAWING.as_bytes().to_vec());
        input.inputs.insert(LOOKED_UP_INPUT.to_string(), b"/Folder/My file.drawing\n/Folder/Other.drawing".to_vec());
        input
    }

    const IMPORT: &str = "#import \"@typserif/utils:0.1.0\": drawing\n";

    #[test]
    fn drawings_arrive_as_input_bytes() {
        assert!(paged_document(with_drawing(r#"#image(sys.inputs.at("/Folder/My file.drawing"), width: 2cm)"#)).is_ok());
    }

    #[test]
    fn the_utils_package_shows_drawings_by_path_with_or_without_a_slash() {
        let text = format!("{IMPORT}#drawing(\"Folder/My file\", width: 2cm)\n#drawing(\"Folder/My file.drawing\")\n#drawing(\"/Folder/My file\")");
        assert!(paged_document(with_drawing(&text)).is_ok());
    }

    #[test]
    fn a_missing_drawing_names_its_path() {
        let text = format!("{IMPORT}#drawing(\"Folder/Other\")");
        let errors = paged_document(with_drawing(&text)).expect_err("the drawing is missing");
        assert!(errors.iter().any(|(diagnostic, _)| diagnostic.message.contains("\"Folder/Other\"")));
    }

    #[test]
    fn only_the_helper_asks_for_drawings() {
        let text = format!(
            "{IMPORT}#import \"@typserif/utils:0.1.0\" as utils\n#drawing(\"Folder/My file\")\n#let shown = drawing\n#shown(\"/Folder/Aliased.drawing\")\n#context utils.drawing(\"In context\")\n#[#let drawing(path) = path\n#drawing(\"Folder/Shadowed\")]\n\"Folder/Just text\""
        );
        let requests = TypstCompiler.drawing_requests(with_utils(&text));
        assert_eq!(requests, vec!["/Folder/Aliased.drawing", "/Folder/My file.drawing", "/In context.drawing"]);
    }

    #[test]
    fn drawings_not_looked_up_yet_compile_without_errors() {
        let text = format!("{IMPORT}#drawing(\"Folder/Unknown\")");
        assert!(paged_document(with_utils(&text)).is_ok());
    }
}
