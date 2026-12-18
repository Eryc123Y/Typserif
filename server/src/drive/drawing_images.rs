use std::collections::{BTreeSet, HashMap};

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use axum_extra::extract::cookie::SignedCookieJar;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};

use crate::accounts::signed_in::SignedInUser;
use crate::compile::compiler::ProjectInput;
use crate::compile::latex::{is_drawing, DRAWING_LANGUAGE};
use crate::db::{sql, timestamp_now};
use crate::sharing::access::{self, AccessRole};
use crate::AppState;

type ApiError = (StatusCode, String);

const MAX_SVG_BYTES: usize = 10 * 1024 * 1024;
const MAX_PNG_BYTES: usize = 20 * 1024 * 1024;
const MAX_THUMBNAIL_BYTES: usize = 512 * 1024;
const UNSAFE_NAME_CHARACTERS: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Svg,
    Png,
}

impl ImageFormat {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "svg" => Some(Self::Svg),
            "png" => Some(Self::Png),
            _ => None,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
        }
    }

    fn mime_type(self) -> &'static str {
        match self {
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
        }
    }
}

fn collapse_runs(text: &str, matches: impl Fn(char) -> bool) -> String {
    let mut output = String::with_capacity(text.len());
    let mut in_run = false;
    for character in text.chars() {
        if matches(character) {
            if !in_run {
                output.push('-');
            }
            in_run = true;
        } else {
            output.push(character);
            in_run = false;
        }
    }
    output
}

pub fn image_name(title: &str, format: ImageFormat) -> String {
    let without_unsafe = collapse_runs(title.trim(), |character| UNSAFE_NAME_CHARACTERS.contains(&character));
    let base = collapse_runs(&without_unsafe, char::is_whitespace);
    let base = if base.is_empty() { "drawing".to_string() } else { base };
    format!("{base}.{}", format.extension())
}

fn not_found() -> ApiError {
    (StatusCode::NOT_FOUND, "Drawing not found".to_string())
}

async fn preview_svg(state: &AppState, document_id: &str) -> Option<Vec<u8>> {
    sqlx::query_as::<_, (Option<String>,)>(sql("SELECT thumbnail_svg FROM documents WHERE id = $1"))
        .bind(document_id)
        .fetch_optional(&state.db)
        .await
        .ok()??
        .0
        .map(String::into_bytes)
}

pub async fn export_bytes(state: &AppState, document_id: &str, format: ImageFormat) -> Option<Vec<u8>> {
    let stored = sqlx::query_as::<_, (String, Option<Vec<u8>>)>(sql("SELECT svg, png FROM drawing_exports WHERE document_id = $1"))
        .bind(document_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    match (stored, format) {
        (Some((svg, _)), ImageFormat::Svg) => Some(svg.into_bytes()),
        (Some((_, png)), ImageFormat::Png) => png,
        (None, ImageFormat::Svg) => preview_svg(state, document_id).await,
        (None, ImageFormat::Png) => None,
    }
}

async fn read_field(field: axum::extract::multipart::Field<'_>, limit: usize) -> Result<Vec<u8>, ApiError> {
    let bytes = field.bytes().await.map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
    if bytes.len() > limit {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "This drawing's image is too large".to_string()));
    }
    Ok(bytes.to_vec())
}

#[derive(Deserialize)]
pub struct EncodedExport {
    svg: String,
    png: Option<String>,
}

