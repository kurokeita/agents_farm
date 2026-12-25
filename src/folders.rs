use std::path::PathBuf;

use axum::Json;
use axum::extract::Query;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::projects::{Failure, bad_request};

#[derive(Deserialize)]
pub struct FolderQuery {
    path: Option<String>,
    #[serde(default)]
    files: bool,
}

// Hidden entries show only beside files: a clone lives in a visible folder, but its files may not.
pub async fn list(Query(query): Query<FolderQuery>) -> Result<Json<Value>, Failure> {
    let path = match query.path.filter(|p| !p.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| bad_request("HOME is not set"))?,
    };
    if !path.is_absolute() {
        return Err(bad_request("path must be absolute"));
    }
    let not_a_folder = |_| bad_request(format!("{} is not a folder", path.display()));
    let mut entries = tokio::fs::read_dir(&path).await.map_err(not_a_folder)?;
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || (name.starts_with('.') && !query.files) {
            continue;
        }
        // Through the path, so a link to a folder counts as one.
        match tokio::fs::metadata(entry.path()).await {
            Ok(m) if m.is_dir() => folders.push(name),
            Ok(m) if m.is_file() && query.files => files.push(name),
            _ => {}
        }
    }
    folders.sort();
    files.sort();
    Ok(Json(json!({
        "path": path,
        "parent": path.parent(),
        "folders": folders,
        "files": files,
    })))
}
