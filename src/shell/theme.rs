//! Shell presentation, independent of the full-screen TUI.
pub use crate::command::output::{ACCENT, paint};
pub const GREEN: &str = "32";
pub const PURPLE: &str = "35";
pub const RED: &str = "31";
pub const BLUE: &str = "34";
pub fn choice(enabled: bool) -> clap::ColorChoice {
    if enabled {
        clap::ColorChoice::Auto
    } else {
        clap::ColorChoice::Never
    }
}
pub fn styles() -> clap::builder::Styles {
    use clap::builder::styling::AnsiColor;
    clap::builder::Styles::styled()
        .header(AnsiColor::Cyan.on_default().bold())
        .usage(AnsiColor::Cyan.on_default().bold())
        .literal(AnsiColor::Cyan.on_default())
        .placeholder(AnsiColor::Blue.on_default())
        .error(AnsiColor::Red.on_default().bold())
}
