use std::sync::atomic::{AtomicBool, Ordering};

use axum::{extract::State, http::StatusCode, Json};
use axum_extra::extract::cookie::SignedCookieJar;
use serde::{Deserialize, Serialize};

use crate::admin::site_settings::{load_settings, save_settings};
use crate::admin::users::require_admin;
use crate::compile::latex::{is_latex_path, LATEX_LANGUAGE};
use crate::AppState;

pub const TURNED_OFF_MESSAGE: &str = "LaTeX is turned off on this server.";

const ENABLED_KEY: &str = "latex.enabled";

static ENABLED: AtomicBool = AtomicBool::new(false);

type ApiError = (StatusCode, String);

#[derive(Serialize, Deserialize)]
pub struct LatexPolicy {
    pub enabled: bool,
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn check_enabled() -> Result<(), ApiError> {
    if is_enabled() {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, TURNED_OFF_MESSAGE.to_string()))
    }
}

pub fn check_entrypoint(entrypoint: &str) -> Result<(), ApiError> {
    if is_latex_path(entrypoint) { check_enabled() } else { Ok(()) }
}

pub async fn reload(state: &AppState) {
    let settings = load_settings(state, "latex.").await;
    let enabled = match settings.get(ENABLED_KEY) {
        Some(value) => value == "true",
        None => keep_existing_latex_working(state).await,
    };
    ENABLED.store(enabled, Ordering::Relaxed);
}

async fn keep_existing_latex_working(state: &AppState) -> bool {
    if !has_latex_content(state).await {
        return false;
    }
    if let Err(error) = save_settings(state, &[(ENABLED_KEY, "true".to_string())]).await {
        tracing::warn!("Could not keep LaTeX turned on for existing LaTeX content: {error}");
    }
    true
}

async fn has_latex_content(state: &AppState) -> bool {
    let document = sqlx::query_as::<_, (String,)>(crate::db::sql("SELECT id FROM documents WHERE language = $1 LIMIT 1"))
        .bind(LATEX_LANGUAGE)
        .fetch_optional(&state.db)
        .await;
    if matches!(document, Ok(Some(_))) {
        return true;
    }
    let project = sqlx::query_as::<_, (String,)>(crate::db::sql("SELECT id FROM projects WHERE LOWER(entrypoint) LIKE $1 LIMIT 1"))
        .bind("%.tex")
        .fetch_optional(&state.db)
        .await;
    matches!(project, Ok(Some(_)))
}

pub async fn own_policy() -> Json<LatexPolicy> {
    Json(LatexPolicy { enabled: is_enabled() })
}

pub async fn get_policy(State(state): State<AppState>, jar: SignedCookieJar) -> Result<Json<LatexPolicy>, ApiError> {
    require_admin(&state, &jar).await?;
    reload(&state).await;
    Ok(Json(LatexPolicy { enabled: is_enabled() }))
}

pub async fn update_policy(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    client: crate::accounts::client_info::ClientInfo,
    Json(payload): Json<LatexPolicy>,
) -> Result<Json<LatexPolicy>, ApiError> {
    let admin_id = require_admin(&state, &jar).await?;
    save_settings(&state, &[(ENABLED_KEY, payload.enabled.to_string())])
        .await
        .map_err(crate::http::server_errors::hidden)?;
    reload(&state).await;

    let summary = if payload.enabled { "LaTeX turned on" } else { "LaTeX turned off" };
    crate::admin::audit::record(&state, &admin_id, &client, "settings.latex", "", summary).await;
    Ok(Json(LatexPolicy { enabled: is_enabled() }))
}
