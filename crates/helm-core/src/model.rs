use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClaudeRuntime {
    Native,
    Wsl { distro: String },
}

impl Default for ClaudeRuntime {
    fn default() -> Self { ClaudeRuntime::Native }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub runtime: ClaudeRuntime,
    pub added_at: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "default_symbol")]
    pub symbol: String,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub description: Option<String>,
}

fn default_symbol() -> String { "folder".to_string() }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDocument {
    pub version: u32,
    #[serde(default)]
    pub spaces: Vec<Space>,
}

impl Default for WorkspaceDocument {
    fn default() -> Self { Self { version: 1, spaces: vec![] } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_defaults_runtime_to_native_when_missing() {
        let json = r#"{"id":"00000000-0000-0000-0000-000000000001","name":"p","path":"C:\\p","added_at":"2026-06-19T00:00:00Z"}"#;
        let p: Project = serde_json::from_str(json).unwrap();
        assert_eq!(p.runtime, ClaudeRuntime::Native);
    }

    #[test]
    fn project_and_space_default_description_to_none_when_missing() {
        let pjson = r#"{"id":"00000000-0000-0000-0000-000000000001","name":"p","path":"C:\\p","added_at":"2026-06-19T00:00:00Z"}"#;
        let p: Project = serde_json::from_str(pjson).unwrap();
        assert_eq!(p.description, None);

        let sjson = r#"{"id":"00000000-0000-0000-0000-000000000002","name":"s","projects":[]}"#;
        let s: Space = serde_json::from_str(sjson).unwrap();
        assert_eq!(s.description, None);
    }

    #[test]
    fn wsl_runtime_round_trips() {
        let r = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        let s = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<ClaudeRuntime>(&s).unwrap(), r);
        assert!(s.contains("\"distro\":\"Ubuntu\""));
    }

    #[test]
    fn document_round_trips() {
        let doc = WorkspaceDocument {
            version: 1,
            spaces: vec![Space {
                id: Uuid::nil(),
                name: "Personal".into(),
                symbol: "folder".into(),
                projects: vec![],
                description: None,
            }],
        };
        let s = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<WorkspaceDocument>(&s).unwrap(), doc);
    }
}
