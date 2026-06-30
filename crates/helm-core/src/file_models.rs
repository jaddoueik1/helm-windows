use serde::Serialize;

/// One directory entry (file or folder). `path` is relative to the project root.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// Result of reading a file. On refusal (`binary`/`too_large`), `content` is empty.
/// `read_only` is true for files over the edit cap (2 MiB) but under the view cap (10 MiB).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileReadResult {
    pub ok: bool,
    pub content: String,
    pub mtime: i64,
    pub binary: bool,
    pub too_large: bool,
    pub read_only: bool,
    pub stderr: String,
}

/// Result of a mutating file op. `mtime` is the file's new mtime after a write (else 0).
/// `trashed` is true when a delete moved the target to the OS Trash/Recycle Bin (vs a hard delete).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileOpResult {
    pub ok: bool,
    pub mtime: i64,
    pub trashed: bool,
    pub stderr: String,
}

/// Result of formatting a buffer through a stdin→stdout formatter.
/// On `ok`, `formatted` holds the formatted text; on failure `stderr` explains why and the caller keeps the original.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileFormatResult {
    pub ok: bool,
    pub formatted: String,
    pub stderr: String,
}

/// Result of a directory listing for quick-open. `truncated` is true when the 20 000 path cap was hit.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileListResult {
    pub paths: Vec<String>,
    pub truncated: bool,
}

/// Result of reading raw bytes (for image/binary preview). `base64` is standard base64-encoded content.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileBytesResult {
    pub ok: bool,
    pub base64: String,
    pub mime: String,
    pub too_large: bool,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchMatch {
    pub path: String,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
}
