use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::authors::{fill_authors, TemplateAuthor};
use super::files::{template_files, TemplateFile};
use super::index::{self, Template, UNIVERSE_NAMESPACE};
use super::{internal_error, server, ApiError};
use crate::accounts::signed_in::ActingAccount;
use crate::compile::latex::TYPST_LANGUAGE;
use crate::db::sql;
use crate::drive::projects::{encode_text_blob, is_text_path};
use crate::packages::imports::PackageImport;
use crate::sharing::access::require_owned_folder;
use crate::AppState;

const MAX_TITLE_LENGTH: usize = 200;
const MAX_AUTHORS: usize = 50;

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CreatedKind {
    Document,
    Project,
}

#[derive(Deserialize)]
pub struct TemplateSpec {
    pub namespace: Option<String>,
    pub name: String,
    pub version: String,
}

#[derive(Deserialize)]
pub struct CreateFromTemplateRequest {
    pub namespace: Option<String>,
    pub name: String,
    pub version: String,
    /// What to create. Left out, a template with a single file becomes a document and any other a project.
    #[serde(default)]
    pub kind: Option<CreatedKind>,
    pub title: String,
    pub folder_id: Option<String>,
    #[serde(default)]
    pub authors: Vec<TemplateAuthor>,
}

#[derive(Serialize)]
pub struct CreatedItem {
    pub kind: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authors_filled: Option<bool>,
}

#[derive(Serialize)]
pub struct TemplateLayout {
    pub files: usize,
    pub can_be_document: bool,
    pub default_kind: &'static str,
}

pub(crate) fn mime_type(path: &str) -> &'static str {
    let extension = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ if is_text_path(path) => "text/plain",
        _ => "application/octet-stream",
    }
}

pub(super) fn clean_path(path: &str) -> &str {
    path.trim_start_matches("./")
}

fn fill_entrypoint_authors(files: &mut [TemplateFile], entrypoint: &str, authors: &[TemplateAuthor]) -> bool {
    let Some(file) = files.iter_mut().find(|file| file.path == clean_path(entrypoint)) else {
        return false;
    };
    let Ok(source) = std::str::from_utf8(&file.data) else {
        return false;
    };
    match fill_authors(source, authors) {
        Some(filled) => {
            file.data = filled.into_bytes();
            true
        }
        None => false,
    }
}

async fn create_document(state: &AppState, user_id: &str, folder_id: &Option<String>, title: &str, file: &TemplateFile) -> Result<String, ApiError> {
    let document_id = Uuid::new_v4().to_string();
    let content = encode_text_blob(&String::from_utf8_lossy(&file.data));
    sqlx::query(sql("INSERT INTO documents (id, owner_id, folder_id, title, content, language) VALUES ($1, $2, $3, $4, $5, $6)"))
        .bind(&document_id)
        .bind(user_id)
        .bind(folder_id)
        .bind(title)
        .bind(&content)
        .bind(TYPST_LANGUAGE)
        .execute(&state.db)
        .await
        .map_err(internal_error)?;
    Ok(document_id)
}

async fn create_project(
    state: &AppState,
    user_id: &str,
    folder_id: &Option<String>,
    title: &str,
    template: &Template,
    files: Vec<TemplateFile>,
) -> Result<String, ApiError> {
    let project_id = Uuid::new_v4().to_string();
    let mut transaction = state.db.begin().await.map_err(internal_error)?;

    sqlx::query(sql("INSERT INTO projects (id, owner_id, folder_id, name, entrypoint) VALUES ($1, $2, $3, $4, $5)"))
        .bind(&project_id)
        .bind(user_id)
        .bind(folder_id)
        .bind(title)
        .bind(clean_path(&template.entrypoint))
        .execute(&mut *transaction)
        .await
        .map_err(internal_error)?;

    for file in files {
        let (kind, content) = if is_text_path(&file.path) {
            ("text", encode_text_blob(&String::from_utf8_lossy(&file.data)))
        } else {
            ("binary", file.data)
        };
        sqlx::query(sql("INSERT INTO project_files (id, project_id, path, kind, content, mime_type) VALUES ($1, $2, $3, $4, $5, $6)"))
            .bind(Uuid::new_v4().to_string())
            .bind(&project_id)
            .bind(&file.path)
            .bind(kind)
            .bind(content)
            .bind(mime_type(&file.path))
            .execute(&mut *transaction)
            .await
            .map_err(internal_error)?;
    }

    transaction.commit().await.map_err(internal_error)?;
    Ok(project_id)
}

