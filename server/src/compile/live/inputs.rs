use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::{LiveTarget, Viewer};
use crate::compile::compiler::ProjectInput;
use crate::compile::handlers::{current_text, ThumbnailTarget};
use crate::compile::latex;
use crate::compile::prepared_files::PreparedFiles;
use crate::db::sql;
use crate::drive::files::data::{account_file_names, referenced_names};
use crate::drive::projects::{assemble_project, ProjectReader};
use crate::packages::imports::{attach_imported, imported_packages, reader_account, PackageImport};
use crate::realtime::live_documents::{live_text, project_file_room};
use crate::sharing::access::{self, AccessRole};
use crate::AppState;

pub type Drafts = HashMap<String, String>;

pub type Texts = HashMap<String, String>;

enum TextSource {
    Document { document_id: String },
    Project { project_id: String, text_files: Vec<(String, String)> },
}

enum Content {
    Typst(PreparedFiles),
    Latex(ProjectInput),
}

pub enum Prepared {
    Typst(PreparedFiles),
    Latex(ProjectInput),
}

#[derive(PartialEq)]
struct Signature {
    packages: Vec<PackageImport>,
    referenced: Vec<String>,
}

pub struct LiveBase {
    pub entrypoint: String,
    pub thumbnail: Option<ThumbnailTarget>,
    source: TextSource,
    content: Content,
    can_edit: bool,
    account_names: Vec<String>,
    pub drawings: BTreeSet<String>,
    signature: Signature,
    loaded_at: Instant,
    fonts_version: u64,
    fingerprint: u128,
}

fn signature(texts: &Texts, account_names: &[String]) -> Signature {
    let sources: Vec<&str> = texts.values().map(String::as_str).collect();
    let mut packages: Vec<PackageImport> = sources.iter().flat_map(|source| imported_packages(source)).collect();
    packages.sort();
    packages.dedup();
    Signature {
        packages,
        referenced: referenced_names(account_names, &sources),
    }
}

impl LiveBase {
    pub fn age(&self) -> Duration {
        self.loaded_at.elapsed()
    }

    pub fn is_latex(&self) -> bool {
        matches!(self.content, Content::Latex(_))
    }

    pub fn input_key(&self, texts: &Texts) -> u128 {
        let texts: BTreeMap<&String, &String> = texts.iter().collect();
        typst::utils::hash128(&(self.fingerprint, self.fonts_version, latex::policy::is_enabled(), texts))
    }

    pub async fn current_texts(&self, state: &AppState, drafts: Option<Drafts>) -> Texts {
        let drafts = drafts.filter(|files| self.can_edit && !files.is_empty());
        match &self.source {
            TextSource::Document { document_id } => {
                let text = match drafts.and_then(|files| files.into_values().next()) {
                    Some(text) => text,
                    None => current_text(state, document_id).await,
                };
                HashMap::from([(self.entrypoint.clone(), text)])
            }
            TextSource::Project { project_id, text_files } => {
                project_texts(state, project_id, text_files, drafts).await
            }
        }
    }

    pub fn still_matches(&self, texts: &Texts) -> bool {
        self.fonts_version == crate::fonts::cache::library_version() && signature(texts, &self.account_names) == self.signature
    }

    pub fn with_texts(&self, texts: Texts) -> Prepared {
        match &self.content {
            Content::Typst(files) => Prepared::Typst(files.with_texts(texts)),
            Content::Latex(input) => {
                let mut input = input.clone();
                input.files.extend(texts.into_iter().map(|(path, text)| (path, text.into_bytes())));
                Prepared::Latex(input)
            }
        }
    }
}

pub async fn load(
    state: &AppState,
    target: &LiveTarget,
    viewer: &Viewer,
    drafts: Option<Drafts>,
    drawings: &BTreeSet<String>,
    previous: Option<LiveBase>,
) -> Option<(LiveBase, Texts)> {
    match target {
        LiveTarget::Document(id) => load_document(state, id, viewer, drafts, drawings, previous).await,
        LiveTarget::Project(id) => load_project(state, id, viewer, drafts, drawings, previous).await,
    }
}

async fn add_drawings(state: &AppState, input: &mut ProjectInput, keys: &BTreeSet<String>) -> BTreeSet<String> {
    let Some(source) = input.drawings.clone() else {
        return BTreeSet::new();
    };
    input.inputs.extend(crate::drive::drawing_images::lookup(state, &source, keys).await);
    keys.clone()
}

fn fingerprint(input: &ProjectInput) -> u128 {
    let files: BTreeMap<&String, &Vec<u8>> = input.files.iter().collect();
    let packages: BTreeMap<&String, BTreeMap<&String, &Vec<u8>>> = input.packages.iter().map(|(key, files)| (key, files.iter().collect())).collect();
    let inputs: BTreeMap<&String, &Vec<u8>> = input.inputs.iter().collect();
    typst::utils::hash128(&(&input.entrypoint, files, packages, inputs))
}

