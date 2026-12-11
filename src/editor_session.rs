use crate::annotations::Position;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Buffer {
    pub file: PathBuf,
    pub cursor: Position,
    pub scroll: usize,
    pub column: usize,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub buffers: Vec<Buffer>,
    pub active: Option<PathBuf>,
    #[serde(skip)]
    pub fingerprint: Option<String>,
}
fn safe(root: &Path, file: &Path) -> bool {
    !file.is_absolute()
        && file
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        && file
            .components()
            .next()
            .is_none_or(|c| c.as_os_str() != "Annotations")
        && fs::canonicalize(root.join(file))
            .is_ok_and(|p| fs::canonicalize(root).is_ok_and(|r| p.starts_with(r)))
}
pub fn load(root: &Path) -> Result<Session> {
    let path = root.join("editor-state.json");
    if !path.exists() {
        return Ok(Session {
            version: 1,
            ..Session::default()
        });
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file() && fs::metadata(&path)?.len() < 1024 * 1024,
        "Invalid editor session file"
    );
    let bytes = fs::read(path)?;
    let mut state: Session = serde_json::from_slice(&bytes)?;
    state.fingerprint = Some(fingerprint(&bytes));
    ensure!(
        state.version == 1 && state.buffers.len() <= 100,
        "Unsupported editor session"
    );
    state
        .buffers
        .retain(|b| safe(root, &b.file) && root.join(&b.file).is_file());
    let mut seen = std::collections::HashSet::new();
    state.buffers.retain(|b| seen.insert(b.file.clone()));
    Ok(state)
}
pub fn save(root: &Path, buffers: &[Buffer], active: Option<PathBuf>) -> Result<()> {
    let current = load(root)?;
    save_checked(root, buffers, active, current.fingerprint.as_deref())?;
    Ok(())
}
fn fingerprint(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
pub fn save_checked(
    root: &Path,
    buffers: &[Buffer],
    active: Option<PathBuf>,
    expected: Option<&str>,
) -> Result<Option<String>> {
    if root.as_os_str().is_empty() {
        return Ok(None);
    }
    let _lock = crate::locking::Guard::acquire(&root.join(".f1-editor.lock"))?;
    let current = load(root)?;
    ensure!(
        current.fingerprint.as_deref() == expected,
        "Open-file state changed in another F1 process; reload the project before saving"
    );
    let path = root.join("editor-state.json");
    if let Ok(meta) = fs::symlink_metadata(&path) {
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Editor state must be a regular file"
        );
    }
    let state = Session {
        version: 1,
        buffers: buffers.to_vec(),
        active,
        fingerprint: None,
    };
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    let bytes = serde_json::to_vec_pretty(&state)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(Some(fingerprint(&bytes)))
}

