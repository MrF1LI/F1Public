use super::{ACCENT, clean, paint, style};
use serde_json::Value;
fn cell(v: &Value) -> String {
    match v {
        Value::String(s) => clean(s),
        Value::Null => "—".into(),
        Value::Array(items) if items.len() > 3 => format!("{} items", items.len()),
        _ => clean(&v.to_string()),
    }
}
/// Color a pretty JSON-shaped nested value, keeping indentation/escaping intact.
fn nested(
    v: &Value,
    key: Option<&str>,
    row: Option<&Value>,
    depth: usize,
    colored: bool,
) -> String {
    if !colored {
        return serde_json::to_string_pretty(v).unwrap_or_default();
    }
    let indent = "  ".repeat(depth);
    let child = "  ".repeat(depth + 1);
    match v {
        Value::Object(map) if !map.is_empty() => {
            let lines = map
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{child}{}: {}",
                        paint(
                            true,
                            ACCENT,
                            &serde_json::to_string(key).unwrap_or_default()
                        ),
                        nested(value, Some(key), Some(v), depth + 1, true)
                    )
                })
                .collect::<Vec<_>>();
            format!("{{\n{}\n{indent}}}", lines.join(",\n"))
        }
        Value::Array(values) if !values.is_empty() => {
            let lines = values
                .iter()
                .map(|value| {
                    format!(
                        "{child}{}",
                        nested(
                            value,
                            key,
                            if value.is_object() { Some(value) } else { row },
                            depth + 1,
                            true
                        )
                    )
                })
                .collect::<Vec<_>>();
            format!("[\n{}\n{indent}]", lines.join(",\n"))
        }
        _ => style::field(
            true,
            key,
            v,
            row,
            &serde_json::to_string(v).unwrap_or_default(),
        ),
    }
}
pub fn human(v: &Value, colored: bool, hint: Option<&str>) -> String {
    match v {
        Value::String(s) => style::field(colored, hint, v, None, s),
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let text = if value.is_array() || value.is_object() {
                    nested(value, Some(key), Some(v), 0, colored)
                } else {
                    style::field(colored, Some(key), value, Some(v), &cell(value))
                };
                format!("{} {}", paint(colored, ACCENT, &format!("{key:<18}")), text)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Array(values) => {
            if values.is_empty() {
                return paint(colored, style::MUTED, "No results");
            }
            if values.iter().all(Value::is_object) {
                table(values, colored)
            } else {
                values
                    .iter()
                    .map(|v| human(v, colored, hint))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        _ => style::field(colored, hint, v, None, &v.to_string()),
    }
}
fn table(values: &[Value], colored: bool) -> String {
    let preference = [
        "id",
        "name",
        "package",
        "serial",
        "state",
        "file",
        "path",
        "modified_at",
        "type",
        "isExported",
        "permission",
        "status",
        "available",
        "completed",
        "info",
        "category",
        "description",
        "line",
        "text",
        "address",
        "encoding",
        "context",
    ];
    let columns: Vec<_> = preference
        .into_iter()
        .filter(|key| values.iter().any(|v| v.get(key).is_some()))
        .take(6)
        .collect();
    if columns.is_empty() {
        return nested(&Value::Array(values.to_vec()), None, None, 0, colored);
    }
    let mut rows = vec![columns.iter().map(|s| s.to_uppercase()).collect::<Vec<_>>()];
    rows.extend(values.iter().map(|value| {
        columns
            .iter()
            .map(|key| {
                let text = cell(value.get(key).unwrap_or(&Value::Null));
                if text.chars().count() > 76 {
                    format!("{}…", text.chars().take(75).collect::<String>())
                } else {
                    text
                }
            })
            .collect()
    }));
    let widths: Vec<_> = (0..columns.len())
        .map(|i| {
            rows.iter()
                .map(|r| unicode_width::UnicodeWidthStr::width(r[i].as_str()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            row.iter()
                .enumerate()
                .map(|(i, cell)| {
                    let text = if index == 0 {
                        paint(colored, ACCENT, cell)
                    } else {
                        let value = &values[index - 1];
                        style::field(
                            colored,
                            Some(columns[i]),
                            value.get(columns[i]).unwrap_or(&Value::Null),
                            Some(value),
                            cell,
                        )
                    };
                    let padding = if i + 1 == columns.len() {
                        0
                    } else {
                        widths[i]
                            .saturating_sub(unicode_width::UnicodeWidthStr::width(cell.as_str()))
                            + 2
                    };
                    format!("{text}{}", " ".repeat(padding))
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors_preserve_nested_data_and_unicode_table_alignment() {
        let ansi = regex::Regex::new(r"\x1b\[[0-9;]*m").unwrap();
        for value in [
            serde_json::json!([{"name":"分析","package":"com.example","status":"dangerous"},{"name":"App","package":"com.other","status":"normal"}]),
            serde_json::json!({"results":[{"category":"vulnerability","description":"Unicode α and \"quoted\" text","file":"sources/文件.java","line":2}],"limited":false,"skipped":0}),
        ] {
            let colored = human(&value, true, None);
            assert!(ansi.is_match(&colored));
            assert_eq!(ansi.replace_all(&colored, ""), human(&value, false, None));
        }
    }
}
