use super::*;
impl Workspace {
    pub fn definition(
        &self,
        app: &Application,
        input: &crate::definitions::Request,
    ) -> Result<crate::definitions::Definition> {
        self.check_cancel()?;
        crate::definitions::resolve(&app.apk_path(), &app.decompiler(), input, &self.cancel)
    }
    pub fn class_graph(&self, app: &Application) -> Result<crate::renames::Graph> {
        self.check_cancel()?;
        crate::renames::graph(&app.apk_path(), &app.decompiler(), &self.cancel)
    }
    pub fn symbols(&self, app: &Application, file: &Path) -> Result<crate::renames::Symbols> {
        self.check_cancel()?;
        crate::renames::symbols(&app.apk_path(), &app.decompiler(), file, &self.cancel)
    }
    pub fn renames(&self, app: &Application) -> Result<Vec<serde_json::Value>> {
        self.check_cancel()?;
        crate::renames::list(&app.decompiler())
    }
    pub fn rename_symbol(
        &self,
        app: &Application,
        input: &crate::renames::RenameRequest,
    ) -> Result<crate::renames::Change> {
        self.check_cancel()?;
        crate::renames::rename(&app.apk_path(), &app.decompiler(), input, &self.cancel)
    }
}
