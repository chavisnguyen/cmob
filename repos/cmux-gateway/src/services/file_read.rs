//! Read-only file preview for markdown, text, and workspace source files (`mobile.file.read`).
//!
//! Mirrors what cmux does when a path in the conversation is clicked (`cmux markdown open <path>`
//! opens a read-only, live-reloading panel; see `.context/cmux_markdown_surface.md`), and extends
//! it to workspace code/config files plus allowlisted external agent plan directories
//! (`~/.claude/plans`, `~/.codex/plans`). Safety model: the file must resolve (after symlink
//! canonicalisation) inside the workspace directory or an allowlisted plan directory, have an
//! allow-listed text/code extension, contain no NUL bytes, and is capped at `MAX_BYTES`.

use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_BYTES: u64 = 512 * 1024;
const MARKDOWN_EXTENSIONS: [&str; 4] = ["md", "mdx", "markdown", "txt"];
const WORKSPACE_TEXT_EXTENSIONS: &[&str] = &[
    "md", "mdx", "markdown", "txt",
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts",
    "json", "jsonc", "toml", "yaml", "yml", "ini", "conf", "cfg", "lock",
    "css", "scss", "sass", "less", "html", "htm", "xml", "svg",
    "py", "pyi", "go", "mod", "sum", "swift", "kt", "kts", "java",
    "c", "cc", "cpp", "cxx", "h", "hh", "hpp",
    "sh", "bash", "zsh", "fish", "ps1",
    "sql", "graphql", "gql", "proto", "prisma",
    "rb", "php", "lua", "zig", "nix", "ex", "exs", "erl", "hs", "ml", "mli",
    "diff", "patch", "log", "csv", "tsv", "vue", "svelte", "astro",
];
const WORKSPACE_TEXT_FILENAMES: &[&str] = &[
    "Makefile",
    "Dockerfile",
    "Containerfile",
    "Justfile",
    "Rakefile",
    "Gemfile",
    "Procfile",
    "LICENSE",
    "README",
    "CHANGELOG",
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".prettierrc",
    ".eslintrc",
    ".npmrc",
    ".nvmrc",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileRead {
    /// Path relative to the workspace directory (or absolute path for external plan files).
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mtime_ms: u64,
    /// `true` when the caller's `since_mtime_ms` matches: `content` is then empty.
    pub unchanged: bool,
    pub truncated: bool,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileReadError {
    InvalidPath,
    NotFound,
    Ambiguous { name: String, matches: Vec<String> },
    OutsideWorkspace,
    UnsupportedType,
    BinaryFile,
    NotAFile,
    Io(String),
}

impl FileReadError {
    pub fn message(&self) -> String {
        match self {
            Self::InvalidPath => "Invalid file path.".into(),
            Self::NotFound => "File not found in this workspace.".into(),
            Self::Ambiguous { name, matches } => format!(
                "Multiple files named \"{name}\" found in this workspace:\n{}",
                matches
                    .iter()
                    .map(|m| format!("- {m}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Self::OutsideWorkspace => "File is outside this workspace.".into(),
            Self::UnsupportedType => "This file type cannot be opened in the text viewer.".into(),
            Self::BinaryFile => "Binary files cannot be opened in the text viewer.".into(),
            Self::NotAFile => "Path is not a file.".into(),
            Self::Io(e) => format!("Could not read file: {e}"),
        }
    }
}

fn default_external_plan_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".claude").join("plans"));
        dirs.push(home.join(".codex").join("plans"));
    }
    dirs
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

fn is_markdown_or_text_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MARKDOWN_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

fn is_workspace_text_file(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && WORKSPACE_TEXT_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(ext))
    {
        return true;
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            WORKSPACE_TEXT_FILENAMES
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(name))
        })
}

const SKIP_SEARCH_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".next",
    ".turbo",
    ".venv",
    "__pycache__",
    ".cache",
    "build",
    "out",
];
const MAX_SEARCH_DEPTH: usize = 8;
const MAX_SEARCH_ENTRIES: usize = 5_000;
const MAX_AMBIGUOUS_MATCHES: usize = 20;

