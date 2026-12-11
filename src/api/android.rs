//! Shared device settings/services used by all presentation layers.
use super::*;
use crate::android::{self, Observer, Target, certificates, frida, preferences};
impl Workspace {
    pub fn android_preferences(&self) -> preferences::Store {
        preferences::Store::new(&self.store.index)
    }
    pub fn device_selection(&self, requested: Option<&str>) -> Result<Option<String>> {
        self.android_preferences().resolve(requested)
    }
    pub fn android_devices(&self) -> Result<Vec<android::Device>> {
        android::list(&self.cancel)
    }
    pub fn select_android_device(&self, serial: Option<&str>) -> Result<()> {
        if let Some(serial) = serial {
            Target::connect(Some(serial), &self.cancel)?;
        }
        self.android_preferences().select(serial)
    }
    pub fn android_target(&self, serial: Option<&str>) -> Result<Target> {
        Target::connect(self.device_selection(serial)?.as_deref(), &self.cancel)
    }
    pub fn android_info(&self, serial: Option<&str>) -> Result<android::Info> {
        self.android_target(serial)?.info(&self.cancel)
    }
    pub fn android_frida_status(&self, serial: Option<&str>) -> Result<frida::Status> {
        frida::status(&self.android_target(serial)?, &self.cancel)
    }
    pub fn install_frida_server(
        &self,
        serial: Option<&str>,
        server: Option<&Path>,
        notify: Observer<'_>,
    ) -> Result<String> {
        frida::install(&self.android_target(serial)?, server, &self.cancel, notify)
    }
    pub fn start_frida_server(&self, serial: Option<&str>) -> Result<String> {
        frida::start(&self.android_target(serial)?, &self.cancel)
    }
    pub fn stop_frida_server(&self, serial: Option<&str>) -> Result<String> {
        frida::stop(&self.android_target(serial)?, &self.cancel)
    }
    pub fn inspect_certificate(&self, path: &Path) -> Result<certificates::Certificate> {
        Ok(certificates::prepare(path, &self.cancel)?.info)
    }
    pub fn install_android_certificate(
        &self,
        serial: Option<&str>,
        path: &Path,
        store: certificates::Store,
        notify: Observer<'_>,
    ) -> Result<certificates::Installation> {
        certificates::install(
            &self.android_target(serial)?,
            path,
            store,
            &self.cancel,
            notify,
        )
    }
}