#[derive(Default, Serialize, Deserialize)]
pub struct ProjectState {
    pub version: u32,
    pub package: String,
    pub page: usize,
    #[serde(default)]
    pub module_focus: std::collections::BTreeMap<String, usize>,
}
pub fn load_project(root: &Path) -> Result<ProjectState> {
    let path = root.join(".f1-editor.json");
    if !path.exists() {
        return Ok(ProjectState {
            version: 3,
            ..ProjectState::default()
        });
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file() && fs::metadata(&path)?.len() < 4096,
        "Invalid project editor state"
    );
    let mut state: ProjectState = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        matches!(state.version, 1..=3)
            && state.page
                < match state.version {
                    1 => 5,
                    2 => 6,
                    _ => 7,
                },
        "Unsupported project editor state"
    );
    if state.version == 1 {
        if state.page == 4 {
            state.page = 5;
        }
        state.version = 2;
    }
    if state.version == 2 {
        if state.page >= 5 {
            state.page += 1;
        }
        state.version = 3;
    }
    Ok(state)
}
pub fn save_project(root: &Path, state: &ProjectState) -> Result<()> {
    load_project(root)?;
    let path = root.join(".f1-editor.json");
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    temp.write_all(&serde_json::to_vec_pretty(state)?)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "tui")]
    use crate::{
        annotations::{Category, Position},
        app::{Action, App},
        store::{Apk, Store},
    };
    #[cfg(feature = "tui")]
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    #[cfg(feature = "tui")]
    fn press(app: &mut App, c: char) {
        app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    #[test]
    fn stale_session_writer_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let stale = load(root).unwrap();
        let fresh = save_checked(root, &[], None, None).unwrap();
        assert!(fresh.is_some());
        assert!(
            save_checked(root, &[], None, stale.fingerprint.as_deref())
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
    }
    #[test]
    #[cfg(feature = "tui")]
    fn preview_pin_restore_descriptions_and_global_annotation_aliases() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Workspace", &store.default_root, &[]).unwrap();
        for package in ["com.one", "com.two"] {
            let base = project.path.join("Android").join(package);
            fs::create_dir_all(base.join("Static")).unwrap();
            fs::create_dir_all(base.join("Decompiler/sources")).unwrap();
            let info = crate::analysis::AppInfo {
                package: package.into(),
                name: package.into(),
                ..Default::default()
            };
            fs::write(
                base.join("Static/app_info.json"),
                serde_json::to_vec(&info).unwrap(),
            )
            .unwrap();
            fs::write(
                base.join("Static/file_info.json"),
                serde_json::to_vec(&crate::analysis::FileInfo::default()).unwrap(),
            )
            .unwrap();
            for name in ["A.java", "B.java"] {
                fs::write(
                    base.join("Decompiler/sources").join(name),
                    "class A {\n String token;\n next();\n}\n",
                )
                .unwrap();
            }
            project.apks.push(Apk {
                name: "app.apk".into(),
                file: PathBuf::from("Android").join(package).join("file.apk"),
                size: 1,
                package: package.into(),
            });
        }
        fs::write(
            project.path.join("project.json"),
            serde_json::to_vec(&project).unwrap(),
        )
        .unwrap();
        let mut app = App::new(store.clone());
        app.act(Action::Page(1));
        let a = app.content.root.join("sources/A.java");
        let b = app.content.root.join("sources/B.java");
        app.content.rebuild();
        let i = app.content.nodes.iter().position(|(p, _)| *p == a).unwrap();
        app.act(Action::TreeRow(i));
        assert!(app.content.is_preview());
        assert!(app.content.buffers.is_empty());
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.content.buffers.len(), 1);
        app.content.set_cursor(Position { line: 1, column: 2 });
        let i = app.content.nodes.iter().position(|(p, _)| *p == b).unwrap();
        app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        press(&mut app, 'j');
        assert_eq!(app.content.selected, i);
        assert!(app.content.is_preview());
        assert_eq!(app.content.buffers.len(), 1);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.content.buffers.len(), 2);
        press(&mut app, '!');
        assert_eq!(app.content.opened.as_ref(), Some(&a));
        assert_eq!(app.content.cursor, Position { line: 1, column: 2 });
        press(&mut app, '@');
        assert_eq!(app.content.opened.as_ref(), Some(&b));
        press(&mut app, '!');
        assert_eq!(app.content.opened.as_ref(), Some(&a));
        press(&mut app, 'V');
        press(&mut app, 'a');
        press(&mut app, '4');
        assert!(app.content.annotations.items.is_empty());
        assert!(app.annotation_draft.is_some());
        app.paste("Explains token handling");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            app.content.annotations.items[0].description,
            "Explains token handling"
        );
        press(&mut app, 'A');
        press(&mut app, 'e');
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.paste("Updated explanation");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            app.content.annotations.items[0].description,
            "Updated explanation"
        );
        // Switching APKs retains each APK's buffers; project restoration returns to the last APK/page.
        app.content.app = 1;
        app.content.load(&project).unwrap();
        let second = app.content.root.join("sources/A.java");
        app.content.open(second.clone()).unwrap();
        app.content.focus = 1;
        app.content
            .annotations
            .apply_description(
                Category::Interesting,
                Position { line: 1, column: 1 },
                Position { line: 1, column: 7 },
                "Second application note".into(),
                &app.content.code,
            )
            .unwrap();
        app.save_editor().unwrap();
        let mut restored = App::new(store);
        assert_eq!(restored.page, 1);
        assert_eq!(restored.content.app, 1);
        assert_eq!(restored.content.opened.as_ref(), Some(&second));
        for query in ["-highlights", "-annotations"] {
            restored.content.focus = 0;
            press(&mut restored, '?');
            restored.paste(query);
            restored.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while restored.search.as_ref().unwrap().running && std::time::Instant::now() < deadline
            {
                restored.poll_job();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let hits = &restored.search.as_ref().unwrap().batch.hits;
            assert_eq!(hits.len(), 2);
            assert!(
                hits.iter()
                    .any(|h| h.annotation == Some(Category::Vulnerability)
                        && h.preview == "Updated explanation")
            );
            assert!(
                hits.iter()
                    .any(|h| h.annotation == Some(Category::Interesting))
            );
            restored.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        }
        restored.content.app = 0;
        restored.content.load(&project).unwrap();
        assert_eq!(restored.content.buffers.len(), 2);
        assert_eq!(restored.content.opened.as_ref(), Some(&a));
        fs::write(
            restored.content.root.join("editor-state.json"),
            "broken state",
        )
        .unwrap();
        restored.content.load(&project).unwrap();
        assert!(restored.content.session_error.is_some());
        restored.content.save_session().unwrap();
        assert_eq!(
            fs::read_to_string(restored.content.root.join("editor-state.json")).unwrap(),
            "broken state"
        );
    }
}

#[cfg(test)]
mod navigation_migration_tests {
    use super::*;
    #[test]
    fn old_poc_page_restores_as_poc_after_api_is_inserted() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join(".f1-editor.json"),
            br#"{"version":1,"package":"com.test","page":4}"#,
        )
        .unwrap();
        let state = load_project(temp.path()).unwrap();
        assert_eq!(state.version, 3);
        assert_eq!(state.page, 6);
        let api = ProjectState {
            version: 2,
            page: 4,
            package: "com.test".into(),
            module_focus: Default::default(),
        };
        save_project(temp.path(), &api).unwrap();
        assert_eq!(load_project(temp.path()).unwrap().page, 4);
    }
}