async fn store_export(state: &AppState, user_id: String, document_id: &str, svg: Option<Vec<u8>>, png: Option<Vec<u8>>) -> Result<StatusCode, ApiError> {
    let (document, role) = access::document_role(state, document_id, &Some(user_id)).await.ok_or_else(not_found)?;
    if !role.can_edit() || !is_drawing(&document) {
        return Err((StatusCode::FORBIDDEN, "Only editors of a drawing can save its image".to_string()));
    }
    let svg = svg
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|text| text.trim_start().starts_with("<svg"))
        .ok_or((StatusCode::BAD_REQUEST, "The drawing's image must be SVG".to_string()))?;

    sqlx::query(sql("DELETE FROM drawing_exports WHERE document_id = $1"))
        .bind(&document.id)
        .execute(&state.db)
        .await
        .map_err(crate::http::server_errors::hidden)?;
    sqlx::query(sql("INSERT INTO drawing_exports (document_id, svg, png, updated_at) VALUES ($1, $2, $3, $4)"))
        .bind(&document.id)
        .bind(&svg)
        .bind(png)
        .bind(timestamp_now())
        .execute(&state.db)
        .await
        .map_err(crate::http::server_errors::hidden)?;
    let thumbnail = (svg.len() <= MAX_THUMBNAIL_BYTES).then_some(svg);
    sqlx::query(sql("UPDATE documents SET thumbnail_svg = $1 WHERE id = $2"))
        .bind(thumbnail)
        .bind(&document.id)
        .execute(&state.db)
        .await
        .map_err(crate::http::server_errors::hidden)?;
    crate::compile::live::changes::drawing_changed(state, &document.owner_id).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn save_export(
    State(state): State<AppState>,
    SignedInUser(user_id): SignedInUser,
    Path(document_id): Path<String>,
    mut multipart: Multipart,
) -> Result<StatusCode, ApiError> {
    let mut svg = None;
    let mut png = None;
    while let Some(field) = multipart.next_field().await.map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))? {
        match field.name() {
            Some("svg") => svg = Some(read_field(field, MAX_SVG_BYTES).await?),
            Some("png") => png = Some(read_field(field, MAX_PNG_BYTES).await?),
            _ => {}
        }
    }
    store_export(&state, user_id, &document_id, svg, png).await
}

pub async fn save_encoded_export(
    State(state): State<AppState>,
    SignedInUser(user_id): SignedInUser,
    Path(document_id): Path<String>,
    Json(export): Json<EncodedExport>,
) -> Result<StatusCode, ApiError> {
    if export.svg.len() > MAX_SVG_BYTES {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "This drawing's image is too large".to_string()));
    }
    let png = match export.png {
        Some(encoded) => {
            let bytes = BASE64.decode(encoded).map_err(|_| (StatusCode::BAD_REQUEST, "The PNG image could not be read".to_string()))?;
            if bytes.len() > MAX_PNG_BYTES {
                return Err((StatusCode::PAYLOAD_TOO_LARGE, "This drawing's image is too large".to_string()));
            }
            Some(bytes)
        }
        None => None,
    };
    store_export(&state, user_id, &document_id, Some(export.svg.into_bytes()), png).await
}

#[derive(Serialize)]
pub struct DrawingImages {
    svg: Option<String>,
    png: Option<String>,
}

pub async fn export_images(
    State(state): State<AppState>,
    SignedInUser(user_id): SignedInUser,
    Path(document_id): Path<String>,
) -> Result<Json<DrawingImages>, ApiError> {
    let (document, _) = access::document_role(&state, &document_id, &Some(user_id)).await.ok_or_else(not_found)?;
    if !is_drawing(&document) {
        return Err(not_found());
    }
    let svg = export_bytes(&state, &document.id, ImageFormat::Svg).await.and_then(|bytes| String::from_utf8(bytes).ok());
    let png = export_bytes(&state, &document.id, ImageFormat::Png).await.map(|bytes| BASE64.encode(bytes));
    Ok(Json(DrawingImages { svg, png }))
}

fn image_response(format: ImageFormat, bytes: Vec<u8>) -> Response {
    let mut response = crate::security::user_content::response(format.mime_type(), bytes);
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-cache"));
    response
}

pub async fn serve_image(State(state): State<AppState>, jar: SignedCookieJar, Path((document_id, file)): Path<(String, String)>) -> Response {
    let Some(format) = file.rsplit_once('.').and_then(|(_, extension)| ImageFormat::parse(extension)) else {
        return (StatusCode::NOT_FOUND, "Image not found").into_response();
    };
    let user_id = jar.get("session_user_id").map(|cookie| cookie.value().to_string());
    if access::document_role(&state, &document_id, &user_id).await.is_none() {
        return (StatusCode::NOT_FOUND, "Image not found").into_response();
    }
    match export_bytes(&state, &document_id, format).await {
        Some(bytes) => image_response(format, bytes),
        None => (StatusCode::NOT_FOUND, "This drawing has no image in that format yet").into_response(),
    }
}

