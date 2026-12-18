use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::create::clean_path;
use super::index::Template;
use super::server;
use crate::compile::compiler::ProjectInput;
use crate::compile::render::{self, PageImage};
use crate::db::sql;
use crate::packages::imports::PackageImport;
use crate::AppState;

const THUMBNAIL_SCALE: f32 = 0.5;

fn rendering() -> &'static Mutex<HashSet<String>> {
    static RENDERING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RENDERING.get_or_init(Mutex::default)
}

struct RenderSlot {
    version_id: String,
}

impl RenderSlot {
    fn claim(version_id: &str) -> Option<Self> {
        let mut busy = rendering().lock().ok()?;
        busy.insert(version_id.to_string()).then(|| RenderSlot { version_id: version_id.to_string() })
    }
}

impl Drop for RenderSlot {
    fn drop(&mut self) {
        if let Ok(mut busy) = rendering().lock() {
            busy.remove(&self.version_id);
        }
    }
}

async fn package_owner(state: &AppState, version_id: &str) -> Option<String> {
    sqlx::query_as::<_, (String,)>(sql("SELECT p.owner_id FROM package_versions v JOIN packages p ON p.id = v.package_id WHERE v.id = $1"))
        .bind(version_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|(owner_id,)| owner_id)
}

async fn render_first_page(state: &AppState, version_id: &str, package: &PackageImport, template: &Template) -> Option<Vec<u8>> {
    let owner_id = package_owner(state, version_id).await?;
    let files = server::template_files(state, &owner_id, package, template).await.ok()?;
    let mut files: HashMap<String, Vec<u8>> = files.into_iter().map(|file| (file.path, file.data)).collect();
    let mut library_fonts = HashMap::new();
    crate::fonts::add_library_fonts(state, &owner_id, &mut library_fonts).await;
    for (path, data) in library_fonts {
        files.entry(path).or_insert(data);
    }

    let mut input = ProjectInput { entrypoint: clean_path(&template.entrypoint).to_string(), files, packages: HashMap::new(), inputs: HashMap::new(), drawings: None };
    crate::packages::imports::attach_imported(state, &mut input, &owner_id).await;
    match render::png_page(input, PageImage { page: 1, scale: THUMBNAIL_SCALE }).await {
        Ok(image) => Some(image),
        Err(_) => {
            tracing::info!("Could not render a thumbnail for the template {}", package.key());
            None
        }
    }
}

async fn stored(state: &AppState, version_id: &str) -> Option<Option<Vec<u8>>> {
    sqlx::query_as::<_, (Option<Vec<u8>>,)>(sql("SELECT thumbnail FROM package_versions WHERE id = $1"))
        .bind(version_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|(thumbnail,)| thumbnail)
}

pub async fn thumbnail(state: &AppState, version_id: &str, package: &PackageImport, template: &Template) -> Option<Vec<u8>> {
    if let Some(thumbnail) = stored(state, version_id).await? {
        return (!thumbnail.is_empty()).then_some(thumbnail);
    }
    let _slot = RenderSlot::claim(version_id)?;
    let image = render_first_page(state, version_id, package, template).await;
    let _ = sqlx::query(sql("UPDATE package_versions SET thumbnail = $1 WHERE id = $2 AND thumbnail IS NULL"))
        .bind(image.clone().unwrap_or_default())
        .bind(version_id)
        .execute(&state.db)
        .await;
    image
}

pub fn prepare(state: AppState, version_id: String, package: PackageImport) {
    tokio::spawn(async move {
        let Ok(template) = server::find_version(&state, &version_id, &package).await else {
            return;
        };
        if template.thumbnail_path.is_none() {
            thumbnail(&state, &version_id, &package, &template).await;
        }
    });
}
