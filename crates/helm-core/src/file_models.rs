use serde::Serialize;

/// One directory entry (file or folder). `path` is relative to the project root.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// Result of reading a file. On refusal (`binary`/`too_large`), `content` is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileReadResult {
    pub ok: bool,
    pub content: String,
    pub mtime: i64,
    pub binary: bool,
    pub too_large: bool,
    pub stderr: String,
}

/// Result of a mutating file op. `mtime` is the file's new mtime after a write (else 0).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct FileOpResult {
    pub ok: bool,
    pub mtime: i64,
    pub stderr: String,
}
