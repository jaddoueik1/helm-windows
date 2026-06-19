use std::path::{Path, PathBuf};
use crate::model::ClaudeRuntime;
use crate::path_map::{encode_project_path, windows_to_wsl};

/// The path string to feed into folder encoding, in the runtime's own
/// filesystem convention. Native → the Windows path verbatim; WSL → the Linux
/// path (translating a drive path; passing a `/...` path through).
pub fn encoding_path(project_path: &str, runtime: &ClaudeRuntime) -> Option<String> {
    match runtime {
        ClaudeRuntime::Native => Some(project_path.to_string()),
        ClaudeRuntime::Wsl { .. } => {
            if project_path.starts_with('/') {
                Some(project_path.to_string())
            } else {
                windows_to_wsl(project_path)
            }
        }
    }
}

/// `<projects_root>/<encoded path>` — the folder Claude writes JSONL into.
pub fn transcript_dir(projects_root: &Path, path_in_runtime_convention: &str) -> PathBuf {
    projects_root.join(encode_project_path(path_in_runtime_convention))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClaudeRuntime;
    use std::path::Path;

    #[test]
    fn native_encodes_windows_path_as_is() {
        let p = encoding_path(r"C:\Users\me\proj", &ClaudeRuntime::Native).unwrap();
        assert_eq!(p, r"C:\Users\me\proj");
    }

    #[test]
    fn wsl_translates_drive_path_to_mnt() {
        let rt = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        assert_eq!(encoding_path(r"C:\code\app", &rt).unwrap(), "/mnt/c/code/app");
    }

    #[test]
    fn wsl_keeps_linux_path() {
        let rt = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        assert_eq!(encoding_path("/home/me/app", &rt).unwrap(), "/home/me/app");
    }

    #[test]
    fn transcript_dir_joins_root_and_encoded_name() {
        let dir = transcript_dir(Path::new(r"C:\Users\me\.claude\projects"), r"C:\Users\me\proj");
        assert_eq!(dir, Path::new(r"C:\Users\me\.claude\projects").join("C--Users-me-proj"));
    }
}