fn is_bare_searchable_filename(raw: &str) -> bool {
    !raw.is_empty()
        && raw != "."
        && raw != ".."
        && !raw.starts_with('~')
        && !raw.contains('/')
        && !raw.contains('\\')
        && is_workspace_text_file(Path::new(raw))
}

/// Walks `root_canon` for an exact filename match. Returns `Ok(Some((canon, rel)))` when unique,
/// `Ok(None)` when absent, or `Err(sorted_rel_paths)` when 2+ matches exist.
fn find_workspace_file_by_name(
    root_canon: &Path,
    filename: &str,
) -> Result<Option<(PathBuf, String)>, Vec<String>> {
    let mut stack: Vec<(PathBuf, usize)> = vec![(root_canon.to_path_buf(), 0)];
    let mut visited = 0usize;
    let mut found: Vec<(PathBuf, String)> = Vec::new();

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_SEARCH_ENTRIES {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if ft.is_dir() {
                if depth < MAX_SEARCH_DEPTH && !SKIP_SEARCH_DIRS.contains(&name_str) {
                    stack.push((entry.path(), depth + 1));
                }
                continue;
            }
            if ft.is_file() && name_str == filename {
                let path = entry.path();
                if let Ok(canon) = path.canonicalize()
                    && canon.starts_with(root_canon)
                {
                    let rel = canon
                        .strip_prefix(root_canon)
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| name_str.to_string());
                    found.push((canon, rel));
                }
            }
        }
        if visited > MAX_SEARCH_ENTRIES {
            break;
        }
    }

    match found.len() {
        0 => Ok(None),
        1 => Ok(found.into_iter().next()),
        _ => {
            let mut rels: Vec<String> = found.into_iter().map(|(_, rel)| rel).collect();
            rels.sort();
            rels.truncate(MAX_AMBIGUOUS_MATCHES);
            Err(rels)
        }
    }
}

/// Resolves `raw` (relative to `root`, absolute, `~/...`, or `file://`) and reads it if allowed.
pub fn read_workspace_file(
    root: &Path,
    raw: &str,
    since_mtime_ms: Option<u64>,
) -> Result<FileRead, FileReadError> {
    read_workspace_file_with_allowlist(root, raw, since_mtime_ms, &default_external_plan_dirs())
}

pub fn read_workspace_file_with_allowlist(
    root: &Path,
    raw: &str,
    since_mtime_ms: Option<u64>,
    external_dirs: &[PathBuf],
) -> Result<FileRead, FileReadError> {
    let raw = raw.trim();
    let raw = raw.strip_prefix("file://").unwrap_or(raw);
    if raw.is_empty() || raw.contains('\0') || raw.len() > 4096 {
        return Err(FileReadError::InvalidPath);
    }

    let is_tilde = raw.starts_with("~/");
    let candidate = if is_tilde {
        expand_tilde(raw)
    } else {
        PathBuf::from(raw)
    };
    let explicit_external_candidate = candidate.is_absolute();
    let joined: PathBuf = if explicit_external_candidate {
        candidate
    } else {
        root.join(candidate)
    };

    let root_canon = root.canonicalize().map_err(|e| FileReadError::Io(e.to_string()))?;
    let canon = match joined.canonicalize() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if is_bare_searchable_filename(raw) {
                match find_workspace_file_by_name(&root_canon, raw) {
                    Ok(Some((found_canon, rel_path))) => {
                        return read_checked_file(&found_canon, rel_path, since_mtime_ms);
                    }
                    Ok(None) => return Err(FileReadError::NotFound),
                    Err(matches) => {
                        return Err(FileReadError::Ambiguous {
                            name: raw.to_string(),
                            matches,
                        });
                    }
                }
            }
            return Err(FileReadError::NotFound);
        }
        Err(e) => return Err(FileReadError::Io(e.to_string())),
    };

    // `canonicalize` resolved `..` and symlinks, so a prefix check is a real containment check.
    if canon.starts_with(&root_canon) {
        if !is_workspace_text_file(&canon) {
            return Err(FileReadError::UnsupportedType);
        }
        let path = canon
            .strip_prefix(&root_canon)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| {
                canon
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        return read_checked_file(&canon, path, since_mtime_ms);
    }

    if explicit_external_candidate {
        let in_external = external_dirs
            .iter()
            .filter_map(|dir| dir.canonicalize().ok())
            .any(|dir_canon| canon.starts_with(&dir_canon));
        if in_external {
            if !is_markdown_or_text_ext(&canon) {
                return Err(FileReadError::UnsupportedType);
            }
            let display = canon.to_string_lossy().into_owned();
            return read_checked_file(&canon, display, since_mtime_ms);
        }
    }

    Err(FileReadError::OutsideWorkspace)
}

