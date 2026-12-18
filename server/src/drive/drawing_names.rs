//! Drawings are found by their folder path and title, so no two drawings of an owner may
//! share a title in the same folder.

use axum::http::StatusCode;

use crate::compile::latex::DRAWING_LANGUAGE;
use crate::db::sql;
use crate::AppState;

type ApiError = (StatusCode, String);

struct Sibling {
    id: String,
    folder_id: Option<String>,
    title: String,
}

async fn owner_drawings(state: &AppState, owner_id: &str) -> Vec<Sibling> {
    sqlx::query_as::<_, (String, Option<String>, String)>(sql(
        "SELECT id, folder_id, title FROM documents WHERE owner_id = $1 AND language = $2 AND deleted_at IS NULL ORDER BY created_at, id",
    ))
    .bind(owner_id)
    .bind(DRAWING_LANGUAGE)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(id, folder_id, title)| Sibling { id, folder_id, title })
    .collect()
}

fn clashes(siblings: &[Sibling], folder_id: Option<&str>, title: &str, except_id: Option<&str>) -> bool {
    siblings
        .iter()
        .any(|sibling| Some(sibling.id.as_str()) != except_id && sibling.folder_id.as_deref() == folder_id && sibling.title.trim() == title.trim())
}

fn first_free(siblings: &[Sibling], folder_id: Option<&str>, title: &str, except_id: Option<&str>) -> String {
    let base = title.trim();
    (1..)
        .map(|number| if number == 1 { base.to_string() } else { format!("{base} ({number})") })
        .find(|candidate| !clashes(siblings, folder_id, candidate, except_id))
        .unwrap_or_else(|| base.to_string())
}

pub fn taken_message(title: &str) -> String {
    format!("There is already a drawing called \"{}\" in this folder. Choose another name.", title.trim())
}

/// Refuses a title that another of the owner's drawings already has in the folder.
pub async fn require_free(state: &AppState, owner_id: &str, folder_id: Option<&str>, title: &str, except_id: Option<&str>) -> Result<(), ApiError> {
    if clashes(&owner_drawings(state, owner_id).await, folder_id, title, except_id) {
        return Err((StatusCode::CONFLICT, taken_message(title)));
    }
    Ok(())
}

/// The title itself when it is free in the folder, else the title with the first free
/// number after it, such as `Sketch (2)`.
pub async fn free_title(state: &AppState, owner_id: &str, folder_id: Option<&str>, title: &str) -> String {
    first_free(&owner_drawings(state, owner_id).await, folder_id, title, None)
}

/// Renames drawings that came to share a title with an older drawing in the same folder,
/// as restoring from the trash or taking over ownership can do.
pub async fn rename_clashes(state: &AppState, owner_id: &str) {
    let mut siblings = owner_drawings(state, owner_id).await;
    for index in 0..siblings.len() {
        let (older, rest) = siblings.split_at(index);
        let current = &rest[0];
        if !clashes(older, current.folder_id.as_deref(), &current.title, None) {
            continue;
        }
        let title = first_free(&siblings, current.folder_id.as_deref(), &current.title, Some(&current.id));
        let renamed = sqlx::query(sql("UPDATE documents SET title = $1 WHERE id = $2"))
            .bind(&title)
            .bind(&current.id)
            .execute(&state.db)
            .await;
        if renamed.is_ok() {
            siblings[index].title = title;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{clashes, first_free, Sibling};

    fn sibling(id: &str, folder: Option<&str>, title: &str) -> Sibling {
        Sibling { id: id.to_string(), folder_id: folder.map(str::to_string), title: title.to_string() }
    }

    #[test]
    fn titles_clash_only_in_the_same_folder() {
        let siblings = vec![sibling("a", None, "Sketch"), sibling("b", Some("f"), "Plan ")];
        assert!(clashes(&siblings, None, " Sketch", None));
        assert!(!clashes(&siblings, Some("f"), "Sketch", None));
        assert!(clashes(&siblings, Some("f"), "Plan", None));
        assert!(!clashes(&siblings, Some("f"), "Plan", Some("b")));
    }

    #[test]
    fn free_titles_count_up() {
        let siblings = vec![sibling("a", None, "Sketch"), sibling("b", None, "Sketch (2)")];
        assert_eq!(first_free(&siblings, None, "Sketch", None), "Sketch (3)");
        assert_eq!(first_free(&siblings, Some("f"), "Sketch", None), "Sketch");
    }
}
