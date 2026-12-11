//! Notebook API: all frontends use the same transactions, snapshots and runners.
use super::*;
use crate::poc::{self, CellInput, Edit, Kind, Prepared, Snapshot};
impl Workspace {
    fn poc_package(&self, project: &Project, package: Option<&str>) -> Result<()> {
        if let Some(package) = package {
            ensure!(
                project.apks.iter().any(|apk| apk.package == package),
                "PoC package is not in this project"
            );
        }
        Ok(())
    }
    pub fn pocs(&self, project: &Project) -> Result<poc::Catalog> {
        self.check_cancel()?;
        poc::catalog(&project.path)
    }
    pub fn poc(&self, project: &Project, id: u64) -> Result<Snapshot> {
        self.check_cancel()?;
        poc::read(&project.path, id)
    }
    pub fn create_poc(
        &self,
        project: &Project,
        name: &str,
        package: Option<String>,
    ) -> Result<Snapshot> {
        self.check_cancel()?;
        self.poc_package(project, package.as_deref())?;
        poc::create(&project.path, name, package)
    }
    pub fn edit_poc(
        &self,
        project: &Project,
        id: u64,
        revision: &str,
        edit: Edit,
    ) -> Result<Snapshot> {
        self.check_cancel()?;
        if let Edit::SetPackage { package } = &edit {
            self.poc_package(project, package.as_deref())?;
        }
        poc::edit(&project.path, id, revision, edit)
    }
    pub fn select_poc(&self, project: &Project, id: u64) -> Result<()> {
        self.check_cancel()?;
        poc::select(&project.path, id)
    }
    pub fn remove_poc(&self, project: &Project, id: u64, revision: &str) -> Result<()> {
        self.check_cancel()?;
        poc::remove(&project.path, id, revision)
    }
    pub fn poc_runs(&self, project: &Project, id: u64) -> Result<Vec<poc::RunRecord>> {
        self.check_cancel()?;
        poc::runs(&project.path, id)
    }
    pub fn poc_output(
        &self,
        project: &Project,
        notebook: u64,
        run_id: &str,
        offset: usize,
        limit: usize,
    ) -> Result<poc::OutputPage> {
        ensure!(
            (1..=10).contains(&limit),
            "Read 1–10 output chunks per page"
        );
        let runs = self.poc_runs(project, notebook)?;
        let run = runs
            .iter()
            .find(|r| r.id == run_id)
            .context("Saved PoC run not found")?;
        Ok(poc::OutputPage::from_run(run, offset, limit))
    }
    pub fn export_poc(&self, project: &Project, id: u64) -> Result<PathBuf> {
        self.check_cancel()?;
        let book = self.poc(project, id)?;
        let text = poc::markdown(&project.path, id)?;
        let folder = poc::directory(&project.path, Path::new("Exports"))?;
        let path = folder.join(format!("poc-{}.md", book.notebook.id));
        if let Ok(meta) = fs::symlink_metadata(&path) {
            ensure!(
                meta.is_file() && !meta.is_symlink(),
                "Invalid PoC export destination"
            );
        }
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(&path).map_err(|e| e.error)?;
        Ok(path)
    }
    /// Prepare an immutable execution snapshot before any AI approval interaction.
    pub fn prepare_poc_run(
        &self,
        project: &Project,
        notebook: u64,
        cell: u64,
        expected_hash: &str,
        serial: Option<&str>,
    ) -> Result<Prepared> {
        self.check_cancel()?;
        let book = self.poc(project, notebook)?.notebook;
        let cell = book
            .cells
            .into_iter()
            .find(|c| c.id == cell)
            .context("PoC cell not found")?;
        ensure!(
            poc::cell_hash(&cell) == expected_hash,
            "PoC cell changed; reload it before running"
        );
        cell.input.validate()?;
        if cell.input.kind == Kind::Http {
            crate::endpoints::http::Request::from_document(&cell.input.source)?;
        }
        if cell.input.kind.executable() {
            ensure!(
                !cell.input.source.trim().is_empty(),
                "Executable cell is empty"
            );
        }
        self.poc_package(project, book.package.as_deref())?;
        let selection = self.device_selection(serial)?;
        let serial = selection.as_deref();
        let device = if matches!(cell.input.kind, Kind::Adb | Kind::Frida) {
            Some(device::connected_serial_for(serial, &self.cancel)?)
        } else {
            serial.map(str::to_owned)
        };
        if cell.input.kind == Kind::Frida {
            ensure!(
                book.package.is_some(),
                "Select an APK package for Frida cells"
            );
            if let Ok(selected) = std::env::var("F1_FRIDA_DEVICE") {
                ensure!(
                    Some(selected.as_str()) == device.as_deref(),
                    "F1_FRIDA_DEVICE differs from the selected ADB device"
                );
            }
        }
        let app = book
            .package
            .as_ref()
            .map(|package| self.application(project, Some(package)))
            .transpose()?;
        let cwd = poc::directory(&project.path, &Path::new("work").join(notebook.to_string()))?;
        Ok(Prepared {
            project: fs::canonicalize(&project.path)?,
            notebook_id: notebook,
            notebook_name: book.name,
            cell_hash: poc::cell_hash(&cell),
            cell,
            package: book.package,
            serial: device,
            cwd,
            apk: app.as_ref().map(|a| a.apk_path()),
            decompiler: app.map(|a| a.decompiler()),
        })
    }
    /// Execute only this snapshot. AI callers must obtain explicit execution approval first.
    pub fn execute_poc(
        &self,
        plan: Prepared,
        output: impl FnMut(poc::Event),
    ) -> Result<poc::RunRecord> {
        self.check_cancel()?;
        poc::run(self, plan, output)
    }
    pub fn append_poc_cell(
        &self,
        project: &Project,
        notebook: u64,
        revision: &str,
        cell: CellInput,
    ) -> Result<Snapshot> {
        self.edit_poc(
            project,
            notebook,
            revision,
            Edit::PutCell {
                id: None,
                cell,
                after: None,
            },
        )
    }
    pub fn poc_source(
        &self,
        app: &Application,
        file: &Path,
        start: usize,
        end: Option<usize>,
    ) -> Result<CellInput> {
        let source = self.source(app, file)?;
        let code = super::actions::line_range(&source.code, start, end)?;
        let language = file.extension().and_then(|s| s.to_str()).unwrap_or("text");
        Ok(CellInput {
            language: language.into(),
            ..CellInput::new(
                format!(
                    "{} · L{start}",
                    file.file_name().unwrap_or_default().to_string_lossy()
                ),
                Kind::Snippet,
                code,
            )
        })
    }
    pub fn poc_manifest(
        &self,
        app: &Application,
        name: &str,
        permission: bool,
    ) -> Result<CellInput> {
        let name = if permission {
            name.to_owned()
        } else {
            crate::manifest::full_name(&app.apk.package, name)
        };
        let code = crate::report::manifest_snippet(&app.base, &app.apk.package, &name, permission)?;
        Ok(CellInput {
            language: "xml".into(),
            ..CellInput::new(
                name.rsplit('.').next().unwrap_or(&name),
                Kind::Snippet,
                code,
            )
        })
    }
    pub fn poc_dynamic_script(
        &self,
        app: &Application,
        tab_id: u64,
        name: &str,
    ) -> Result<CellInput> {
        let (config, _) = self.dynamic(app)?;
        let tab = config
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .context("Dynamic tab not found")?;
        let script = tab
            .scripts
            .iter()
            .find(|s| s.name == name)
            .context("Dynamic script not found")?;
        Ok(CellInput {
            spawn: tab.spawn,
            ..CellInput::new(&script.name, Kind::Frida, &script.source)
        })
    }
}

impl Workspace {
    /// Prepare a portable HTTP cell without making a request or modifying a notebook.
    pub fn http_poc_cell(
        &self,
        title: &str,
        request: &crate::endpoints::http::Request,
    ) -> Result<CellInput> {
        self.check_cancel()?;
        let cell = CellInput::new(title, Kind::Http, request.document()?);
        cell.validate()?;
        Ok(cell)
    }
    pub fn api_endpoint_http_cell(&self, app: &Application, id: &str) -> Result<CellInput> {
        let endpoint = self.api_endpoint(app, id)?;
        let capture = self.captured_api_request(app, id)?;
        let target = capture
            .as_ref()
            .map(|r| r.url.clone())
            .or_else(|| endpoint.urls.first().cloned())
            .context(
                "Endpoint has no confirmed URL; configure its target before adding an HTTP cell",
            )?;
        let request = crate::endpoints::http::Request {
            target,
            raw: self.api_endpoint_request(app, id, crate::endpoints::RequestFormat::Burp)?,
        };
        self.http_poc_cell(&format!("{} {}", endpoint.method, endpoint.path), &request)
    }
}
