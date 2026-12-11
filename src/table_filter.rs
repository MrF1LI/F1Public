//! Exact metadata filters shared by table views and search.
use crate::manifest::{Component, Permission};
#[derive(Default)]
pub struct Filters {
    pub component_type: Option<String>,
    pub exported: Option<String>,
    pub permission_status: Option<String>,
}
impl Filters {
    pub fn component(&self, row: &Component) -> bool {
        self.component_type.as_ref().is_none_or(|v| v == &row.kind)
            && self.exported.as_ref().is_none_or(|v| v == &row.exported)
    }
    pub fn permission(&self, row: &Permission) -> bool {
        self.permission_status
            .as_ref()
            .is_none_or(|v| v == &row.status)
    }
}
