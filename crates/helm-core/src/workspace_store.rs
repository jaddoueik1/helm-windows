use std::path::PathBuf;
use uuid::Uuid;
use crate::model::{Project, Space, WorkspaceDocument};

/// In-memory spaces/projects with JSON persistence. Mutations take fully-formed
/// values (ids/timestamps supplied by the caller) so the store stays
/// deterministic and testable. Every mutation auto-saves; `save()` is also
/// public for explicit flushes.
pub struct WorkspaceStore {
    pub spaces: Vec<Space>,
    path: PathBuf,
}

impl WorkspaceStore {
    pub fn load(path: PathBuf) -> Self {
        let spaces = std::fs::read(&path).ok()
            .and_then(|d| serde_json::from_slice::<WorkspaceDocument>(&d).ok())
            .map(|doc| doc.spaces)
            .unwrap_or_default();
        Self { spaces, path }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() { std::fs::create_dir_all(parent)?; }
        let doc = WorkspaceDocument { version: 1, spaces: self.spaces.clone() };
        let data = serde_json::to_vec_pretty(&doc)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(&self.path, data)
    }

    pub fn add_space(&mut self, space: Space) {
        self.spaces.push(space);
        let _ = self.save();
    }

    pub fn remove_space(&mut self, id: Uuid) {
        self.spaces.retain(|s| s.id != id);
        let _ = self.save();
    }

    pub fn update_space(&mut self, id: Uuid, name: String, description: Option<String>) {
        let Some(s) = self.spaces.iter_mut().find(|s| s.id == id) else { return; };
        s.name = name.trim().to_string();
        s.description = description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let _ = self.save();
    }

    /// Returns false if the space is missing or the path already exists in it.
    pub fn add_project(&mut self, space_id: Uuid, project: Project) -> bool {
        let Some(s) = self.spaces.iter_mut().find(|s| s.id == space_id) else { return false; };
        if s.projects.iter().any(|p| p.path == project.path) { return false; }
        s.projects.push(project);
        let _ = self.save();
        true
    }

    pub fn remove_project(&mut self, id: Uuid) {
        for s in &mut self.spaces { s.projects.retain(|p| p.id != id); }
        let _ = self.save();
    }

    pub fn update_project(&mut self, id: Uuid, name: String, description: Option<String>) {
        for s in &mut self.spaces {
            if let Some(p) = s.projects.iter_mut().find(|p| p.id == id) {
                p.name = name.trim().to_string();
                p.description = description
                    .map(|d| d.trim().to_string())
                    .filter(|d| !d.is_empty());
                let _ = self.save();
                return;
            }
        }
    }

    pub fn project(&self, id: Uuid) -> Option<&Project> {
        self.spaces.iter().flat_map(|s| &s.projects).find(|p| p.id == id)
    }

    pub fn all_projects(&self) -> Vec<&Project> {
        self.spaces.iter().flat_map(|s| &s.projects).collect()
    }

    /// The space id that owns a project, if any.
    pub fn space_of_project(&self, project_id: Uuid) -> Option<Uuid> {
        self.spaces.iter().find(|s| s.projects.iter().any(|p| p.id == project_id)).map(|s| s.id)
    }

    /// Project paths in a space.
    pub fn project_paths_in_space(&self, space_id: Uuid) -> Vec<String> {
        self.spaces.iter().find(|s| s.id == space_id)
            .map(|s| s.projects.iter().map(|p| p.path.clone()).collect()).unwrap_or_default()
    }

    /// A representative runtime for a space (the first project's runtime).
    pub fn space_runtime(&self, space_id: Uuid) -> Option<crate::model::ClaudeRuntime> {
        self.spaces.iter().find(|s| s.id == space_id)
            .and_then(|s| s.projects.first()).map(|p| p.runtime.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClaudeRuntime, Project, Space};
    use uuid::Uuid;

    fn space(name: &str) -> Space {
        Space { id: Uuid::new_v4(), name: name.into(), symbol: "folder".into(), projects: vec![], description: None }
    }
    fn project(path: &str) -> Project {
        Project { id: Uuid::new_v4(), name: "p".into(), path: path.into(),
                  runtime: ClaudeRuntime::Native, added_at: "2026-06-19T00:00:00Z".into(), description: None }
    }

    #[test]
    fn add_and_persist_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");

        let mut store = WorkspaceStore::load(path.clone());
        let s = space("Personal");
        let sid = s.id;
        store.add_space(s);
        assert!(store.add_project(sid, project(r"C:\a")));
        store.save().unwrap();

        let reloaded = WorkspaceStore::load(path);
        assert_eq!(reloaded.spaces.len(), 1);
        assert_eq!(reloaded.spaces[0].projects.len(), 1);
        assert_eq!(reloaded.spaces[0].projects[0].path, r"C:\a");
    }

    #[test]
    fn duplicate_project_path_in_same_space_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        assert!(store.add_project(sid, project(r"C:\a")));
        assert!(!store.add_project(sid, project(r"C:\a")));
        assert_eq!(store.spaces[0].projects.len(), 1);
    }

    #[test]
    fn update_space_sets_name_and_description() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        store.update_space(sid, "Renamed".into(), Some("A note.".into()));
        assert_eq!(store.spaces[0].name, "Renamed");
        assert_eq!(store.spaces[0].description, Some("A note.".into()));
    }

    #[test]
    fn update_space_trims_and_nils_empty_description() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        store.update_space(sid, "  Renamed  ".into(), Some("   ".into()));
        assert_eq!(store.spaces[0].name, "Renamed");
        assert_eq!(store.spaces[0].description, None);
    }

    #[test]
    fn update_space_is_noop_for_unknown_id() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        store.update_space(Uuid::new_v4(), "X".into(), None);
        assert!(store.spaces.is_empty());
    }

    #[test]
    fn update_project_sets_name_and_description() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        store.update_project(pid, "Renamed".into(), Some("Notes.".into()));
        assert_eq!(store.spaces[0].projects[0].name, "Renamed");
        assert_eq!(store.spaces[0].projects[0].description, Some("Notes.".into()));
    }

    #[test]
    fn update_project_trims_and_nils_empty_description() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        store.update_project(pid, "  Renamed  ".into(), Some("  \n  ".into()));
        assert_eq!(store.spaces[0].projects[0].name, "Renamed");
        assert_eq!(store.spaces[0].projects[0].description, None);
    }

    #[test]
    fn update_project_persists_across_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.json");
        let mut store = WorkspaceStore::load(path.clone());
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        store.update_project(pid, "Renamed".into(), Some("Notes.".into()));

        let reloaded = WorkspaceStore::load(path);
        assert_eq!(reloaded.spaces[0].projects[0].name, "Renamed");
        assert_eq!(reloaded.spaces[0].projects[0].description, Some("Notes.".into()));
    }

    #[test]
    fn remove_project_finds_it_across_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        store.remove_project(pid);
        assert!(store.spaces[0].projects.is_empty());
    }

    #[test]
    fn missing_file_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorkspaceStore::load(dir.path().join("nope.json"));
        assert!(store.spaces.is_empty());
    }

    #[test]
    fn finds_space_of_project_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        assert_eq!(store.space_of_project(pid), Some(sid));
        assert_eq!(store.project_paths_in_space(sid), vec![r"C:\a".to_string()]);
    }
}
