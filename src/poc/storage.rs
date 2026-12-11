use super::*;
use anyhow::Context;
use std::{
    fs,
    io::Write,
    path::{Component, PathBuf},
};
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    next_id: u64,
    active: Option<u64>,
    notebooks: Vec<Notebook>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    pub id: u64,
    pub name: String,
    pub package: Option<String>,
    pub cells: usize,
    pub revision: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub active: Option<u64>,
    pub notebooks: Vec<Summary>,
}
pub(crate) fn directory(project: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "Invalid PoC storage path"
    );
    let mut p = fs::canonicalize(project)?;
    ensure!(p.is_dir(), "Project directory is unavailable");
    for part in Path::new("PoC").join(relative).components() {
        p.push(part);
        match fs::symlink_metadata(&p) {
            Ok(m) => ensure!(
                m.is_dir() && !m.is_symlink(),
                "PoC storage must use real directories: {}",
                p.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&p)?,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(p)
}
fn base(project: &Path) -> Result<PathBuf> {
    directory(project, Path::new(""))
}
fn load(project: &Path) -> Result<State> {
    // Read-only listing does not create a PoC workspace.
    let root = fs::canonicalize(project)?;
    let folder = root.join("PoC");
    if fs::symlink_metadata(&folder).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(State {
            version: 1,
            next_id: 1,
            ..Default::default()
        });
    }
    ensure!(
        fs::symlink_metadata(&folder)?.is_dir(),
        "PoC must be a real directory"
    );
    let path = folder.join("notebooks.json");
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(State {
            version: 1,
            next_id: 1,
            ..Default::default()
        });
    }
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && !meta.is_symlink() && meta.len() <= 16 * 1024 * 1024,
        "Invalid PoC notebook store"
    );
    let state: State = serde_json::from_slice(&fs::read(path)?)?;
    validate(&state)?;
    Ok(state)
}
fn validate(state: &State) -> Result<()> {
    ensure!(
        state.version == 1 && state.notebooks.len() <= 100,
        "Unsupported PoC notebook store"
    );
    let mut ids = std::collections::HashSet::new();
    for b in &state.notebooks {
        title(&b.name)?;
        if let Some(package) = &b.package {
            ensure!(
                !package.is_empty()
                    && package
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._$".contains(&c)),
                "Invalid PoC APK package"
            );
        }
        ensure!(
            b.id > 0 && b.id < state.next_id && ids.insert(b.id) && b.cells.len() <= 200,
            "Invalid notebook IDs or too many cells"
        );
        let mut cells = std::collections::HashSet::new();
        for c in &b.cells {
            ensure!(
                c.id > 0 && c.id < b.next_cell_id && cells.insert(c.id),
                "Invalid cell IDs"
            );
            c.input.validate()?;
        }
    }
    ensure!(
        state.active.is_none_or(|a| ids.contains(&a)),
        "Invalid active PoC"
    );
    Ok(())
}
fn snapshot(book: &Notebook) -> Snapshot {
    Snapshot {
        notebook: book.clone(),
        revision: crate::dynamic::script_hash(&serde_json::to_string(book).unwrap()),
    }
}
fn transaction<T>(project: &Path, change: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
    let folder = base(project)?;
    let lock = folder.join("transaction.lock");
    if let Ok(meta) = fs::symlink_metadata(&lock) {
        ensure!(meta.is_file() && !meta.is_symlink(), "Invalid PoC lock");
    }
    let _guard = crate::locking::Guard::try_acquire(&lock)?;
    let mut state = load(project)?;
    let result = change(&mut state)?;
    validate(&state)?;
    let bytes = serde_json::to_vec_pretty(&state)?;
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "PoC notebooks exceed 16 MiB"
    );
    let mut file = tempfile::NamedTempFile::new_in(&folder)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(folder.join("notebooks.json"))
        .map_err(|e| e.error)?;
    Ok(result)
}
pub(super) fn catalog(project: &Path) -> Result<Catalog> {
    let state = load(project)?;
    Ok(Catalog {
        active: state.active,
        notebooks: state
            .notebooks
            .iter()
            .map(|b| Summary {
                id: b.id,
                name: b.name.clone(),
                package: b.package.clone(),
                cells: b.cells.len(),
                revision: snapshot(b).revision,
            })
            .collect(),
    })
}
pub(super) fn read(project: &Path, id: u64) -> Result<Snapshot> {
    let state = load(project)?;
    Ok(snapshot(
        state
            .notebooks
            .iter()
            .find(|b| b.id == id)
            .context("PoC notebook not found")?,
    ))
}
pub(super) fn create(project: &Path, name: &str, package: Option<String>) -> Result<Snapshot> {
    title(name)?;
    transaction(project, |s| {
        ensure!(s.notebooks.len() < 100, "Maximum 100 PoC notebooks");
        ensure!(
            !s.notebooks.iter().any(|b| b.name == name.trim()),
            "A PoC already has that name"
        );
        let now = chrono::Utc::now().to_rfc3339();
        let book = Notebook {
            id: s.next_id,
            name: name.trim().into(),
            package,
            cells: vec![],
            next_cell_id: 1,
            created_at: now.clone(),
            updated_at: now,
        };
        s.next_id = s.next_id.checked_add(1).context("PoC IDs exhausted")?;
        s.active = Some(book.id);
        let result = snapshot(&book);
        s.notebooks.push(book);
        Ok(result)
    })
}
pub(super) fn edit(project: &Path, id: u64, revision: &str, change: Edit) -> Result<Snapshot> {
    transaction(project, |s| {
        if let Edit::Rename { name } = &change {
            title(name)?;
            ensure!(
                !s.notebooks
                    .iter()
                    .any(|b| b.id != id && b.name == name.trim()),
                "A PoC already has that name"
            );
        }
        let b = s
            .notebooks
            .iter_mut()
            .find(|b| b.id == id)
            .context("PoC notebook not found")?;
        ensure!(
            snapshot(b).revision == revision,
            "PoC changed in another session; reload before saving"
        );
        match change {
            Edit::Rename { name } => b.name = name.trim().into(),
            Edit::SetPackage { package } => b.package = package,
            Edit::PutCell { id, cell, after } => {
                cell.validate()?;
                if let Some(id) = id {
                    ensure!(after.is_none(), "Use MoveCell to reorder existing cells");
                    b.cells
                        .iter_mut()
                        .find(|c| c.id == id)
                        .context("Cell not found")?
                        .input = cell;
                } else {
                    ensure!(b.cells.len() < 200, "Maximum 200 cells per PoC");
                    let index = if let Some(after) = after {
                        b.cells
                            .iter()
                            .position(|c| c.id == after)
                            .context("Previous cell not found")?
                            + 1
                    } else {
                        b.cells.len()
                    };
                    let id = b.next_cell_id;
                    b.next_cell_id = b
                        .next_cell_id
                        .checked_add(1)
                        .context("Cell IDs exhausted")?;
                    b.cells.insert(index, Cell { id, input: cell });
                }
            }
            Edit::RemoveCell { id } => {
                let index = b
                    .cells
                    .iter()
                    .position(|c| c.id == id)
                    .context("Cell not found")?;
                b.cells.remove(index);
            }
            Edit::MoveCell { id, index } => {
                ensure!(
                    index < b.cells.len(),
                    "Cell position is outside this notebook"
                );
                let from = b
                    .cells
                    .iter()
                    .position(|c| c.id == id)
                    .context("Cell not found")?;
                let cell = b.cells.remove(from);
                b.cells.insert(index, cell);
            }
        }
        b.updated_at = chrono::Utc::now().to_rfc3339();
        Ok(snapshot(b))
    })
}
pub(super) fn select(project: &Path, id: u64) -> Result<()> {
    transaction(project, |s| {
        ensure!(
            s.notebooks.iter().any(|b| b.id == id),
            "PoC notebook not found"
        );
        s.active = Some(id);
        Ok(())
    })
}
pub(super) fn remove(project: &Path, id: u64, revision: &str) -> Result<()> {
    transaction(project, |s| {
        let at = s
            .notebooks
            .iter()
            .position(|b| b.id == id)
            .context("PoC notebook not found")?;
        ensure!(
            snapshot(&s.notebooks[at]).revision == revision,
            "PoC changed; reload before removing it"
        );
        s.notebooks.remove(at);
        if s.active == Some(id) {
            s.active = s
                .notebooks
                .get(at.min(s.notebooks.len().saturating_sub(1)))
                .map(|b| b.id);
        }
        Ok(())
    })
}
