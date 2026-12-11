//! Balanced keyboard protocol setup across the TUI, Vim, and panic restoration.
use crossterm::{
    event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
    execute,
};
use std::{
    io::{self, Write},
    sync::atomic::{AtomicU8, Ordering},
};
// Zero means F1 has not pushed a keyboard mode. Nonzero values are the current flags.
static ACTIVE: AtomicU8 = AtomicU8::new(0);
fn flags(navigation: bool) -> KeyboardEnhancementFlags {
    let text = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES;
    if navigation {
        text | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
            | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
    } else {
        text
    }
}
pub fn enable() -> io::Result<()> {
    let mode = flags(false);
    if ACTIVE
        .compare_exchange(0, mode.bits(), Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
        && let Err(error) = execute!(io::stdout(), PushKeyboardEnhancementFlags(mode))
    {
        ACTIVE.store(0, Ordering::SeqCst);
        return Err(error);
    }
    Ok(())
}
/// Only Java symbol navigation needs standalone Ctrl press/release events. Elsewhere,
/// preserve the terminal's native text (keyboard layout, Shift, Caps Lock and composed text).
/// Crossterm does not expose Kitty's associated text, so all-key reporting must not
/// remain enabled in editors, fields, dialogs or search inputs.
pub fn navigation(enabled: bool) -> io::Result<()> {
    let active = ACTIVE.load(Ordering::SeqCst);
    let mode = flags(enabled).bits();
    if active != 0 && active != mode {
        // Set the current stack entry, preserving the single balanced push/pop pair.
        let mut output = io::stdout().lock();
        write!(output, "\x1b[={mode}u")?;
        output.flush()?;
        ACTIVE.store(mode, Ordering::SeqCst);
    }
    Ok(())
}
pub fn disable() -> io::Result<()> {
    if ACTIVE.swap(0, Ordering::SeqCst) != 0 {
        execute!(io::stdout(), PopKeyboardEnhancementFlags)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_mode_preserves_native_text_and_modified_enter_while_navigation_reports_ctrl() {
        let text = flags(false);
        assert!(text.contains(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES));
        assert!(!text.contains(KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES));
        assert!(!text.contains(KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS));
        let navigation = flags(true);
        assert!(navigation.contains(KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES));
        assert!(navigation.contains(KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS));
    }
}
