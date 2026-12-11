//! Non-destructive table projection shared by endpoint inventory clients.
use super::Endpoint;

pub const COLUMNS: [&str; 3] = ["Method", "Path / URL", "Confirmed base URL"];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterField {
    Method,
    Origin,
    Resolution,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::{Input, Origin, endpoint};
    fn row(method: &str, path: &str, base: Option<&str>, origin: Origin) -> Endpoint {
        endpoint(
            Input {
                method: method.into(),
                path: path.into(),
                base_url: base.map(str::to_owned),
                notes: String::new(),
            },
            origin,
            None,
        )
        .unwrap()
    }
    #[test]
    fn query_and_metadata_filters_combine_without_reordering_inventory() {
        let rows = vec![
            row("GET", "/Users", Some("https://api.test/"), Origin::Code),
            row("POST", "/users", None, Origin::Manual),
            row("GET", "/status", None, Origin::Ai),
        ];
        let ids = rows.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let mut view = TableView::default();
        assert_eq!(view.indices(&rows, "UsErS"), [0, 1]);
        view.set_filter(FilterField::Method, Some("GET".into()));
        assert_eq!(view.indices(&rows, "users"), [0]);
        view.set_filter(FilterField::Resolution, Some("Unresolved".into()));
        assert_eq!(view.indices(&rows, ""), [2]);
        view.set_filter(FilterField::Origin, Some("Manual".into()));
        assert!(view.indices(&rows, "").is_empty());
        view.clear_filters();
        assert_eq!(view.indices(&rows, "api.test"), [0]);
        assert_eq!(rows.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), ids);
    }
    #[test]
    fn sorting_is_case_insensitive_stable_and_can_restore_inventory_order() {
        let rows = vec![
            row("POST", "/Z", None, Origin::Code),
            row("GET", "/a", None, Origin::Manual),
            row("GET", "/A", None, Origin::Ai),
        ];
        let mut view = TableView {
            sort: 3,
            ..Default::default()
        };
        assert_eq!(view.indices(&rows, ""), [1, 2, 0]);
        view.sort = 4;
        assert_eq!(view.indices(&rows, ""), [0, 1, 2]);
        assert_eq!(view.headers()[1], "Path / URL ↓");
        view.sort = 0;
        assert_eq!(view.indices(&rows, ""), [0, 1, 2]);
    }
}
impl FilterField {
    pub const ALL: [Self; 3] = [Self::Method, Self::Origin, Self::Resolution];
    pub fn label(self) -> &'static str {
        match self {
            Self::Method => "Method",
            Self::Origin => "Origin",
            Self::Resolution => "URL status",
        }
    }
    pub fn value(self, row: &Endpoint) -> &str {
        match self {
            Self::Method => &row.method,
            Self::Origin => row.origin.label(),
            Self::Resolution => {
                if row.urls.is_empty() {
                    "Unresolved"
                } else {
                    "Resolved"
                }
            }
        }
    }
}
#[derive(Default)]
pub struct TableView {
    /// Zero keeps inventory order; ascending/descending pairs follow COLUMNS.
    pub sort: usize,
    filters: [Option<String>; 3],
}
impl TableView {
    pub fn filter(&self, field: FilterField) -> Option<&str> {
        self.filters[field as usize].as_deref()
    }
    pub fn set_filter(&mut self, field: FilterField, value: Option<String>) {
        self.filters[field as usize] = value;
    }
    pub fn clear_filters(&mut self) {
        self.filters = Default::default();
    }
    pub fn filtered(&self) -> bool {
        self.filters.iter().any(Option::is_some)
    }
    pub fn indices(&self, entries: &[Endpoint], query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let mut indices: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                FilterField::ALL
                    .into_iter()
                    .all(|field| self.filter(field).is_none_or(|v| v == field.value(e)))
                    && (query.is_empty()
                        || format!(
                            "{} {} {} {} {} {} {}",
                            e.method,
                            e.path,
                            e.base_urls.join(" "),
                            e.urls.join(" "),
                            e.origin.label(),
                            e.notes,
                            e.evidence
                                .as_ref()
                                .map(|s| s.file.display().to_string())
                                .unwrap_or_default()
                        )
                        .to_lowercase()
                        .contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        if self.sort > 0 && self.sort <= COLUMNS.len() * 2 {
            let column = (self.sort - 1) / 2;
            let key = |i: usize| {
                let e = &entries[i];
                match column {
                    0 => e.method.to_lowercase(),
                    1 => e.path.to_lowercase(),
                    _ => e.base_urls.join(", ").to_lowercase(),
                }
            };
            if self.sort.is_multiple_of(2) {
                indices.sort_by_cached_key(|i| std::cmp::Reverse(key(*i)));
            } else {
                indices.sort_by_cached_key(|i| key(*i));
            }
        }
        indices
    }
    pub fn headers(&self) -> Vec<String> {
        COLUMNS
            .iter()
            .enumerate()
            .map(|(i, name)| {
                if self.sort > 0 && (self.sort - 1) / 2 == i {
                    format!(
                        "{name} {}",
                        if self.sort.is_multiple_of(2) {
                            "↓"
                        } else {
                            "↑"
                        }
                    )
                } else {
                    (*name).into()
                }
            })
            .collect()
    }
}