/// Reads the markdown/text file behind a cmux markdown tab (`file`, taken from cmux's own session
/// snapshot, so the user already opened it on the Mac) or a file inside that file's directory
/// (`rel`, for links within the document). `path` in the result is always absolute so the viewer
/// can resolve further relative links.
pub fn read_markdown_surface_file(
    file: &Path,
    rel: Option<&str>,
    since_mtime_ms: Option<u64>,
) -> Result<FileRead, FileReadError> {
    let canon = file.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FileReadError::NotFound,
        _ => FileReadError::Io(e.to_string()),
    })?;
    match rel.map(str::trim).filter(|r| !r.is_empty()) {
        None => {
            if !is_markdown_or_text_ext(&canon) {
                return Err(FileReadError::UnsupportedType);
            }
            let display = canon.to_string_lossy().into_owned();
            read_checked_file(&canon, display, since_mtime_ms)
        }
        Some(rel) => {
            let root = canon.parent().ok_or(FileReadError::InvalidPath)?;
            let mut read = read_workspace_file_with_allowlist(root, rel, since_mtime_ms, &[])?;
            if !Path::new(&read.path).is_absolute() {
                read.path = root.join(&read.path).to_string_lossy().into_owned();
            }
            // Sibling links inside a cmux markdown surface stay restricted to markdown/text
            // unless opened inside a workspace tab.
            if !is_markdown_or_text_ext(Path::new(&read.path)) {
                return Err(FileReadError::UnsupportedType);
            }
            Ok(read)
        }
    }
}