async fn load_template(state: &AppState, user_id: &str, namespace: Option<&str>, name: &str, version: &str) -> Result<(Template, Vec<TemplateFile>), ApiError> {
    let namespace = namespace.unwrap_or(UNIVERSE_NAMESPACE);
    if namespace == UNIVERSE_NAMESPACE {
        let template = index::find(name, version).await?;
        let files = template_files(&template).await?;
        return Ok((template, files));
    }
    let package = PackageImport::new(namespace, name, version);
    let template = server::find(state, user_id, &package).await?;
    let files = server::template_files(state, user_id, &package, &template).await?;
    Ok((template, files))
}

/// A template can become a single document when its main file is its only Typst file.
/// Anything else in the template, such as images, is left out of the document.
fn document_file(files: &[TemplateFile], template: &Template) -> Option<usize> {
    let entrypoint = clean_path(&template.entrypoint);
    let typst_files = files.iter().filter(|file| file.path.ends_with(".typ")).count();
    (entrypoint.ends_with(".typ") && typst_files == 1).then(|| files.iter().position(|file| file.path == entrypoint)).flatten()
}

fn default_kind(files: &[TemplateFile], template: &Template) -> CreatedKind {
    if files.len() == 1 && document_file(files, template).is_some() {
        CreatedKind::Document
    } else {
        CreatedKind::Project
    }
}

pub async fn template_layout(
    State(state): State<AppState>,
    ActingAccount(user_id): ActingAccount,
    Query(spec): Query<TemplateSpec>,
) -> Result<Json<TemplateLayout>, ApiError> {
    let (template, files) = load_template(&state, &user_id, spec.namespace.as_deref(), &spec.name, &spec.version).await?;
    let default_kind = match default_kind(&files, &template) {
        CreatedKind::Document => "document",
        CreatedKind::Project => "project",
    };
    Ok(Json(TemplateLayout { files: files.len(), can_be_document: document_file(&files, &template).is_some(), default_kind }))
}

pub async fn create_from_template(
    State(state): State<AppState>,
    ActingAccount(user_id): ActingAccount,
    Json(payload): Json<CreateFromTemplateRequest>,
) -> Result<Json<CreatedItem>, ApiError> {
    require_owned_folder(&state, &payload.folder_id, &user_id).await?;

    let title: String = payload.title.trim().chars().take(MAX_TITLE_LENGTH).collect();
    if title.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Give the new document a name".to_string()));
    }

    let (template, mut files) = load_template(&state, &user_id, payload.namespace.as_deref(), &payload.name, &payload.version).await?;
    let kind = payload.kind.unwrap_or_else(|| default_kind(&files, &template));
    if kind == CreatedKind::Document {
        let index = document_file(&files, &template).ok_or((
            StatusCode::BAD_REQUEST,
            "This template has more than one Typst file, so it can only become a project".to_string(),
        ))?;
        files = vec![files.swap_remove(index)];
    }

    let authors: Vec<TemplateAuthor> = payload.authors.into_iter().take(MAX_AUTHORS).collect();
    let authors_filled = (!authors.is_empty()).then(|| fill_entrypoint_authors(&mut files, &template.entrypoint, &authors));
    let total_bytes: i64 = files.iter().map(|file| file.data.len() as i64).sum();
    crate::accounts::storage::ensure_room(&state, &user_id, total_bytes).await?;

    let created = match kind {
        CreatedKind::Document => {
            let id = create_document(&state, &user_id, &payload.folder_id, &title, &files[0]).await?;
            CreatedItem { kind: "document", id, authors_filled }
        }
        CreatedKind::Project => {
            let id = create_project(&state, &user_id, &payload.folder_id, &title, &template, files).await?;
            CreatedItem { kind: "project", id, authors_filled }
        }
    };
    Ok(Json(created))
}
