//! Resolves the file behind a cmux `markdown` tab (`mobile.markdown.read`).
//!
//! The live surface tree carries no path for markdown tabs (`.context/cmux_markdown_surface.md`),
//! but cmux's own session snapshot does: `windows[].tabManager.workspaces[].panels[]` entries with
//! `type: "markdown"` and `markdown.filePath`, whose `id` equals the tree's surface id. The
//! snapshot is an undocumented internal format, so every failure is soft ("not available yet").
//! A tab opened a few seconds ago may not be in it yet (measured ~6 s), hence `NotYetKnown`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub enum MarkdownSurfaceError {
    /// No readable cmux session snapshot on this machine.
    NoSnapshot,
    /// The snapshot does not (yet) list a markdown panel with this surface id.
    NotYetKnown,
}

impl MarkdownSurfaceError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::NoSnapshot => "Could not find the cmux session snapshot on this Mac.",
            Self::NotYetKnown => {
                "cmux has not saved this markdown tab yet. Retrying in a few seconds."
            }
        }
    }
}

/// Finds `markdown.filePath` for the panel whose `id` matches `surface_id` (case-insensitive).
pub fn find_markdown_file(snapshot: &Value, surface_id: &str) -> Option<String> {
    fn walk(value: &Value, surface_id: &str) -> Option<String> {
        match value {
            Value::Object(map) => {
                let is_markdown = map.get("type").and_then(Value::as_str) == Some("markdown");
                if is_markdown
                    && map
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.eq_ignore_ascii_case(surface_id))
                    && let Some(path) = map
                        .get("markdown")
                        .and_then(|m| m.get("filePath"))
                        .and_then(Value::as_str)
                        .filter(|p| !p.is_empty())
                {
                    return Some(path.to_string());
                }
                map.values().find_map(|v| walk(v, surface_id))
            }
            Value::Array(items) => items.iter().find_map(|v| walk(v, surface_id)),
            _ => None,
        }
    }
    if surface_id.is_empty() {
        return None;
    }
    walk(snapshot, surface_id)
}

fn snapshot_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CMUX_SESSION_DIR") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("HOME").map(|h| Path::new(&h).join("Library/Application Support/cmux"))
}

/// `session-*.json` files in `dir`, newest first; the `-previous` backup is never used.
fn snapshot_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("session-") || !name.ends_with(".json") || name.ends_with("-previous.json") {
                return None;
            }
            Some((e.metadata().ok()?.modified().ok()?, path))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().map(|(_, p)| p).collect()
}

/// Looks the surface up in the newest snapshot(s) of `dir`.
pub fn markdown_path_in_dir(dir: &Path, surface_id: &str) -> Result<PathBuf, MarkdownSurfaceError> {
    let files = snapshot_files(dir);
    if files.is_empty() {
        return Err(MarkdownSurfaceError::NoSnapshot);
    }
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let Ok(json) = serde_json::from_str::<Value>(&text) else { continue };
        if let Some(path) = find_markdown_file(&json, surface_id) {
            return Ok(PathBuf::from(path));
        }
    }
    Err(MarkdownSurfaceError::NotYetKnown)
}

pub fn markdown_path_for_surface(surface_id: &str) -> Result<PathBuf, MarkdownSurfaceError> {
    let dir = snapshot_dir().ok_or(MarkdownSurfaceError::NoSnapshot)?;
    markdown_path_in_dir(&dir, surface_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn snapshot(id: &str, path: &str) -> Value {
        json!({ "windows": [{ "tabManager": { "workspaces": [{ "panels": [
            { "id": "TERM-1", "type": "terminal" },
            { "id": id, "stableSurfaceId": "OTHER", "type": "markdown", "markdown": { "filePath": path } },
        ] }] } }] })
    }

    #[test]
    fn finds_path_by_surface_id_case_insensitively() {
        let snap = snapshot("B08D5486-267D", "/repo/README.md");
        assert_eq!(find_markdown_file(&snap, "B08D5486-267D").as_deref(), Some("/repo/README.md"));
        assert_eq!(find_markdown_file(&snap, "b08d5486-267d").as_deref(), Some("/repo/README.md"));
        // `stableSurfaceId` is a different value and must not match.
        assert_eq!(find_markdown_file(&snap, "OTHER"), None);
        assert_eq!(find_markdown_file(&snap, "TERM-1"), None);
        assert_eq!(find_markdown_file(&snap, ""), None);
    }

    #[test]
    fn newest_snapshot_wins_and_previous_is_ignored() {
        let dir = std::env::temp_dir().join(format!(
            "cmob-md-surface-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(markdown_path_in_dir(&dir, "X"), Err(MarkdownSurfaceError::NoSnapshot));

        std::fs::write(
            dir.join("session-com.cmuxterm.app-previous.json"),
            snapshot("OLD", "/old.md").to_string(),
        )
        .unwrap();
        // Only the backup exists: treated as no snapshot, never read.
        assert_eq!(markdown_path_in_dir(&dir, "OLD"), Err(MarkdownSurfaceError::NoSnapshot));

        std::fs::write(dir.join("session-com.cmuxterm.app.json"), snapshot("NEW", "/new.md").to_string()).unwrap();
        assert_eq!(markdown_path_in_dir(&dir, "NEW"), Ok(PathBuf::from("/new.md")));
        assert_eq!(markdown_path_in_dir(&dir, "OLD"), Err(MarkdownSurfaceError::NotYetKnown));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
