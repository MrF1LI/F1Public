//! Stable presentation ordering without modifying persisted manifest metadata.
use std::{cmp::Reverse, collections::HashMap};
#[derive(Default)]
pub struct TableOrder {
    original: Vec<String>,
    pub choice: usize,
}
impl TableOrder {
    pub fn headers(&self, columns: &[&str]) -> Vec<String> {
        columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if self.choice > 0 && (self.choice - 1) / 2 == i {
                    format!(
                        "{c} {}",
                        if self.choice.is_multiple_of(2) {
                            "↓"
                        } else {
                            "↑"
                        }
                    )
                } else {
                    (*c).to_owned()
                }
            })
            .collect()
    }
    /// Choice zero restores input order; pairs select each column ascending/descending.
    pub fn apply<T>(
        &mut self,
        rows: &mut [T],
        choice: usize,
        selected: usize,
        key_column: usize,
        field: impl for<'a> Fn(&'a T, usize) -> &'a str,
    ) -> usize {
        if self.original.is_empty() {
            self.original = rows
                .iter()
                .map(|r| field(r, key_column).to_owned())
                .collect();
        }
        let key = rows.get(selected).map(|r| field(r, key_column).to_owned());
        if choice == 0 {
            let positions: HashMap<_, _> = self
                .original
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str(), i))
                .collect();
            rows.sort_by_cached_key(|r| {
                positions
                    .get(field(r, key_column))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        } else {
            let column = (choice - 1) / 2;
            if choice.is_multiple_of(2) {
                rows.sort_by_cached_key(|r| Reverse(field(r, column).to_lowercase()));
            } else {
                rows.sort_by_cached_key(|r| field(r, column).to_lowercase());
            }
        }
        self.choice = choice;
        key.and_then(|k| rows.iter().position(|r| field(r, key_column) == k))
            .unwrap_or(0)
    }
}
