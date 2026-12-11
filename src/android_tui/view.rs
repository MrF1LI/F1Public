use super::*;
use crate::{
    app::{Action, App},
    settings_tui,
    ui::{ACCENT, MUTED, SELECTED, TEXT, panel},
};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap},
};
fn hit(app: &mut App, area: Rect, command: Command) {
    app.hits.push((
        area,
        Action::Settings(settings_tui::Command::Android(command)),
    ));
}
fn buttons(f: &mut Frame, app: &mut App, area: Rect, labels: &[&str], panel: usize) {
    for (i, label) in labels.iter().enumerate().take(area.height as usize) {
        let rect = Rect::new(area.x, area.y + i as u16, area.width, 1);
        let state = &app.settings.android;
        let selected = !app.settings.sidebar_focus && state.panel == panel && state.button == i;
        f.render_widget(
            Paragraph::new(format!(" [ {label} ]")).style(
                Style::default()
                    .fg(if selected { ACCENT } else { TEXT })
                    .bg(if selected { SELECTED } else { crate::ui::BG }),
            ),
            rect,
        );
        hit(
            app,
            rect,
            if panel == 1 {
                Command::Frida(i)
            } else {
                Command::Certificate(i)
            },
        );
    }
}
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(3)]).split(area);
    let cols =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Percentage(68)]).split(rows[0]);
    let focus = !app.settings.sidebar_focus;
    let block = panel("Android devices", focus && app.settings.android.panel == 0);
    let inner = block.inner(cols[0]);
    f.render_widget(block, cols[0]);
    hit(app, cols[0], Command::Panel(0));
    let devices = &app.settings.android.devices;
    let items: Vec<_> = devices
        .iter()
        .map(|d| {
            let active = app.settings.android.active.as_deref() == Some(&d.serial);
            ListItem::new(vec![
                Line::from(format!("{}{}", if active { "● " } else { "  " }, d.serial)),
                Line::from(Span::styled(
                    format!(
                        "  {} · {}",
                        d.model.as_deref().unwrap_or("Android"),
                        d.state
                    ),
                    Style::default().fg(if d.state == "device" {
                        MUTED
                    } else {
                        Color::LightRed
                    }),
                )),
            ])
        })
        .collect();
    let list_rect = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(2),
    );
    let mut state = ListState::default().with_selected(Some(app.settings.android.selected));
    f.render_stateful_widget(
        List::new(items).highlight_style(Style::default().bg(SELECTED)),
        list_rect,
        &mut state,
    );
    for (slot, index) in (state.offset()..app.settings.android.devices.len())
        .take(list_rect.height as usize / 2)
        .enumerate()
    {
        hit(
            app,
            Rect::new(
                list_rect.x,
                list_rect.y + slot as u16 * 2,
                list_rect.width,
                2,
            ),
            Command::Select(index),
        );
    }
    if inner.height >= 2 {
        let rect = Rect::new(inner.x, inner.bottom() - 2, inner.width, 1);
        f.render_widget(
            Paragraph::new(" [ Refresh ]   [ Automatic ]").style(Style::default().fg(ACCENT)),
            rect,
        );
        let mid = rect.width.min(13);
        hit(app, Rect::new(rect.x, rect.y, mid, 1), Command::Refresh);
        hit(
            app,
            Rect::new(rect.x + mid, rect.y, rect.width - mid, 1),
            Command::Automatic,
        );
    }
    let panels = Layout::vertical([
        Constraint::Length(8),
        Constraint::Length(10),
        Constraint::Min(7),
    ])
    .split(cols[1]);
    let block = panel("Device information", false);
    let inner = block.inner(panels[0]);
    f.render_widget(block, panels[0]);
    let info = if let Some(info) = &app.settings.android.info {
        format!(
            "Device        {}\nModel         {} {}\nAndroid       {} · SDK {}\nArchitecture  {}\nAndroid user  {}\nRoot          {}",
            info.serial,
            info.manufacturer,
            info.model,
            info.android,
            info.sdk,
            info.abi,
            info.user,
            if info.root.is_some() {
                "available"
            } else {
                "unavailable"
            }
        )
    } else {
        "Choose an authorized device from adb devices.\nOffline/unauthorized devices cannot be selected.".into()
    };
    f.render_widget(
        Paragraph::new(info)
            .style(Style::default().fg(TEXT))
            .wrap(Wrap { trim: false }),
        inner,
    );
    let block = panel("Frida", focus && app.settings.android.panel == 1);
    let inner = block.inner(panels[1]);
    f.render_widget(block, panels[1]);
    hit(app, panels[1], Command::Panel(1));
    let text = if let Some(frida) = &app.settings.android.frida {
        format!(
            "Host CLI       {}\nDevice ABI     {}\nDevice server  {}\nStatus         {}",
            frida.host_version.as_deref().unwrap_or("not installed"),
            frida.abi,
            frida.server_version.as_deref().unwrap_or("not installed"),
            if frida.running { "running" } else { "stopped" }
        )
    } else {
        "Refresh to read Frida versions and device ABI".into()
    };
    f.render_widget(
        Paragraph::new(text).style(Style::default().fg(TEXT)),
        Rect::new(inner.x, inner.y, inner.width, inner.height.min(4)),
    );
    buttons(
        f,
        app,
        Rect::new(
            inner.x,
            inner.y + 4,
            inner.width,
            inner.height.saturating_sub(4),
        ),
        &[
            "Download & install matching server",
            "Start server",
            "Stop F1 server",
        ],
        1,
    );
    let block = panel("SSL certificates", focus && app.settings.android.panel == 2);
    let inner = block.inner(panels[2]);
    f.render_widget(block, panels[2]);
    hit(app, panels[2], Command::Panel(2));
    let text = if let Some(cert) = &app.settings.android.certificate {
        format!(
            "{}\n{}\nSHA-256 {}",
            cert.path.display(),
            cert.subject,
            cert.sha256
        )
    } else {
        "Choose a public CA certificate (.cer, .pem, .der).\nUser install requires Android confirmation.\nSystem install requires root; overlay lasts until reboot.".into()
    };
    let content_h = inner.height.saturating_sub(3);
    f.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .style(Style::default().fg(MUTED)),
        Rect::new(inner.x, inner.y, inner.width, content_h),
    );
    buttons(
        f,
        app,
        Rect::new(
            inner.x,
            inner.y + content_h,
            inner.width,
            inner.height - content_h,
        ),
        &[
            "Choose certificate",
            "Install as user CA",
            "Install as root / system CA",
        ],
        2,
    );
    let state = &app.settings.android;
    if let Some(progress) = &state.progress {
        let phase = (chrono::Utc::now().timestamp_millis() / 120).rem_euclid(10) as usize;
        let spin = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][phase];
        let title = format!("{spin} {}", progress.stage);
        let block = panel(&title, true);
        let inner = block.inner(rows[1]);
        f.render_widget(block, rows[1]);
        f.render_widget(
            Gauge::default()
                .ratio(progress.fraction.unwrap_or(0.0).clamp(0.0, 1.0))
                .gauge_style(Style::default().fg(ACCENT))
                .label(if let Some(p) = progress.fraction {
                    format!("{:.0}%", p * 100.0)
                } else {
                    "Working…".into()
                }),
            inner,
        );
    } else {
        f.render_widget(
            Paragraph::new(state.message.as_str())
                .style(Style::default().fg(if state.error { Color::LightRed } else { MUTED }))
                .wrap(Wrap { trim: false }),
            rows[1],
        );
    }
    if app.settings.android.picker.is_some() {
        draw_picker(f, app, area);
    }
    if app.settings.android.confirm.is_some() {
        draw_confirmation(f, app, area);
    }
}
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}
fn draw_picker(f: &mut Frame, app: &mut App, area: Rect) {
    let rect = centered(area, 90, 24);
    f.render_widget(Clear, rect);
    let block = panel("Choose CA certificate · .cer / .pem / .der", true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let picker = app.settings.android.picker.as_ref().unwrap();
    let path = Rect::new(inner.x, inner.y, inner.width, 1);
    f.render_widget(
        Paragraph::new(picker.path.value.as_str()).style(Style::default().fg(ACCENT)),
        path,
    );
    let list = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(2),
    );
    let items: Vec<_> = picker
        .entries
        .iter()
        .map(|(p, dir)| {
            ListItem::new(format!(
                " {}{}",
                if *dir { "▸ " } else { "  " },
                if p == picker.directory.parent().unwrap_or(p) {
                    "..".into()
                } else {
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }
            ))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(picker.selected));
    f.render_stateful_widget(
        List::new(items).highlight_style(Style::default().fg(ACCENT).bg(SELECTED)),
        list,
        &mut state,
    );
    if picker.typing && path.width > 0 {
        let column =
            unicode_width::UnicodeWidthStr::width(&picker.path.value[..picker.path.cursor]);
        f.set_cursor_position((path.x + (column as u16).min(path.width - 1), path.y));
    }
}
fn draw_confirmation(f: &mut Frame, app: &mut App, area: Rect) {
    let rect = centered(area, 78, 12);
    f.render_widget(Clear, rect);
    let block = panel("Install CA certificate?", true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let state = &app.settings.android;
    let store = state.confirm.unwrap();
    let text = format!(
        "Device: {}\nCertificate: {}\n\n{}",
        state.info.as_ref().unwrap().serial,
        state.certificate.as_ref().unwrap().subject,
        match store {
            certificates::Store::User =>
                "This copies the CA to Downloads and opens Android Security settings. Complete CA installation on the device.",
            certificates::Store::System =>
                "Root access required. Adds this CA to a temporary system trust-store overlay, including Android 14+ Conscrypt namespaces. Original system certificates are preserved; reboot removes the overlay.",
        }
    );
    f.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .style(Style::default().fg(TEXT)),
        inner,
    );
    let yes = state.yes;
    let row = Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                " [ Install ] ",
                Style::default()
                    .fg(if yes { ACCENT } else { TEXT })
                    .bg(if yes { SELECTED } else { crate::ui::BG }),
            ),
            Span::styled(
                " [ Cancel ] ",
                Style::default()
                    .fg(if !yes { ACCENT } else { TEXT })
                    .bg(if !yes { SELECTED } else { crate::ui::BG }),
            ),
        ]))
        .alignment(Alignment::Center),
        row,
    );
    let center = row.x + row.width / 2;
    hit(
        app,
        Rect::new(center.saturating_sub(13), row.y, 13, 1),
        Command::Confirm(true),
    );
    hit(
        app,
        Rect::new(center, row.y, 13.min(row.right().saturating_sub(center)), 1),
        Command::Confirm(false),
    );
}