pub async fn serve_public_image(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    use crate::sharing::public_links::{target, Format};
    let missing = |message: &str| (StatusCode::NOT_FOUND, message.to_string()).into_response();
    let Some((slug, format)) = file.rsplit_once('.').and_then(|(slug, extension)| ImageFormat::parse(extension).map(|format| (slug, format))) else {
        return missing("Public link not found");
    };
    let Some(link) = target::find(&state, slug, Format::Pdf).await else { return missing("Public link not found") };
    let Some(document_id) = link.document_id.clone() else { return missing("Public link not found") };
    let language = sqlx::query_as::<_, (Option<String>,)>(sql("SELECT language FROM documents WHERE id = $1 AND deleted_at IS NULL"))
        .bind(&document_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    if !matches!(language, Some((Some(ref language),)) if language == DRAWING_LANGUAGE) {
        return missing("Public link not found");
    }
    let Some(bytes) = export_bytes(&state, &document_id, format).await else {
        return missing(match format {
            ImageFormat::Svg => "This drawing has no image yet. Open it and draw something.",
            ImageFormat::Png => "This drawing has no PNG version. Turn it on in the drawing's menu.",
        });
    };
    target::record_view(&state, &link.id, Format::Pdf).await;
    image_response(format, bytes)
}

/// The ending of the `sys.inputs` key that holds a drawing's SVG image, as in
/// `sys.inputs.at("Folder/My drawing.drawing")`.
pub const INPUT_SUFFIX: &str = ".drawing";

struct OwnerDrawing {
    id: String,
    title: String,
    path: String,
    has_png: bool,
}

fn folder_paths(folders: Vec<(String, Option<String>, String)>) -> HashMap<String, String> {
    let parents: HashMap<String, (Option<String>, String)> = folders.into_iter().map(|(id, parent, name)| (id, (parent, name))).collect();
    let mut paths = HashMap::new();
    for id in parents.keys() {
        let mut names = Vec::new();
        let mut current = Some(id.clone());
        let mut complete = true;
        while let Some(folder_id) = current {
            let Some((parent, name)) = parents.get(&folder_id) else {
                complete = false;
                break;
            };
            if names.len() > parents.len() {
                complete = false;
                break;
            }
            names.push(name.trim().to_string());
            current = parent.clone();
        }
        if complete {
            names.reverse();
            paths.insert(id.clone(), names.join("/"));
        }
    }
    paths
}

fn drawing_path(folder: Option<&str>, title: &str) -> String {
    match folder {
        Some(folder) => format!("{folder}/{}", title.trim()),
        None => title.trim().to_string(),
    }
}

/// The `sys.inputs` key under which a drawing's SVG image is passed to Typst, such as
/// `/Folder/My drawing.drawing` for the drawing at `Folder/My drawing`.
pub fn input_key(path: &str) -> String {
    format!("/{}{INPUT_SUFFIX}", path.strip_prefix('/').unwrap_or(path))
}

/// The label of the `metadata` that the `utils` package's `drawing` helper places for
/// each drawing it shows, holding the drawing's `sys.inputs` key.
pub const REQUEST_LABEL: &str = "typserif-drawing";

/// The `sys.inputs` key listing, one per line, the drawing keys the server looked up.
/// The helper reports a missing drawing only for keys on this list; for any other key it
/// shows nothing, so a first compile can find out which drawings to look up.
pub const LOOKED_UP_INPUT: &str = "typserif/drawings";

/// Only sources that import the `utils` package can show drawings.
const UTILS_IMPORT: &str = "@typserif/utils";

/// Whose drawings a compile may show, and who reads them: `reader` is `None` when the
/// reader may open all of the owner's drawings.
#[derive(Clone, Debug)]
pub struct DrawingSource {
    pub owner_id: String,
    pub reader: Option<String>,
}

pub fn may_show_drawings(input: &ProjectInput) -> bool {
    input.drawings.is_some()
        && input
            .files
            .iter()
            .any(|(path, data)| path.ends_with(".typ") && std::str::from_utf8(data).is_ok_and(|text| text.contains(UTILS_IMPORT)))
}

/// The `sys.inputs` for the drawings with these keys: each drawing the reader may open
/// once, under its key, plus the list of keys looked up.
pub async fn lookup(state: &AppState, source: &DrawingSource, keys: &BTreeSet<String>) -> HashMap<String, Vec<u8>> {
    let mut inputs = HashMap::new();
    if keys.is_empty() {
        return inputs;
    }
    for drawing in owner_drawings(state, &source.owner_id).await {
        let key = input_key(&drawing.path);
        if !keys.contains(&key) || inputs.contains_key(&key) || !can_open(state, &drawing.id, source.reader.as_deref()).await {
            continue;
        }
        if let Some(bytes) = export_bytes(state, &drawing.id, ImageFormat::Svg).await {
            inputs.insert(key, bytes);
        }
    }
    let listed: Vec<&str> = keys.iter().map(String::as_str).collect();
    inputs.insert(LOOKED_UP_INPUT.to_string(), listed.join("\n").into_bytes());
    inputs
}

/// Gives the input the drawings it shows. Which drawings those are is only known by
/// running the helper, so a first compile without drawings collects the keys the helper
/// asks for; sources that do not import the `utils` package skip it.
pub async fn resolve(state: &AppState, input: &mut ProjectInput) {
    let Some(source) = input.drawings.clone().filter(|_| may_show_drawings(input)) else {
        return;
    };
    let probe = input.clone();
    let keys = crate::compile::compiler::run_blocking(move |compiler| compiler.drawing_requests(probe)).await.unwrap_or_default();
    input.inputs.extend(lookup(state, &source, &keys.into_iter().collect()).await);
}

async fn owner_drawings(state: &AppState, owner_id: &str) -> Vec<OwnerDrawing> {
    let folders = sqlx::query_as::<_, (String, Option<String>, String)>(sql("SELECT id, parent_id, name FROM folders WHERE owner_id = $1 AND deleted_at IS NULL"))
        .bind(owner_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let folders = folder_paths(folders);
    sqlx::query_as::<_, (String, Option<String>, String, i64)>(sql(
        "SELECT d.id, d.folder_id, d.title, CAST(CASE WHEN e.png IS NULL THEN 0 ELSE 1 END AS BIGINT) FROM documents d \
         LEFT JOIN drawing_exports e ON e.document_id = d.id \
         WHERE d.owner_id = $1 AND d.deleted_at IS NULL AND d.language = $2 ORDER BY d.title, d.created_at",
    ))
    .bind(owner_id)
    .bind(DRAWING_LANGUAGE)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .filter_map(|(id, folder_id, title, has_png)| {
        let folder = match folder_id {
            Some(folder_id) => Some(folders.get(&folder_id)?.as_str()),
            None => None,
        };
        Some(OwnerDrawing { path: drawing_path(folder, &title), id, title, has_png: has_png != 0 })
    })
    .collect()
}

async fn can_open(state: &AppState, drawing_id: &str, reader: Option<&str>) -> bool {
    match reader {
        None => true,
        Some(user_id) => access::document_role(state, drawing_id, &Some(user_id.to_string())).await.is_some(),
    }
}

pub fn reader_for(owner_id: &str, role: AccessRole, user_id: &Option<String>) -> Option<String> {
    let reads_everything = role == AccessRole::Owner || !role.can_edit() || user_id.as_deref() == Some(owner_id);
    if reads_everything { None } else { user_id.clone() }
}

/// LaTeX has no `sys.inputs`, so LaTeX sources still find drawings as files named after
/// the drawing's title, such as `My-drawing.png`.
pub async fn latex_images(state: &AppState, owner_id: &str, sources: &[&str], reader: Option<&str>) -> HashMap<String, Vec<u8>> {
    let mut images = HashMap::new();
    for drawing in owner_drawings(state, owner_id).await {
        let formats: &[ImageFormat] = if drawing.has_png { &[ImageFormat::Svg, ImageFormat::Png] } else { &[ImageFormat::Svg] };
        for &format in formats {
            let name = image_name(&drawing.title, format);
            if !sources.iter().any(|source| source.contains(name.as_str())) || images.contains_key(&name) {
                continue;
            }
            if !can_open(state, &drawing.id, reader).await {
                continue;
            }
            if let Some(bytes) = export_bytes(state, &drawing.id, format).await {
                images.insert(name, bytes);
            }
        }
    }
    images
}

#[derive(Deserialize)]
pub struct ImagesQuery {
    pub document_id: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Serialize)]
pub struct DrawingImage {
    pub id: String,
    pub title: String,
    pub path: String,
    pub svg_name: String,
    pub png_name: Option<String>,
}

pub async fn list_images(
    State(state): State<AppState>,
    SignedInUser(user_id): SignedInUser,
    Query(query): Query<ImagesQuery>,
) -> Result<Json<Vec<DrawingImage>>, ApiError> {
    let viewer = Some(user_id.clone());
    let owner_id = if let Some(document_id) = &query.document_id {
        access::document_role(&state, document_id, &viewer).await.ok_or_else(not_found)?.0.owner_id
    } else if let Some(project_id) = &query.project_id {
        access::project_access(&state, project_id, &viewer).await.ok_or_else(not_found)?.0.owner_id
    } else {
        user_id.clone()
    };
    let reader = (owner_id != user_id).then_some(user_id.as_str());
    let mut images = Vec::new();
    for drawing in owner_drawings(&state, &owner_id).await {
        if !can_open(&state, &drawing.id, reader).await {
            continue;
        }
        images.push(DrawingImage {
            svg_name: image_name(&drawing.title, ImageFormat::Svg),
            png_name: drawing.has_png.then(|| image_name(&drawing.title, ImageFormat::Png)),
            id: drawing.id,
            title: drawing.title,
            path: drawing.path,
        });
    }
    Ok(Json(images))
}

#[derive(Serialize)]
pub struct DrawingReference {
    path: String,
}

pub async fn drawing_reference(
    State(state): State<AppState>,
    SignedInUser(user_id): SignedInUser,
    Path(document_id): Path<String>,
) -> Result<Json<DrawingReference>, ApiError> {
    let (document, _) = access::document_role(&state, &document_id, &Some(user_id)).await.ok_or_else(not_found)?;
    if !is_drawing(&document) {
        return Err(not_found());
    }
    owner_drawings(&state, &document.owner_id)
        .await
        .into_iter()
        .find(|drawing| drawing.id == document.id)
        .map(|drawing| Json(DrawingReference { path: drawing.path }))
        .ok_or_else(not_found)
}

#[cfg(test)]
mod tests {
    use super::{folder_paths, image_name, input_key, ImageFormat};

    #[test]
    fn folder_paths_follow_parents() {
        let folders = vec![
            ("a".to_string(), None, "School".to_string()),
            ("b".to_string(), Some("a".to_string()), " Math ".to_string()),
            ("c".to_string(), Some("gone".to_string()), "Orphan".to_string()),
            ("x".to_string(), Some("y".to_string()), "X".to_string()),
            ("y".to_string(), Some("x".to_string()), "Y".to_string()),
        ];
        let paths = folder_paths(folders);
        assert_eq!(paths.get("a").map(String::as_str), Some("School"));
        assert_eq!(paths.get("b").map(String::as_str), Some("School/Math"));
        assert!(!paths.contains_key("c"));
        assert!(!paths.contains_key("x"));
    }

    #[test]
    fn keys_have_one_leading_slash() {
        assert_eq!(input_key("Folder/My file"), "/Folder/My file.drawing");
        assert_eq!(input_key("/Folder/My file"), "/Folder/My file.drawing");
    }

    #[test]
    fn names_match_the_web_app() {
        assert_eq!(image_name("Math", ImageFormat::Svg), "Math.svg");
        assert_eq!(image_name("  System overview ", ImageFormat::Png), "System-overview.png");
        assert_eq!(image_name("a/b:c", ImageFormat::Svg), "a-b-c.svg");
        assert_eq!(image_name("a // b", ImageFormat::Svg), "a---b.svg");
        assert_eq!(image_name("   ", ImageFormat::Svg), "drawing.svg");
    }

}
