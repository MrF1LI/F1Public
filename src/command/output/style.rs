//! Semantic styles for human-readable output. API/JSON values are never modified.
use super::{ACCENT, paint};
use serde_json::Value;
pub const MUTED: &str = "90";
pub const BLUE: &str = "38;2;110;184;255";
pub const PURPLE: &str = "38;2;191;148;255";
pub const GREEN: &str = "38;2;112;224;157";
pub const AMBER: &str = "38;2;255;197;110";
pub const RED: &str = "38;2;255;112;112";

fn category(value: &Value) -> Option<String> {
    let category: f1tool::annotations::Category = serde_json::from_value(value.clone()).ok()?;
    let ratatui::style::Color::Rgb(r, g, b) = category.color() else {
        return None;
    };
    Some(format!("38;2;{r};{g};{b}"))
}
fn code(key: Option<&str>, value: &Value, row: Option<&Value>) -> Option<String> {
    let key: String = key
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if key == "category" {
        return category(value);
    }
    if matches!(key.as_str(), "text" | "description" | "quote")
        && let Some(color) = row.and_then(|r| r.get("category")).and_then(category)
    {
        return Some(color);
    }
    let text = value.as_str().unwrap_or("");
    let lower = text.to_ascii_lowercase();
    let color = if value.is_null() {
        MUTED
    } else if key == "severity" {
        match lower.as_str() {
            "critical" | "high" => RED,
            "medium" => AMBER,
            "low" => BLUE,
            _ => MUTED,
        }
    } else if key == "isexported" {
        if lower == "yes" {
            "38;2;255;164;120"
        } else {
            ACCENT
        }
    } else if key == "type" || key == "kind" {
        match lower.as_str() {
            "activity" | "activity-alias" => BLUE,
            "service" => PURPLE,
            "receiver" => AMBER,
            "provider" => GREEN,
            "directory" => ACCENT,
            "link" | "symlink" => PURPLE,
            _ => MUTED,
        }
    } else if key == "status" || key == "state" {
        match lower.as_str() {
            "normal" => ACCENT,
            "dangerous" | "error" | "failed" | "offline" | "unauthorized" => RED,
            "unknown" => MUTED,
            "device" | "complete" | "completed" | "success" | "ready" => GREEN,
            "partial" | "cancelled" | "canceled" | "pending" => AMBER,
            s if s.contains("signature") => PURPLE,
            s if s.starts_with("static metadata refreshed") => GREEN,
            _ => return None,
        }
    } else if value.is_boolean() {
        match key.as_str() {
            "available" => {
                if value == true {
                    GREEN
                } else {
                    RED
                }
            }
            "completed" | "active" => {
                if value == true {
                    GREEN
                } else {
                    AMBER
                }
            }
            "limited" | "truncated" | "cancelled" => {
                if value == true {
                    AMBER
                } else {
                    MUTED
                }
            }
            _ => {
                if value == true {
                    GREEN
                } else {
                    MUTED
                }
            }
        }
    } else if value.is_number() {
        BLUE
    } else if matches!(key.as_str(), "md5" | "sha1" | "sha256" | "sourcehash") {
        PURPLE
    } else if matches!(
        key.as_str(),
        "path" | "file" | "root" | "cwd" | "appicon" | "url" | "launcher" | "address"
    ) {
        ACCENT
    } else if matches!(
        key.as_str(),
        "package" | "permission" | "serial" | "version" | "minsdk" | "targetsdk" | "encoding"
    ) {
        BLUE
    } else if matches!(
        key.as_str(),
        "modifiedat" | "createdat" | "modified" | "timestamp"
    ) {
        MUTED
    } else if key == "name" {
        "1"
    } else if text.starts_with("https://") || text.starts_with("http://") {
        ACCENT
    } else {
        return None;
    };
    Some(color.into())
}
pub fn field(
    colored: bool,
    key: Option<&str>,
    value: &Value,
    row: Option<&Value>,
    text: &str,
) -> String {
    if !colored {
        return text.into();
    }
    code(key, value, row)
        .map(|color| paint(true, &color, text))
        .unwrap_or_else(|| text.into())
}