/// Size cap, NUL-byte binary guard, and mtime read for an already containment-checked canonical path.
fn read_checked_file(
    canon: &Path,
    path: String,
    since_mtime_ms: Option<u64>,
) -> Result<FileRead, FileReadError> {
    let meta = std::fs::metadata(canon).map_err(|e| FileReadError::Io(e.to_string()))?;
    if !meta.is_file() {
        return Err(FileReadError::NotAFile);
    }
    let size = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let name = canon.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

    if since_mtime_ms == Some(mtime_ms) {
        return Ok(FileRead { path, name, size, mtime_ms, unchanged: true, truncated: false, content: String::new() });
    }

    let mut buf = Vec::new();
    std::fs::File::open(canon)
        .and_then(|f| f.take(MAX_BYTES).read_to_end(&mut buf))
        .map_err(|e| FileReadError::Io(e.to_string()))?;
    if buf.contains(&0) {
        return Err(FileReadError::BinaryFile);
    }
    Ok(FileRead {
        path,
        name,
        size,
        mtime_ms,
        unchanged: false,
        truncated: size > MAX_BYTES,
        content: String::from_utf8_lossy(&buf).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cmob-file-read-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn reads_relative_and_absolute_inside_workspace() {
        let root = scratch();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/plan.md"), "# Plan\n").unwrap();
        let rel = read_workspace_file(&root, "docs/plan.md", None).unwrap();
        assert_eq!(rel.content, "# Plan\n");
        assert_eq!(rel.path, "docs/plan.md");
        assert_eq!(rel.name, "plan.md");
        let abs = read_workspace_file(&root, root.join("docs/plan.md").to_str().unwrap(), None).unwrap();
        assert_eq!(abs.content, rel.content);
        let url = format!("file://{}", root.join("docs/plan.md").display());
        assert_eq!(read_workspace_file(&root, &url, None).unwrap().content, rel.content);
    }

    #[test]
    fn rejects_escape_via_dotdot_absolute_and_symlink() {
        let root = scratch();
        let outside = scratch();
        std::fs::write(outside.join("secret.md"), "nope").unwrap();
        let dotdot = format!("../{}/secret.md", outside.file_name().unwrap().to_string_lossy());
        assert_eq!(read_workspace_file(&root, &dotdot, None), Err(FileReadError::OutsideWorkspace));
        assert_eq!(
            read_workspace_file(&root, outside.join("secret.md").to_str().unwrap(), None),
            Err(FileReadError::OutsideWorkspace)
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.md"), root.join("link.md")).unwrap();
            assert_eq!(read_workspace_file(&root, "link.md", None), Err(FileReadError::OutsideWorkspace));
        }
    }

    #[test]
    fn reads_workspace_code_and_rejects_unsupported_binary_and_bad_input() {
        let root = scratch();
        std::fs::write(root.join("a.rs"), "fn main(){}").unwrap();
        std::fs::write(root.join("Makefile"), "all:\n\techo hi\n").unwrap();
        std::fs::write(root.join("photo.png"), b"not really png").unwrap();
        std::fs::write(root.join("nulls.txt"), b"abc\0def").unwrap();
        std::fs::create_dir_all(root.join("dir.md")).unwrap();

        let rs = read_workspace_file(&root, "a.rs", None).unwrap();
        assert_eq!(rs.content, "fn main(){}");
        assert_eq!(rs.path, "a.rs");
        assert_eq!(read_workspace_file(&root, "Makefile", None).unwrap().name, "Makefile");

        assert_eq!(read_workspace_file(&root, "photo.png", None), Err(FileReadError::UnsupportedType));
        assert_eq!(read_workspace_file(&root, "nulls.txt", None), Err(FileReadError::BinaryFile));
        assert_eq!(read_workspace_file(&root, "missing.md", None), Err(FileReadError::NotFound));
        assert_eq!(read_workspace_file(&root, "dir.md", None), Err(FileReadError::NotAFile));
        assert_eq!(read_workspace_file(&root, "", None), Err(FileReadError::InvalidPath));
        assert_eq!(read_workspace_file(&root, "a\0.md", None), Err(FileReadError::InvalidPath));
    }

    #[test]
    fn reads_allowlisted_external_plan_dirs_only_for_markdown_and_absolute_paths() {
        let root = scratch();
        let plans = scratch();
        let outside = scratch();
        std::fs::write(plans.join("sprint.md"), "# Sprint\n").unwrap();
        std::fs::write(plans.join("secret.json"), "{}").unwrap();
        std::fs::write(outside.join("other.md"), "nope").unwrap();

        let allow = vec![plans.clone()];
        let abs_plan = plans.join("sprint.md");
        let got = read_workspace_file_with_allowlist(
            &root,
            abs_plan.to_str().unwrap(),
            None,
            &allow,
        )
        .unwrap();
        assert_eq!(got.content, "# Sprint\n");
        assert_eq!(got.path, abs_plan.to_string_lossy());

        // Non-markdown files inside external plan dirs stay blocked.
        assert_eq!(
            read_workspace_file_with_allowlist(
                &root,
                plans.join("secret.json").to_str().unwrap(),
                None,
                &allow,
            ),
            Err(FileReadError::UnsupportedType)
        );

        // Relative `..` traversal must not escape the workspace even into an allowlisted dir.
        let rel_to_plan = format!("../{}/sprint.md", plans.file_name().unwrap().to_string_lossy());
        assert_eq!(
            read_workspace_file_with_allowlist(&root, &rel_to_plan, None, &allow),
            Err(FileReadError::OutsideWorkspace)
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("other.md"), plans.join("escape.md")).unwrap();
            assert_eq!(
                read_workspace_file_with_allowlist(
                    &root,
                    plans.join("escape.md").to_str().unwrap(),
                    None,
                    &allow,
                ),
                Err(FileReadError::OutsideWorkspace)
            );
        }
    }

    #[test]
    fn markdown_surface_reads_its_file_and_siblings_only() {
        let root = scratch();
        let outside = scratch();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("README.md"), "# Readme\n").unwrap();
        std::fs::write(root.join("docs/guide.md"), "guide").unwrap();
        std::fs::write(root.join("notes.rs"), "fn main(){}").unwrap();
        std::fs::write(outside.join("secret.md"), "nope").unwrap();
        let tab = root.join("README.md");

        // The tab's own file: absolute path in the result, no workspace involved.
        let own = read_markdown_surface_file(&tab, None, None).unwrap();
        assert_eq!(own.content, "# Readme\n");
        assert_eq!(own.path, tab.canonicalize().unwrap().to_string_lossy());
        assert!(read_markdown_surface_file(&tab, Some(""), None).is_ok());

        // Links inside the document resolve against its directory (absolute result path).
        let linked = read_markdown_surface_file(&tab, Some("docs/guide.md"), None).unwrap();
        assert_eq!(linked.content, "guide");
        assert_eq!(linked.path, root.join("docs/guide.md").to_string_lossy());

        // Escapes, other file types and missing files are still rejected.
        let dotdot = format!("../{}/secret.md", outside.file_name().unwrap().to_string_lossy());
        assert_eq!(read_markdown_surface_file(&tab, Some(&dotdot), None), Err(FileReadError::OutsideWorkspace));
        assert_eq!(read_markdown_surface_file(&tab, Some("notes.rs"), None), Err(FileReadError::UnsupportedType));
        assert_eq!(read_markdown_surface_file(&tab, Some("missing.md"), None), Err(FileReadError::NotFound));

        // A tab pointing at a non-markdown file is not readable either.
        assert_eq!(
            read_markdown_surface_file(&root.join("notes.rs"), None, None),
            Err(FileReadError::UnsupportedType)
        );
        // mtime short-circuit works for the tab file.
        let again = read_markdown_surface_file(&tab, None, Some(own.mtime_ms)).unwrap();
        assert!(again.unchanged && again.content.is_empty());
    }

    #[test]
    fn truncates_large_files_and_reports_unchanged() {
        let root = scratch();
        std::fs::write(root.join("big.MD"), vec![b'a'; (MAX_BYTES + 10) as usize]).unwrap();
        let r = read_workspace_file(&root, "big.MD", None).unwrap();
        assert!(r.truncated);
        assert_eq!(r.content.len() as u64, MAX_BYTES);
        assert_eq!(r.size, MAX_BYTES + 10);
        let again = read_workspace_file(&root, "big.MD", Some(r.mtime_ms)).unwrap();
        assert!(again.unchanged && again.content.is_empty());
    }

    #[test]
    fn resolves_unique_bare_filename_in_subdir_and_reports_ambiguous() {
        let root = scratch();
        std::fs::create_dir_all(root.join("work/2026-12-08-sprint-demo")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(
            root.join("work/2026-12-08-sprint-demo/demo-uat.md"),
            "# UAT\n",
        )
        .unwrap();
        // Ignored dirs must not create false ambiguity.
        std::fs::write(root.join("node_modules/pkg/demo-uat.md"), "ignored").unwrap();

        let unique = read_workspace_file(&root, "demo-uat.md", None).unwrap();
        assert_eq!(unique.path, "work/2026-12-08-sprint-demo/demo-uat.md");
        assert_eq!(unique.content, "# UAT\n");

        // Multiple matches outside ignored dirs must return Ambiguous instead of guessing.
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(root.join("apps/web")).unwrap();
        std::fs::write(root.join("docs/README.md"), "a").unwrap();
        std::fs::write(root.join("apps/web/README.md"), "b").unwrap();

        let err = read_workspace_file(&root, "README.md", None).unwrap_err();
        assert_eq!(
            err,
            FileReadError::Ambiguous {
                name: "README.md".into(),
                matches: vec!["apps/web/README.md".into(), "docs/README.md".into()],
            }
        );
    }
}