fn reused_or_new_content(input: ProjectInput, fingerprint: u128, previous: Option<LiveBase>) -> Content {
    match previous {
        Some(previous) if previous.fingerprint == fingerprint && previous.fonts_version == crate::fonts::cache::library_version() => previous.content,
        _ => content_of(input),
    }
}

fn content_of(input: ProjectInput) -> Content {
    if crate::compile::render::is_latex(&input) {
        Content::Latex(input)
    } else {
        Content::Typst(PreparedFiles::new(input.files, input.packages, input.inputs))
    }
}

fn thumbnail_for(role: AccessRole, drafted: bool, target: ThumbnailTarget) -> Option<ThumbnailTarget> {
    (role.can_edit() && !drafted).then_some(target)
}

async fn load_document(
    state: &AppState,
    document_id: &str,
    viewer: &Viewer,
    drafts: Option<Drafts>,
    drawings: &BTreeSet<String>,
    previous: Option<LiveBase>,
) -> Option<(LiveBase, Texts)> {
    let (document, role) = access::document_role(state, document_id, &viewer.user_id).await?;
    if role != viewer.role || latex::is_drawing(&document) {
        return None;
    }
    let drafted = role.can_edit() && drafts.as_ref().is_some_and(|files| !files.is_empty());
    let text = match drafts.filter(|_| drafted).and_then(|files| files.into_values().next()) {
        Some(text) => text,
        None => current_text(state, &document.id).await,
    };
    let files = crate::drive::documents::assets::compile_files(state, &document, role, &viewer.user_id, Some(&text)).await;
    let package_account = reader_account(&document.owner_id, role, &viewer.user_id);
    let mut input = latex::document_input(&document, text.clone(), files);
    attach_imported(state, &mut input, &package_account).await;
    let drawings = add_drawings(state, &mut input, drawings).await;
    let entrypoint = input.entrypoint.clone();
    let texts = HashMap::from([(entrypoint.clone(), text)]);
    let fingerprint = fingerprint(&input);
    let base = LiveBase {
        thumbnail: thumbnail_for(role, drafted, ThumbnailTarget::Document(document.id.clone())),
        source: TextSource::Document { document_id: document.id.clone() },
        fingerprint,
        content: reused_or_new_content(input, fingerprint, previous),
        can_edit: role.can_edit(),
        account_names: Vec::new(),
        signature: signature(&texts, &[]),
        drawings,
        loaded_at: Instant::now(),
        fonts_version: crate::fonts::cache::library_version(),
        entrypoint,
    };
    Some((base, texts))
}

async fn load_project(
    state: &AppState,
    project_id: &str,
    viewer: &Viewer,
    drafts: Option<Drafts>,
    drawings: &BTreeSet<String>,
    previous: Option<LiveBase>,
) -> Option<(LiveBase, Texts)> {
    let (project, role) = access::project_access(state, project_id, &viewer.user_id).await?;
    if role != viewer.role {
        return None;
    }
    let text_files = text_files(state, project_id).await;
    let drafted = role.can_edit() && drafts.as_ref().is_some_and(|files| !files.is_empty());
    let texts = project_texts(state, project_id, &text_files, drafts.filter(|_| drafted)).await;
    let reader = ProjectReader::for_role(role, &viewer.user_id);
    let account_names = match reader {
        ProjectReader::Owner => account_file_names(state, &project.owner_id).await,
        ProjectReader::Collaborator(_) => Vec::new(),
    };
    let mut input = assemble_project(state, &project, texts.clone(), reader).await;
    let drawings = add_drawings(state, &mut input, drawings).await;
    let fingerprint = fingerprint(&input);
    let base = LiveBase {
        entrypoint: input.entrypoint.clone(),
        thumbnail: thumbnail_for(role, drafted, ThumbnailTarget::Project(project.id.clone())),
        source: TextSource::Project { project_id: project.id.clone(), text_files },
        fingerprint,
        content: reused_or_new_content(input, fingerprint, previous),
        can_edit: role.can_edit(),
        signature: signature(&texts, &account_names),
        drawings,
        loaded_at: Instant::now(),
        fonts_version: crate::fonts::cache::library_version(),
        account_names,
    };
    Some((base, texts))
}

async fn text_files(state: &AppState, project_id: &str) -> Vec<(String, String)> {
    sqlx::query_as::<_, (String, String)>(sql("SELECT id, path FROM project_files WHERE project_id = $1 AND kind = 'text'"))
        .bind(project_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
}

async fn project_texts(state: &AppState, project_id: &str, text_files: &[(String, String)], drafts: Option<Drafts>) -> Texts {
    let mut texts = HashMap::new();
    for (file_id, path) in text_files {
        if let Some(text) = live_text(state, &project_file_room(project_id, file_id)).await {
            texts.insert(path.clone(), text);
        }
    }
    for (path, text) in drafts.unwrap_or_default() {
        if text_files.iter().any(|(_, known)| *known == path) {
            texts.insert(path, text);
        }
    }
    texts
}
