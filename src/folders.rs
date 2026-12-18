use std::path::PathBuf;

use axum::Json;
use axum::extract::Query;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::projects::{Failure, refuse};

#[derive(Deserialize)]
pub struct FolderQuery {
    path: Option<String>,
}

// Hidden folders are left out: a clone lives in a visible one.
pub async fn list(Query(query): Query<FolderQuery>) -> Result<Json<Value>, Failure> {
    let path = match query.path.filter(|p| !p.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "HOME is not set"))?,
    };
    if !path.is_absolute() {
        return Err(refuse(StatusCode::BAD_REQUEST, "path must be absolute"));
    }
    let not_a_folder = |_| {
        refuse(
            StatusCode::BAD_REQUEST,
            format!("{} is not a folder", path.display()),
        )
    };
    let mut entries = tokio::fs::read_dir(&path).await.map_err(not_a_folder)?;
    let mut folders = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_folder = entry.metadata().await.is_ok_and(|m| m.is_dir());
        if is_folder && !name.starts_with('.') {
            folders.push(name);
        }
    }
    folders.sort();
    Ok(Json(json!({
        "path": path,
        "parent": path.parent(),
        "folders": folders,
    })))
}
