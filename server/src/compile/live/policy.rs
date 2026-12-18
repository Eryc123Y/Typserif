use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use axum::{extract::State, http::StatusCode, Json};
use axum_extra::extract::cookie::SignedCookieJar;
use serde::{Deserialize, Serialize};

use crate::admin::site_settings::{load_settings, save_settings};
use crate::admin::users::require_admin;
use crate::compile::compiler::env_usize;
use crate::AppState;

const PER_USER_KEY: &str = "live_preview.max_per_user";
const PER_ADDRESS_KEY: &str = "live_preview.max_per_address";
const HIGHEST_PER_USER: usize = 1000;
const HIGHEST_PER_ADDRESS: usize = 10_000;
const COMPILE_DELAY_KEY: &str = "live_preview.compile_delay_ms";
const HIGHEST_COMPILE_DELAY_MS: u64 = 2000;
const DELAY_NOT_SET: u64 = u64::MAX;

static MAX_PER_USER: AtomicUsize = AtomicUsize::new(0);
static MAX_PER_ADDRESS: AtomicUsize = AtomicUsize::new(0);
static COMPILE_DELAY_MS: AtomicU64 = AtomicU64::new(DELAY_NOT_SET);

type ApiError = (StatusCode, String);

#[derive(Serialize, Deserialize)]
pub struct LivePreviewPolicy {
    pub max_per_user: usize,
    pub max_per_address: usize,
    #[serde(default)]
    pub compile_delay_ms: u64,
}

pub fn max_per_user() -> usize {
    match MAX_PER_USER.load(Ordering::Relaxed) {
        0 => env_usize("PREVIEW_MAX_CONNECTIONS_PER_USER", 40).max(1),
        limit => limit,
    }
}

pub fn max_per_address() -> usize {
    match MAX_PER_ADDRESS.load(Ordering::Relaxed) {
        0 => env_usize("PREVIEW_MAX_CONNECTIONS_PER_ADDRESS", 200).max(1),
        limit => limit,
    }
}

fn compile_delay_ms() -> u64 {
    let millis = match COMPILE_DELAY_MS.load(Ordering::Relaxed) {
        DELAY_NOT_SET => env_usize("PREVIEW_COMPILE_DELAY_MS", 0) as u64,
        millis => millis,
    };
    millis.min(HIGHEST_COMPILE_DELAY_MS)
}

pub fn compile_delay() -> Duration {
    Duration::from_millis(compile_delay_ms())
}

fn current_policy() -> LivePreviewPolicy {
    LivePreviewPolicy { max_per_user: max_per_user(), max_per_address: max_per_address(), compile_delay_ms: compile_delay_ms() }
}

pub async fn reload(state: &AppState) {
    let settings = load_settings(state, "live_preview.").await;
    let number = |key: &str| settings.get(key).and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
    MAX_PER_USER.store(number(PER_USER_KEY), Ordering::Relaxed);
    MAX_PER_ADDRESS.store(number(PER_ADDRESS_KEY), Ordering::Relaxed);
    let delay = settings.get(COMPILE_DELAY_KEY).and_then(|value| value.parse::<u64>().ok()).unwrap_or(DELAY_NOT_SET);
    COMPILE_DELAY_MS.store(delay, Ordering::Relaxed);
}

pub async fn get_policy(State(state): State<AppState>, jar: SignedCookieJar) -> Result<Json<LivePreviewPolicy>, ApiError> {
    require_admin(&state, &jar).await?;
    reload(&state).await;
    Ok(Json(current_policy()))
}

pub async fn update_policy(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    client: crate::accounts::client_info::ClientInfo,
    Json(payload): Json<LivePreviewPolicy>,
) -> Result<Json<LivePreviewPolicy>, ApiError> {
    let admin_id = require_admin(&state, &jar).await?;
    if !(1..=HIGHEST_PER_USER).contains(&payload.max_per_user) {
        return Err((StatusCode::BAD_REQUEST, format!("Previews for each person must be between 1 and {HIGHEST_PER_USER}")));
    }
    if !(1..=HIGHEST_PER_ADDRESS).contains(&payload.max_per_address) {
        return Err((StatusCode::BAD_REQUEST, format!("Previews for each address must be between 1 and {HIGHEST_PER_ADDRESS}")));
    }
    if payload.compile_delay_ms > HIGHEST_COMPILE_DELAY_MS {
        return Err((StatusCode::BAD_REQUEST, format!("The compile delay must be between 0 and {HIGHEST_COMPILE_DELAY_MS} ms")));
    }

    save_settings(
        &state,
        &[
            (PER_USER_KEY, payload.max_per_user.to_string()),
            (PER_ADDRESS_KEY, payload.max_per_address.to_string()),
            (COMPILE_DELAY_KEY, payload.compile_delay_ms.to_string()),
        ],
    )
    .await
    .map_err(crate::http::server_errors::hidden)?;
    reload(&state).await;

    let summary = format!(
        "{} for each person, {} for each address, {} ms compile delay",
        payload.max_per_user, payload.max_per_address, payload.compile_delay_ms
    );
    crate::admin::audit::record(&state, &admin_id, &client, "settings.live_preview", "", &summary).await;
    Ok(Json(current_policy()))
}
