use crate::app::{Action, App, Input, PAGES, Screen};
use chrono::Local;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table,
        TableState, Wrap,
    },
};
use unicode_width::UnicodeWidthStr;

pub(crate) const BG: Color = Color::Rgb(15, 19, 27);
const PANEL: Color = BG;
pub(crate) const BORDER: Color = Color::Rgb(48, 59, 75);
pub(crate) const TEXT: Color = Color::Rgb(224, 231, 240);
pub(crate) const MUTED: Color = Color::Rgb(136, 151, 173);
pub(crate) const ACCENT: Color = Color::Rgb(87, 218, 209);
pub(crate) const SELECTED: Color = Color::Rgb(29, 51, 61);
fn style(color: Color) -> Style {
    Style::default().fg(color)
}
pub(crate) fn panel(title: &str, active: bool) -> Block<'_> {
    Block::default()
        .title(format!(" {title} "))
        .title_style(style(if active { ACCENT } else { MUTED }))
        .borders(Borders::ALL)
        .border_type(BorderType::Plain)
        .border_style(style(if active { ACCENT } else { BORDER }))
        .style(style(TEXT).bg(PANEL))
}
fn button(f: &mut Frame, app: &mut App, area: Rect, label: &str, active: bool, action: Action) {
    let color = if active { ACCENT } else { BORDER };
    f.render_widget(
        Paragraph::new(label).centered().style(
            style(if active { BG } else { TEXT })
                .bg(color)
                .add_modifier(Modifier::BOLD),
        ),
        area,
    );
    app.hits.push((area, action));
}
pub fn draw(f: &mut Frame, app: &mut App) {
    app.hits.clear();
    app.search_regions.clear();
    app.code_area = Rect::default();
    app.ai.area = Rect::default();
    app.content.note.area = Rect::default();
    app.dynamic.editor_area = Rect::default();
    let area = f.area();
    f.render_widget(Block::default().style(style(TEXT).bg(BG)), area);
    if area.width < 64 || area.height < 23 {
        f.render_widget(Paragraph::new("F1 / Android workspace\n\nResize your terminal to at least 64 × 23.\nCtrl+C to quit.").style(style(ACCENT)).wrap(Wrap { trim: false }), area.inner(Margin::new(2, 2)));
        return;
    }
    let outer = area.inner(Margin::new(2, 1));
    let rows = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(u16::from(app.install.busy)),
        Constraint::Length(1),
    ])
    .split(outer);
    let project_context = app.has_project_context();
    let (content_area, log_area) = if project_context && app.logcat.visible {
        let height = (rows[0].height * 2 / 5)
            .clamp(8, 16)
            .min(rows[0].height.saturating_sub(8));
        let split =
            Layout::vertical([Constraint::Min(1), Constraint::Length(height)]).split(rows[0]);
        (split[0], split[1])
    } else {
        (rows[0], Rect::default())
    };
    // Navigation spans the whole workspace; auxiliary panels split only the page body.
    let (content_area, navigation_title) = if app.screen == Screen::Workspace {
        let (body, title) = workspace_navigation(f, app, content_area);
        (body, Some(title))
    } else {
        (content_area, None)
    };
    let (content_area, ai_area) = if project_context && app.ai.visible {
        if content_area.width >= 110 {
            let split =
                Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)])
                    .split(content_area);
            (split[0], split[1])
        } else {
            let split = Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(content_area);
            (split[0], split[1])
        }
    } else {
        (content_area, Rect::default())
    };
    app.logcat_area = log_area;
    match app.screen {
        Screen::Projects => projects(f, app, content_area),
        Screen::Create if app.job.is_some() => {
            import_progress(f, app, content_area);
        }
        Screen::Create => create(f, app, content_area),
        Screen::Workspace => page_content(f, app, content_area),
    }
    let hint = match app.screen {
        Screen::Projects => "↑↓ select  enter open  / find  n new  d delete  s settings  q quit",
        Screen::Create => "tab next   shift+tab back   enter select   ctrl+s create   esc cancel",
        Screen::Workspace if app.permission_popup => "↑↓ scroll   esc close",
        Screen::Workspace if app.page == 0 && app.content.focus == 5 => {
            if app.webviews.searching {
                "type to filter  tab/enter results  ctrl+u clear  esc close"
            } else {
                "tab module  / search  enter source  r rescan  c cancel"
            }
        }
        Screen::Workspace if app.page == 0 && app.content.focus == 4 => {
            "tab focus  / find  ? all  enter actions  m menu"
        }
        Screen::Workspace if app.item_menu.is_some() => {
            "↑↓ select action   enter choose   ←/→ levels   esc close"
        }
        Screen::Workspace if app.project_menu.is_some() => {
            "PROJECTS   ↑↓ / j k select   enter open   esc cancel"
        }
        Screen::Workspace if app.menu.is_some() => {
            "MENU   ←→ / h l select   enter open   esc cancel"
        }
        Screen::Workspace if app.page == crate::app::VULNERABILITIES => {
            "tab module  ↑/↓ select/scroll  / filter  enter evidence  r reload"
        }
        Screen::Workspace if app.page == crate::app::API => app.endpoints.hint(),
        Screen::Workspace if app.page == crate::app::POC => app.poc.hint(),
        Screen::Workspace if app.page == crate::app::SETTINGS => app.settings.hint(),
        Screen::Workspace if app.page == 2 => crate::dynamic_tui::hint(&app.dynamic),
        Screen::Workspace if app.page == 3 && app.content.focus == 2 && app.memory.editing => {
            if rows[2].width < 100 {
                "enter scan  esc done  tab next"
            } else {
                "enter scan  esc done  tab focus  ctrl+u clear"
            }
        }
        Screen::Workspace if app.page == 3 && app.content.focus == 2 => {
            if rows[2].width < 100 {
                "e edit  s scan  esc stop  tab next"
            } else {
                "e edit  s scan  b encoding  esc stop  enter copy  / filter"
            }
        }
        Screen::Workspace if app.page == 3 => "tab focus  / find  ? all data  r refresh  m menu",
        Screen::Workspace
            if app.page == 1
                && matches!(
                    app.content.annotation_popup,
                    Some(crate::annotations::Popup::List(_))
                ) =>
        {
            "↑↓ annotation  enter open  p PoC with AI  e edit  d remove  esc close"
        }
        Screen::Workspace if app.page == 1 && app.content.annotation_popup.is_some() => {
            "↑↓ select  enter apply/open  d remove  esc close"
        }
        Screen::Workspace
            if app.page == 1 && app.content.focus == 1 && app.content.anchor.is_some() =>
        {
            "arrows/hjkl extend  a highlight  y copy  esc cancel"
        }
        Screen::Workspace if app.page == 1 && app.content.focus == 1 => {
            if rows[2].width < 100 {
                "v select  a mark  Ctrl+G link  enter menu"
            } else {
                "v/V select  a mark  Ctrl+G link  F6 rename  F7 deobf  [/] files  enter menu  x close"
            }
        }
        Screen::Workspace if app.page == 1 => "tab focus  / find  ? all  x close file  m menu",
        Screen::Workspace => "tab focus  / find  ? all  m menu",
    };
    let hint = if app.browser_search() && app.content.focus == 1 {
        "tab results  / find  ? all  enter menu  alt+PgUp/PgDn note"
    } else if let Some(search) = &app.search {
        if app.browser_search() && !search.editing {
            "↑↓ preview  enter preview  tab code  / edit  esc close"
        } else if search.editing && search.scope.live_filter() {
            if rows[2].width < 100 {
                "live filter  tab results  esc close"
            } else {
                "live filter   ↑↓ select   enter/tab results   ctrl+u clear   esc close"
            }
        } else if rows[2].width < 100 {
            if search.editing {
                "enter find  tab results  esc close"
            } else {
                "↑↓ select  enter open  tab edit  esc"
            }
        } else if search.editing {
            "enter search   tab results   ctrl+u clear   esc close"
        } else {
            "↑↓ select   enter open   tab edit   esc close"
        }
    } else if app.browser.is_some() {
        "space select   enter add   esc back"
    } else if rows[2].width < 90
        && app.screen == Screen::Workspace
        && app.page != 2
        && app.page != crate::app::VULNERABILITIES
        && app.page != crate::app::API
        && app.page != crate::app::SETTINGS
        && !(app.page == 3 && app.content.focus == 2)
        && !(app.page == 1 && app.content.focus == 1)
    {
        if app.page == 1 {
            "tab  / find  ? all  x close  m menu"
        } else {
            "tab  / find  ? all  m menu"
        }
    } else {
        hint
    };
    let hint = if app.logcat.visible && app.logcat.focused {
        if app.logcat.level_menu.is_some() {
            "↑↓ level  enter select  esc close"
        } else if app.logcat.editing {
            "enter filter  ctrl+u clear  esc done"
        } else if rows[2].width < 100 {
            "/ filter  l level  p pause  F3 page"
        } else {
            "/ filter  l level  p pause  c clear  f follow  enter copy  F3 page"
        }
    } else {
        hint
    };
    let hint = if app.annotation_draft.is_some() {
        "enter save description  esc cancel  ctrl+u clear"
    } else {
        hint
    };
    let hint = if app.ai.visible && app.ai.focused {
        app.ai.hint()
    } else {
        hint
    };
    let hint = if !project_context
        || (app.screen == Screen::Workspace
            && app.page == crate::app::SETTINGS
            && (app.settings.shortcuts.capture.is_some()
                || app.settings.shortcuts.reset_all.is_some()))
    {
        hint.to_string()
    } else if app.search.is_some() {
        format!("F2 logcat  {hint}")
    } else if app.ai.visible && app.ai.focused {
        format!("F8 AI  {hint}")
    } else {
        format!("F2 logcat  F8 AI  {hint}")
    };
    let (context, typing) = app
        .shortcut_context()
        .unwrap_or((crate::shortcuts::Context::Modal, true));
    let hint = app.settings.shortcuts.keymap.hint(&hint, context, typing);
    let hint = hint.as_str();
    let hint = if app.rename.dialog.is_some() {
        "enter rename  esc cancel  ctrl+u clear  empty resets alias"
    } else if app.rename.busy() {
        "JADX rename running · F6 in preview cancels · navigation available"
    } else {
        hint
    };
    let status = if app.logcat.visible && app.logcat.focused {
        app.logcat
            .filter_error
            .as_ref()
            .unwrap_or(&app.logcat.status)
            .clone()
    } else if let Some(search) = &app.search {
        if search.running {
            "Searching…".into()
        } else if !search.submitted {
            "Type a query".into()
        } else {
            format!(
                "{} matches{} · {} skipped",
                search.batch.hits.len(),
                if search.batch.limited { " (limit)" } else { "" },
                search.batch.skipped
            )
        }
    } else if app.screen == Screen::Workspace && app.page == crate::app::VULNERABILITIES {
        app.vulnerabilities.status.clone()
    } else if app.screen == Screen::Workspace && app.page == crate::app::API {
        if app.endpoints.focus >= 2 {
            app.endpoints.request_status().to_owned()
        } else {
            app.endpoints.status.clone()
        }
    } else if app.screen == Screen::Workspace && app.page == crate::app::SETTINGS {
        app.settings.message.clone()
    } else if app.page == 3 && app.memory.busy {
        app.memory.status.clone()
    } else if app.page == 3 && app.device.busy {
        app.device.status.clone()
    } else if !app.message.is_empty() {
        app.message.clone()
    } else if app.screen == Screen::Workspace && app.page == 3 {
        app.device.status.clone()
    } else if app.screen == Screen::Workspace && app.page == 1 && app.content.focus == 1 {
        app.content
            .session_error
            .as_ref()
            .or(app.content.annotations.error.as_ref())
            .or(app.content.annotations.notice.as_ref())
            .cloned()
            .unwrap_or_else(|| {
                format!(
                    "L{}:{} · {} annotations{}",
                    app.content.cursor.line + 1,
                    app.content.cursor.column + 1,
                    app.content.annotations.items.len(),
                    if app.content.anchor.is_some() {
                        " · VISUAL"
                    } else {
                        ""
                    }
                )
            })
    } else if app.screen == Screen::Workspace && app.page == 1 && !app.content.status.is_empty() {
        format!("JADX: {}", app.content.status)
    } else {
        String::new()
    };
    let status = if app.screen == Screen::Workspace
        && app.page == crate::app::POC
        && app.message.is_empty()
        && !(app.ai.visible && app.ai.focused)
        && !(app.logcat.visible && app.logcat.focused)
    {
        app.poc.status.clone()
    } else {
        status
    };
    let status = app.definition_status().unwrap_or(status);
    let hint = if app.definition_range().is_some() {
        "enter definition  esc cancel  Alt+←/→ history"
    } else {
        hint
    };
    let hint = if app.poc.capturing() {
        "↑↓ notebook  enter add/save  esc cancel  ctrl+u clear name"
    } else {
        hint
    };
    let hint = if app.code_menu.is_some() {
        "↑↓ select  enter choose  ←/→ levels  esc close  1–6 highlight  y copy"
    } else {
        hint
    };
    let hint = if app.static_menu.is_some() {
        "↑↓ choose  enter select  ←/esc back"
    } else if app.page == 0
        && matches!(app.content.focus, 2 | 4)
        && app.search.is_none()
        && app.item_menu.is_none()
    {
        "s sort  f filter  / search  enter actions  tab module"
    } else {
        hint
    };
    let hint = if app
        .item_menu
        .as_ref()
        .is_some_and(|m| m.module == crate::item_actions::DECOMPILER_FILE)
    {
        "↑↓ select  →/enter open  ←/esc back"
    } else {
        hint
    };
    let hint_width = (UnicodeWidthStr::width(hint) as u16).min(if app.search.is_some() {
        rows[2].width.saturating_mul(3) / 4
    } else {
        rows[2].width.saturating_mul(3) / 5
    });
    let footer = Layout::horizontal([
        Constraint::Length(hint_width),
        Constraint::Length(2),
        Constraint::Min(1),
    ])
    .split(rows[2]);
    f.render_widget(Paragraph::new(hint).style(style(MUTED)), footer[0]);
    let status = truncate_status(&status, footer[2].width);
    f.render_widget(
        Paragraph::new(status)
            .right_aligned()
            .style(style(if app.message.is_empty() {
                MUTED
            } else {
                ACCENT
            })),
        footer[2],
    );
    if app.browser.is_some() {
        browser(f, app, area);
    }
    if app.search.is_some() {
        inline_search(f, app, area);
    }
    if app.annotation_draft.is_some() {
        annotation_description(f, app, content_area);
    }
    if project_context && app.logcat.visible {
        logcat_drawer(f, app, log_area);
    }
    if app.install.busy {
        install_progress(f, app, rows[1]);
    }
    if project_context && app.ai.visible {
        crate::ai_tui::draw(f, app, ai_area);
    }
    if let Some(title_rect) = navigation_title {
        workspace_overlays(f, app, rows[0], title_rect);
    }
    crate::workflow_tui::draw(f, app);
    crate::rename_tui::draw(f, app);
    crate::deobfuscation_tui::draw(f, app);
    crate::code_menu::draw(f, app);
    crate::static_tui::draw(f, app);
    crate::poc_tui::draw_capture(f, app);
}
pub(crate) fn truncate_status(status: &str, width: u16) -> String {
    let status: String = status.split_whitespace().collect::<Vec<_>>().join(" ");
    if UnicodeWidthStr::width(status.as_str()) <= width as usize {
        return status;
    }
    if width == 0 {
        return String::new();
    }
    let mut result = String::new();
    for c in status.chars() {
        if UnicodeWidthStr::width(result.as_str())
            + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)
            >= width as usize
        {
            break;
        }
        result.push(c);
    }
    result.push('…');
    result
}
fn projects(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .split(area);
    let top = Layout::horizontal([
        Constraint::Min(1),
        Constraint::Length(14),
        Constraint::Length(12),
        Constraint::Length(21),
    ])
    .split(rows[0]);
    button(
        f,
        app,
        Rect {
            height: 1,
            ..top[1]
        },
        "Settings [s]",
        false,
        Action::Page(crate::app::SETTINGS),
    );
    button(
        f,
        app,
        Rect {
            height: 1,
            ..top[2]
        },
        "Delete [d]",
        false,
        Action::DeleteProject,
    );
    f.render_widget(
        Paragraph::new("Your projects").style(style(TEXT).add_modifier(Modifier::BOLD)),
        top[0],
    );
    button(
        f,
        app,
        Rect {
            height: 1,
            ..top[3]
        },
        "+ New project  [n]",
        true,
        Action::New,
    );
    f.render_widget(
        Paragraph::new(format!(
            "{} project{}  /  Android assessments",
            app.projects.len(),
            if app.projects.len() == 1 { "" } else { "s" }
        ))
        .style(style(MUTED)),
        rows[1],
    );
    app.search_regions
        .push((crate::search::Scope::Projects, rows[2]));
    let block = panel("PROJECT LIBRARY", false);
    let inside = block.inner(rows[2]);
    f.render_widget(block, rows[2]);
    if app.projects.is_empty() {
        let inner = inside.inner(Margin::new(3, 2));
        f.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    "A home for every assessment.",
                    style(TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from("Create a project, add your APKs, and keep your work together."),
                Line::from(""),
                Line::from(Span::styled(
                    "Press n to create your first project.",
                    style(ACCENT),
                )),
            ])
            .wrap(Wrap { trim: false }),
            inner,
        );
    } else {
        let visible = (inside.height / 4).max(1) as usize;
        let start = app.selected.saturating_sub(visible - 1);
        for (slot, index) in (start..app.projects.len()).take(visible).enumerate() {
            let y = inside.y + slot as u16 * 4;
            if y + 3 > inside.bottom() {
                break;
            }
            let p = &app.projects[index];
            let selected = index == app.selected;
            let row = Rect::new(inside.x, y, inside.width, 4.min(inside.bottom() - y));
            let date = p
                .modified_at
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string();
            let lines = vec![
                Line::from(vec![
                    Span::styled(if selected { "  ▸ " } else { "    " }, style(ACCENT)),
                    Span::styled(
                        &p.name,
                        style(if selected { ACCENT } else { TEXT }).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(Span::styled(
                    format!("    {}", p.path.display()),
                    style(MUTED),
                )),
                Line::from(Span::styled(
                    format!(
                        "    Modified {date}  ·  {} APK{}",
                        p.apks.len(),
                        if p.apks.len() == 1 { "" } else { "s" }
                    ),
                    style(MUTED),
                )),
            ];
            f.render_widget(
                Paragraph::new(lines).style(Style::default().bg(if selected {
                    SELECTED
                } else {
                    PANEL
                })),
                row,
            );
            app.hits.push((row, Action::Open(index)));
        }
    }
    f.render_widget(
        Paragraph::new(format!(
            "Default location  {}",
            app.store.default_root.display()
        ))
        .style(style(MUTED)),
        rows[3],
    );
}
fn input(f: &mut Frame, area: Rect, title: &str, input: &Input, focused: bool) {
    let block = panel(title, focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let width = inner.width.saturating_sub(1) as usize;
    let prefix = &input.value[..input.cursor];
    let mut start = 0;
    while UnicodeWidthStr::width(&prefix[start..]) > width {
        start += prefix[start..].chars().next().unwrap().len_utf8();
    }
    f.render_widget(
        Paragraph::new(&input.value[start..]).style(style(TEXT)),
        inner,
    );
    if focused {
        f.set_cursor_position((
            inner.x + UnicodeWidthStr::width(&prefix[start..]) as u16,
            inner.y,
        ));
    }
}
fn create(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);
    f.render_widget(
        Paragraph::new("Create a project").style(style(TEXT).add_modifier(Modifier::BOLD)),
        rows[0],
    );
    input(
        f,
        rows[1],
        "PROJECT NAME",
        &app.form.name,
        app.form.focus == 0 && app.browser.is_none() && !app.ai.focused,
    );
    app.hits.push((rows[1], Action::Focus(0)));
    input(
        f,
        rows[3],
        "PROJECT LOCATION · parent directory",
        &app.form.location,
        app.form.focus == 1 && app.browser.is_none() && !app.ai.focused,
    );
    app.hits.push((rows[3], Action::Focus(1)));
    let block = panel("APPLICATIONS · enter / a to browse", app.form.focus == 2);
    let inside = block.inner(rows[5]);
    f.render_widget(block, rows[5]);
    app.hits.push((rows[5], Action::Focus(2)));
    if app.form.apks.is_empty() {
        f.render_widget(Paragraph::new("  No APKs added yet. Add at least one APK to create this project.\n  Select APK files to copy them into this workspace.").style(style(MUTED)), inside);
    } else {
        let items: Vec<_> = app
            .form
            .apks
            .iter()
            .map(|p| ListItem::new(format!("  {}", p.display())))
            .collect();
        let mut state = ListState::default().with_selected(Some(app.form.selected));
        f.render_stateful_widget(
            List::new(items).highlight_style(style(ACCENT).bg(SELECTED)),
            inside,
            &mut state,
        );
    }
    if inside.width > 24 {
        let browse = Rect::new(inside.right() - 20, rows[5].y, 19, 1);
        button(
            f,
            app,
            browse,
            "+ Browse APKs",
            app.form.focus == 2,
            Action::Browse,
        );
    }
    let actions = Layout::horizontal([
        Constraint::Length(21),
        Constraint::Length(3),
        Constraint::Length(12),
        Constraint::Min(1),
    ])
    .split(rows[7]);
    button(
        f,
        app,
        actions[0],
        "Create project",
        app.form.focus == 3,
        Action::Create,
    );
    button(f, app, actions[2], "Cancel", false, Action::Back);
    f.render_widget(
        Paragraph::new(format!(
            "  {} APKs selected · del removes selected APK",
            app.form.apks.len()
        ))
        .style(style(MUTED)),
        rows[6],
    );
}
fn workspace_navigation(f: &mut Frame, app: &mut App, area: Rect) -> (Rect, Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(area);
    let selected = app.menu.unwrap_or(app.page + 1);
    let mut x = rows[0].x;
    f.render_widget(
        Paragraph::new("> ").style(style(if app.menu.is_some() { ACCENT } else { TEXT })),
        Rect::new(x, rows[0].y, 2, 1),
    );
    x += 2;
    let compact =
        PAGES.iter().map(|label| label.len() + 3).sum::<usize>() + 2 > rows[0].width as usize;
    let start = if rows[0].width < 56 { app.page } else { 0 };
    for (page, label) in PAGES.iter().enumerate().skip(start) {
        let active = page + 1 == selected && app.project_menu.is_none();
        let label = if *label == "Vulnerabilities" && rows[0].width < 72 {
            "Vulns"
        } else {
            label
        };
        let text = if compact && !active {
            label.to_string()
        } else {
            navigation_label(label, active)
        };
        let width = text.len() as u16;
        if x + width > rows[0].right() {
            break;
        }
        let item = Rect::new(x, rows[0].y, width, 1);
        f.render_widget(
            Paragraph::new(text).style(style(if active { ACCENT } else { TEXT })),
            item,
        );
        app.hits.push((item, Action::Page(page)));
        x += width + 1;
    }
    let title_width = rows[0].right().saturating_sub(x + 1);
    let title_rect = Rect::new(x + 1, rows[0].y, title_width, 1);
    let name = app
        .current
        .as_ref()
        .map(|p| p.name.as_str())
        .unwrap_or("Project");
    let title_active = app.project_menu.is_some() || app.menu == Some(0);
    // Keep the icon visible even for long project names.
    let mut title = String::new();
    let available = title_width.saturating_sub(3) as usize;
    for c in name.chars() {
        if UnicodeWidthStr::width(title.as_str())
            + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)
            > available
        {
            break;
        }
        title.push(c);
    }

    f.render_widget(
        Paragraph::new(title)
            .right_aligned()
            .style(style(if title_active { ACCENT } else { TEXT })),
        Rect::new(
            title_rect.x,
            title_rect.y,
            title_rect.width.saturating_sub(3),
            1,
        ),
    );
    let icon_rect = Rect::new(title_rect.right().saturating_sub(2), title_rect.y, 2, 1);
    if let (Some(icon), Some(picker)) = (&app.content.icon, &app.image_picker) {
        if app.project_menu.is_none() && app.item_menu.is_none() && !app.permission_popup {
            if app.content.nav_icon_protocol.is_none() {
                app.content.nav_icon_protocol =
                    Some(picker.new_resize_protocol(image::DynamicImage::ImageRgba8(icon.clone())));
            }
            if let Some(protocol) = &mut app.content.nav_icon_protocol {
                f.render_stateful_widget(
                    ratatui_image::StatefulImage::default().resize(ratatui_image::Resize::Fit(
                        Some(image::imageops::FilterType::Lanczos3),
                    )),
                    icon_rect,
                    protocol,
                );
            }
        }
    } else {
        f.render_widget(Paragraph::new("▣").style(style(ACCENT)), icon_rect);
    }
    app.hits.push((title_rect, Action::ProjectMenu));
    (rows[2], title_rect)
}
fn workspace_overlays(f: &mut Frame, app: &mut App, area: Rect, title_rect: Rect) {
    if app.permission_popup {
        permission_popup(f, app, area);
    }
    if app.item_menu.is_some() {
        item_dropdown(f, app, area);
    }
    if app.project_menu.is_some() {
        project_dropdown(f, app, area, title_rect);
    }
}
fn import_progress(f: &mut Frame, app: &App, area: Rect) {
    let block = panel("IMPORTING APPLICATIONS", true);
    let inner = block.inner(area).inner(Margin::new(2, 1));
    f.render_widget(block, area);
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Min(1),
    ])
    .split(inner);
    let progress = app.import_progress.as_ref();
    let ratio = progress
        .map(|p| p.completed as f64 / p.total.max(1) as f64)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    f.render_widget(
        Paragraph::new(
            progress
                .map(|p| format!("{}\n{}", p.stage, p.file))
                .unwrap_or_else(|| "Preparing import…".into()),
        )
        .style(style(TEXT)),
        rows[0],
    );
    f.render_widget(
        ratatui::widgets::Gauge::default()
            .ratio(ratio)
            .label(format!("{:.0}%", ratio * 100.0))
            .gauge_style(style(ACCENT).bg(SELECTED))
            .block(panel("Import progress", false)),
        rows[1],
    );
    f.render_widget(Paragraph::new("Reading metadata → copying and hashing → JADX → publishing\nJADX percentages are shown when supplied by the tool; otherwise the bar tracks import stages.").wrap(Wrap{trim:false}).style(style(MUTED)),rows[2]);
}
fn page_content(f: &mut Frame, app: &mut App, area: Rect) {
    if app.page == crate::app::API && app.job.is_none() {
        crate::endpoints_tui::draw(f, app, area);
        return;
    }
    if app.page == crate::app::VULNERABILITIES {
        crate::vulnerabilities_tui::draw(f, app, area);
        return;
    }
    if app.page == crate::app::POC {
        crate::poc_tui::draw(f, app, area);
        return;
    }

    if app.page == crate::app::SETTINGS {
        crate::settings_tui::draw(f, app, area);
        return;
    }
    if app.job.is_some() {
        import_progress(f, app, area);
        return;
    }
    if app.current.as_ref().is_some_and(|p| p.version == 1) {
        f.render_widget(Paragraph::new("Legacy project: press r to retry upgrading its APK layout. Original files are preserved.").wrap(Wrap { trim: false }).block(panel("PROJECT UPGRADE", false)), area);
        return;
    }
    if app.current.as_ref().is_none_or(|p| p.apks.is_empty()) {
        f.render_widget(
            Paragraph::new("No APK was imported into this project.\n\nPress Enter or i, or click Add APKs below, to import and decompile an application.").wrap(Wrap { trim: false }).block(panel(PAGES[app.page], false)),
            area,
        );
        let button_area = Rect::new(
            area.x + 2,
            area.y + 6,
            24.min(area.width.saturating_sub(4)),
            1,
        );
        button(
            f,
            app,
            button_area,
            "+ Add APKs  [i]",
            true,
            Action::AddApks,
        );
        return;
    }
    match app.page {
        0 => static_modules(f, app, area),
        1 => decompiler(f, app, area),
        2 => crate::dynamic_tui::draw(f, app, area),
        3 => device_view(f, app, area),
        _ => f.render_widget(panel(PAGES[app.page], false), area),
    }
}
fn memory_scanner(f: &mut Frame, app: &mut App, area: Rect) {
    use crate::search::Scope;
    app.search_regions.push((Scope::Memory, area));
    let block = panel("Memory Scanner · Frida", app.content.focus == 2);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::ContentFocus(2)));
    if inner.height < 2 {
        return;
    }
    let controls = Layout::horizontal([
        Constraint::Min(10),
        Constraint::Length(9),
        Constraint::Length(8),
        Constraint::Length(12),
    ])
    .split(Rect::new(inner.x, inner.y, inner.width, 1));
    f.render_widget(
        Paragraph::new(format!("Text: {}", app.memory.input.value))
            .style(style(if app.memory.editing { ACCENT } else { TEXT }).bg(SELECTED)),
        controls[0],
    );
    app.hits.push((controls[0], Action::MemoryEdit));
    if app.memory.editing && app.content.focus == 2 {
        let width = controls[0].width.saturating_sub(7) as usize;
        let prefix = &app.memory.input.value[..app.memory.input.cursor];
        let mut start = 0;
        while UnicodeWidthStr::width(&prefix[start..]) > width {
            start += prefix[start..].chars().next().unwrap().len_utf8();
        }
        f.render_widget(
            Paragraph::new(format!("Text: {}", &app.memory.input.value[start..]))
                .style(style(ACCENT).bg(SELECTED)),
            controls[0],
        );
        if !app.ai.focused {
            f.set_cursor_position((
                controls[0].x + 6 + UnicodeWidthStr::width(&prefix[start..]) as u16,
                controls[0].y,
            ));
        }
    }
    button(
        f,
        app,
        controls[1],
        "Scan [s]",
        !app.memory.busy,
        Action::MemoryScan,
    );
    button(
        f,
        app,
        controls[2],
        "Stop",
        app.memory.busy,
        Action::MemoryStop,
    );
    button(
        f,
        app,
        controls[3],
        if app.memory.encoding == 0 {
            "UTF8+16 [b]"
        } else if app.memory.encoding == 1 {
            "UTF-8 [b]"
        } else {
            "UTF-16 [b]"
        },
        false,
        Action::MemoryEncoding,
    );
    f.render_widget(
        Paragraph::new(format!(
            "{}{}",
            app.memory
                .pid
                .map(|pid| format!("PID {pid} · "))
                .unwrap_or_default(),
            app.memory.status
        ))
        .style(style(MUTED)),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );
    let results = Rect::new(
        inner.x,
        inner.y + 2,
        inner.width,
        inner.height.saturating_sub(2),
    );
    let wide = inner.width >= 110;
    let rows = app.memory.matches.iter().map(|hit| {
        let mut cells = vec![
            Cell::from(hit.address.clone()).style(style(ACCENT)),
            Cell::from(hit.encoding.clone()),
            Cell::from(hit.context.clone()),
        ];
        if wide {
            cells.push(Cell::from(format!("{} {}", hit.protection, hit.source)));
        }
        Row::new(cells)
    });
    let mut widths = vec![
        Constraint::Length(18),
        Constraint::Length(10),
        Constraint::Min(8),
    ];
    let mut headers = vec!["Address", "Encoding", "Context"];
    if wide {
        widths.push(Constraint::Length(22));
        headers.push("Memory range");
    }
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(Row::new(headers).style(style(MUTED)))
        .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
    let mut state = TableState::default().with_selected(Some(app.memory.selected));
    f.render_stateful_widget(table, results, &mut state);
    for slot in 0..results.height.saturating_sub(1) as usize {
        let index = state.offset() + slot;
        if index >= app.memory.matches.len() {
            break;
        }
        app.hits.push((
            Rect::new(results.x, results.y + 1 + slot as u16, results.width, 1),
            Action::MemoryRow(index),
        ));
    }
}
fn device_view(f: &mut Frame, app: &mut App, area: Rect) {
    use crate::{device::Kind, search::Scope};
    let rows =
        Layout::vertical([Constraint::Percentage(60), Constraint::Percentage(40)]).split(area);
    memory_scanner(f, app, rows[1]);
    let panes =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Percentage(68)]).split(rows[0]);
    app.search_regions.extend([
        (Scope::DeviceFiles, panes[0]),
        (Scope::DeviceCode, panes[1]),
        (Scope::DeviceGlobal, panes[1]),
    ]);
    let block = panel("Device files", app.content.focus == 0);
    let inner = block.inner(panes[0]);
    f.render_widget(block, panes[0]);
    app.hits.push((panes[0], Action::ContentFocus(0)));
    let root = app
        .device
        .client
        .as_ref()
        .map(|c| c.root.clone())
        .unwrap_or_else(|| format!("/data/data/{}", app.content.info.package));
    f.render_widget(
        Paragraph::new(root).style(style(MUTED)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let list = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1),
    );
    if let Some(error) = &app.device.error
        && (app.device.client.is_none() || app.device.nodes.is_empty())
    {
        f.render_widget(Paragraph::new(format!("{error}\n\nPress r to reconnect/refresh.\n\nApp must be installed and accessible via run-as or authorized root.")).wrap(Wrap{trim:false}).style(style(MUTED)),list);
    } else if app.device.busy && app.device.nodes.is_empty() {
        f.render_widget(
            Paragraph::new("Connecting / loading app data…")
                .wrap(Wrap { trim: false })
                .style(style(MUTED)),
            list,
        );
    } else if app.device.nodes.is_empty() {
        f.render_widget(
            Paragraph::new(if app.device.client.is_some() {
                "Empty app data directory"
            } else {
                "Press r to connect to Android"
            })
            .style(style(MUTED)),
            list,
        );
    } else {
        let items = app
            .device
            .nodes
            .iter()
            .map(|(entry, depth)| {
                ListItem::new(format!(
                    "{}{}{}",
                    "  ".repeat((*depth).min(20)),
                    match entry.kind {
                        Kind::Directory =>
                            if app.device.expanded.contains(&entry.path) {
                                "▾ "
                            } else {
                                "▸ "
                            },
                        Kind::Link => "↗ ",
                        Kind::Other => "◇ ",
                        Kind::File => "  ",
                    },
                    entry
                        .name
                        .chars()
                        .map(|c| if c.is_control() { '�' } else { c })
                        .collect::<String>()
                ))
                .style(style(if entry.kind == Kind::Directory {
                    ACCENT
                } else {
                    TEXT
                }))
            })
            .collect::<Vec<_>>();
        let mut state = ListState::default().with_selected(Some(app.device.selected));
        f.render_stateful_widget(
            List::new(items).highlight_style(style(ACCENT).bg(SELECTED)),
            list,
            &mut state,
        );
        for slot in 0..list.height as usize {
            let index = state.offset() + slot;
            if index >= app.device.nodes.len() {
                break;
            }
            app.hits.push((
                Rect::new(list.x, list.y + slot as u16, list.width, 1),
                Action::DeviceRow(index),
            ));
        }
    }
    let title = if app.device.preview.path.is_empty() {
        "Device preview · read-only"
    } else {
        &app.device.preview.path
    };
    let block = panel(title, app.content.focus == 1);
    let inside = block.inner(panes[1]);
    f.render_widget(block, panes[1]);
    app.hits.push((panes[1], Action::ContentFocus(1)));
    let lines = app
        .device
        .preview
        .highlighted
        .iter()
        .enumerate()
        .skip(app.device.scroll)
        .take(inside.height as usize)
        .map(|(index, line)| {
            let marked;
            let line = if matches!(
                app.last_scope,
                Some(Scope::DeviceCode | Scope::DeviceGlobal)
            ) && !app.last_query.is_empty()
            {
                marked = crate::highlight::mark(line, &app.last_query);
                &marked
            } else {
                line
            };
            let mut spans = vec![Span::styled(format!("{:>5} │ ", index + 1), style(MUTED))];
            spans.extend(crate::highlight::clip(line, app.device.column));
            Line::from(spans)
        })
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(lines), inside);
}
fn wrap_value(text: &str, width: u16) -> Vec<String> {
    let width = width.max(1) as usize;
    let mut lines = vec![];
    let mut line = String::new();
    let mut used = 0;
    for c in text.chars().filter(|c| !c.is_control()) {
        let cells = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + cells > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push(c);
        used += cells;
    }
    lines.push(line);
    lines
}
/// Use the same widths for measuring and drawing wrapped metadata.
struct InfoColumns {
    icon: u16,
    label: u16,
    value: u16,
}
fn info_columns(inner_width: u16) -> InfoColumns {
    let icon = if inner_width >= 45 { 14 } else { 8 }.min(inner_width.saturating_sub(14));
    let text = inner_width.saturating_sub(icon + 1);
    let label = 10.min(text.saturating_sub(6));
    InfoColumns {
        icon,
        label,
        value: text.saturating_sub(label + 1).max(1),
    }
}
fn info_panel_heights(app: &App, width: u16) -> [u16; 2] {
    let columns = info_columns(width.saturating_sub(2));
    crate::item_actions::fields(&app.content).map(|fields| {
        let rows = fields
            .iter()
            .map(|(_, value)| wrap_value(value, columns.value).len())
            .sum::<usize>();
        // Seven rows accommodate the icon; two more rows contain the square border.
        (rows.max(7).min(u16::MAX as usize - 2) as u16) + 2
    })
}
fn static_modules(f: &mut Frame, app: &mut App, area: Rect) {
    let columns =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)]).split(area);
    let wanted = info_panel_heights(app, columns[0].width);
    let upper_height = wanted[0]
        .saturating_add(wanted[1])
        .min(area.height.saturating_sub(10).max(area.height / 2));
    let rows = Layout::vertical([
        Constraint::Length(upper_height),
        Constraint::Fill(5),
        Constraint::Fill(4),
    ])
    .split(area);
    let left = Rect::new(columns[0].x, rows[0].y, columns[0].width, rows[0].height);
    let right = Rect::new(columns[1].x, rows[0].y, columns[1].width, rows[0].height);
    info_modules(f, app, left);
    permissions_module(f, app, right);
    let middle =
        Layout::horizontal([Constraint::Percentage(65), Constraint::Percentage(35)]).split(rows[1]);
    components_module(f, app, middle[0]);
    component_details(f, app, middle[1]);
    crate::webviews_tui::draw(f, app, rows[2]);
}
pub(crate) fn component_type_color(kind: &str) -> Color {
    match kind {
        "activity" | "activity-alias" => Color::Rgb(110, 184, 255),
        "service" => Color::Rgb(191, 148, 255),
        "receiver" => Color::Rgb(255, 197, 110),
        "provider" => Color::Rgb(112, 224, 157),
        _ => MUTED,
    }
}
pub(crate) fn component_exported_color(exported: &str) -> Color {
    if exported == "Yes" {
        Color::Rgb(255, 164, 120)
    } else {
        ACCENT
    }
}

fn components_module(f: &mut Frame, app: &mut App, area: Rect) {
    app.search_regions
        .push((crate::search::Scope::Components, area));
    let visible = app.content.visible_rows(2);
    let title = if visible.len() == app.content.components.len() {
        format!("Main Components ({})", visible.len())
    } else {
        format!(
            "Main Components ({}/{})",
            visible.len(),
            app.content.components.len()
        )
    };
    let block = panel(&title, app.content.focus == 2);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::ContentFocus(2)));
    if visible.is_empty() {
        f.render_widget(
            Paragraph::new(app.content.manifest_error.as_deref().unwrap_or(
                if app.content.components.is_empty() {
                    "No manifest components"
                } else {
                    "No matching components · f to change filters"
                },
            ))
            .wrap(Wrap { trim: false })
            .style(style(MUTED)),
            inner,
        );
        return;
    }
    let widths = [
        Constraint::Length(8),
        Constraint::Min(1),
        Constraint::Length(8),
    ];
    let columns = Layout::horizontal(widths).spacing(1).split(inner);
    let names: Vec<_> = visible
        .iter()
        .map(|i| wrap_value(&app.content.components[*i].name, columns[1].width))
        .collect();
    let rows = visible.iter().zip(&names).map(|(i, name)| {
        let c = &app.content.components[*i];
        Row::new(vec![
            Cell::from(c.kind.clone()).style(style(component_type_color(&c.kind))),
            Cell::from(
                name.iter()
                    .map(|s| Line::from(s.clone()))
                    .collect::<Vec<_>>(),
            ),
            Cell::from(c.exported.clone()).style(style(component_exported_color(&c.exported))),
        ])
        .height(name.len() as u16)
    });
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(
            Row::new(app.content.table_orders[0].headers(&["Type", "Name", "Exported"]))
                .style(style(MUTED)),
        )
        .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
    let mut state =
        TableState::default().with_selected(visible.iter().position(|i| *i == app.content.row[2]));
    f.render_stateful_widget(table, inner, &mut state);
    let mut y = inner.y + 1;
    for (index, name) in names.iter().enumerate().skip(state.offset()) {
        if y >= inner.bottom() {
            break;
        }
        let height = (name.len() as u16).min(inner.bottom() - y);
        app.hits.push((
            Rect::new(inner.x, y, inner.width, height),
            Action::StaticRow(2, visible[index]),
        ));
        y += height;
    }
}
fn component_detail_lines(component: &crate::manifest::Component) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(Span::styled(component.name.clone(), style(ACCENT))),
        Line::from(format!(
            "{} · Exported: {} ({})",
            component.kind, component.exported, component.exported_source
        )),
    ];
    if component.filters.is_empty() {
        lines.push(Line::from("No intent filters"));
    }
    for (index, filter) in component.filters.iter().enumerate() {
        lines.push(Line::from(Span::styled(
            format!("Intent filter {}", index + 1),
            style(ACCENT),
        )));
        for (key, value) in &filter.attributes {
            lines.push(Line::from(format!("  {key}: {value}")));
        }
        for action in &filter.actions {
            lines.push(Line::from(format!("  action: {action}")));
        }
        for category in &filter.categories {
            lines.push(Line::from(format!("  category: {category}")));
        }
        for data in &filter.data {
            lines.push(Line::from("  data:"));
            for (key, value) in data {
                lines.push(Line::from(format!("    {key}: {value}")));
            }
        }
    }
    for (key, value) in &component.attributes {
        if key != "name" && key != "exported" {
            lines.push(Line::from(format!("{key}: {value}")));
        }
    }
    for note in &component.notes {
        lines.push(Line::from(Span::styled(
            note.clone(),
            style(Color::Rgb(255, 164, 120)),
        )));
    }
    lines
}
pub fn detail_search_lines(component: &crate::manifest::Component, width: u16) -> Vec<String> {
    component_detail_lines(component)
        .into_iter()
        .flat_map(|line| {
            wrap_value(
                &line
                    .spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>(),
                width,
            )
        })
        .collect()
}
fn component_details(f: &mut Frame, app: &mut App, area: Rect) {
    app.search_regions
        .push((crate::search::Scope::Details, area));
    let block = panel("Component details", app.content.focus == 3);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::ContentFocus(3)));
    let selected = app
        .search
        .as_ref()
        .filter(|s| s.scope == crate::search::Scope::Components && s.submitted)
        .map(|s| {
            s.batch.hits.get(s.selected).and_then(|hit| {
                if let crate::search::Target::Component(index) = hit.target {
                    Some(index)
                } else {
                    None
                }
            })
        })
        .unwrap_or(Some(app.content.row[2]));
    let Some(component) = selected.and_then(|index| app.content.components.get(index)) else {
        return;
    };
    let lines = component_detail_lines(component);
    // Expand wrapped lines before scrolling so offsets stay within available content.
    let wrapped: Vec<_> = lines
        .into_iter()
        .flat_map(|line| {
            let color = line.spans.first().map(|s| s.style).unwrap_or_default();
            let text = line
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>();
            wrap_value(&text, inner.width)
                .into_iter()
                .map(move |s| Line::from(Span::styled(s, color)))
        })
        .collect();
    app.content.row[3] = app.content.row[3].min(wrapped.len().saturating_sub(1));
    f.render_widget(
        Paragraph::new(
            wrapped
                .into_iter()
                .skip(app.content.row[3])
                .collect::<Vec<_>>(),
        ),
        inner,
    );
}
fn permissions_module(f: &mut Frame, app: &mut App, area: Rect) {
    app.search_regions
        .push((crate::search::Scope::Permissions, area));
    let visible = app.content.visible_rows(4);
    let title = if visible.len() == app.content.permissions.len() {
        format!("Permissions ({})", visible.len())
    } else {
        format!(
            "Permissions ({}/{})",
            visible.len(),
            app.content.permissions.len()
        )
    };
    let block = panel(&title, app.content.focus == 4);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::ContentFocus(4)));
    if visible.is_empty() {
        f.render_widget(
            Paragraph::new(app.content.manifest_error.as_deref().unwrap_or(
                if app.content.permissions.is_empty() {
                    "No requested permissions"
                } else {
                    "No matching permissions · f to change filters"
                },
            ))
            .style(style(MUTED)),
            inner,
        );
        return;
    }
    let widths = [
        Constraint::Percentage(32),
        Constraint::Length(11),
        Constraint::Percentage(20),
        Constraint::Min(8),
    ];
    let columns = Layout::horizontal(widths).spacing(1).split(inner);
    let rows: Vec<_> = visible
        .iter()
        .map(|i| {
            let permission = &app.content.permissions[*i];
            let data = [
                permission.permission.clone(),
                permission.status.clone(),
                permission.info.clone(),
                permission.description.clone(),
            ];
            // Full permission names and descriptions remain readable, with selection-aware scrolling.
            let wrapped: Vec<_> = data
                .iter()
                .zip(columns.iter())
                .map(|(v, r)| vec![truncate_status(v, r.width)])
                .collect();
            let height = 1;
            let color = match permission.status.as_str() {
                "normal" => ACCENT,
                "dangerous" => Color::Rgb(255, 112, 112),
                "signature" | "signatureOrSystem" | "internal" => Color::Rgb(255, 192, 112),
                _ => MUTED,
            };
            let cells = wrapped
                .into_iter()
                .enumerate()
                .map(|(index, lines)| {
                    Cell::from(lines.into_iter().map(Line::from).collect::<Vec<_>>())
                        .style(style(if index == 1 { color } else { TEXT }))
                })
                .collect::<Vec<_>>();
            (Row::new(cells).height(height), height)
        })
        .collect();
    let heights: Vec<_> = rows.iter().map(|(_, h)| *h).collect();
    let table = Table::new(rows.into_iter().map(|(r, _)| r), widths)
        .column_spacing(1)
        .header(
            Row::new(app.content.table_orders[1].headers(&[
                "Permission",
                "Status",
                "Info",
                "Description",
            ]))
            .style(style(MUTED)),
        )
        .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
    let mut state =
        TableState::default().with_selected(visible.iter().position(|i| *i == app.content.row[4]));
    f.render_stateful_widget(table, inner, &mut state);
    let mut y = inner.y + 1;
    for (index, height) in heights.iter().enumerate().skip(state.offset()) {
        if y >= inner.bottom() {
            break;
        }
        let height = (*height).min(inner.bottom() - y);
        app.hits.push((
            Rect::new(inner.x, y, inner.width, height),
            Action::StaticRow(4, visible[index]),
        ));
        y += height;
    }
}
fn permission_popup(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(permission) = app.content.permissions.get(app.content.row[4]) else {
        return;
    };
    let width = area.width.min(100);
    let height = area.height.min(18);
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, popup);
    let block = panel("Permission details · esc close", true);
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let text = format!(
        "Permission: {}\nStatus: {}\nProtection level: {}\n\nInfo: {}\n\nDescription: {}",
        permission.permission,
        permission.status,
        permission.protection_level,
        permission.info,
        permission.description
    );
    let lines: Vec<_> = text
        .lines()
        .flat_map(|line| wrap_value(line, inner.width))
        .map(Line::from)
        .collect();
    app.permission_scroll = app.permission_scroll.min(lines.len().saturating_sub(1));
    f.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .skip(app.permission_scroll)
                .collect::<Vec<_>>(),
        ),
        inner,
    );
    app.hits.clear();
    app.hits.push((f.area(), Action::ClosePermission));
}
fn info_modules(f: &mut Frame, app: &mut App, area: Rect) {
    let wanted = info_panel_heights(app, area.width);
    let total = u32::from(wanted[0]) + u32::from(wanted[1]);
    let modules = Layout::vertical([
        Constraint::Ratio(u32::from(wanted[0]), total),
        Constraint::Ratio(u32::from(wanted[1]), total),
    ])
    .split(area);
    let columns = info_columns(area.width.saturating_sub(2));
    let data = crate::item_actions::fields(&app.content);
    for module in 0..2 {
        app.search_regions.push((
            if module == 0 {
                crate::search::Scope::AppInfo
            } else {
                crate::search::Scope::FileInfo
            },
            modules[module],
        ));
        let block = panel(
            if module == 0 {
                "Application Info"
            } else {
                "File Info"
            },
            app.content.focus == module,
        );
        let mut inner = block.inner(modules[module]);
        f.render_widget(block, modules[module]);
        app.hits
            .push((modules[module], Action::ContentFocus(module)));
        {
            let icon_width = columns.icon;
            let icon_area = Rect::new(inner.x, inner.y, icon_width, 7.min(inner.height));
            let icon = if module == 0 {
                &app.content.icon
            } else {
                &app.file_logo
            };
            if let Some(icon) = icon {
                if let Some(picker) = &app.image_picker {
                    if app.item_menu.is_none()
                        && app.project_menu.is_none()
                        && app.browser.is_none()
                        && !app.permission_popup
                        && app.search.as_ref().is_none_or(|search| {
                            search.scope
                                != if module == 0 {
                                    crate::search::Scope::AppInfo
                                } else {
                                    crate::search::Scope::FileInfo
                                }
                        })
                    {
                        let protocol = if module == 0 {
                            &mut app.content.icon_protocol
                        } else {
                            &mut app.file_logo_protocol
                        };
                        if protocol.is_none() {
                            let image = image::DynamicImage::ImageRgba8(icon.clone());
                            *protocol = Some(picker.new_resize_protocol(image));
                        }
                        if let Some(protocol) = protocol {
                            f.render_stateful_widget(
                                ratatui_image::StatefulImage::default().resize(
                                    ratatui_image::Resize::Fit(Some(
                                        image::imageops::FilterType::Lanczos3,
                                    )),
                                ),
                                icon_area,
                                protocol,
                            );
                        }
                    }
                } else {
                    f.render_widget(
                        Paragraph::new("Icon preview requires an image-capable terminal")
                            .style(style(MUTED))
                            .wrap(Wrap { trim: true }),
                        icon_area,
                    );
                }
            } else {
                f.render_widget(
                    Paragraph::new("Icon unavailable").style(style(MUTED)),
                    icon_area,
                );
            }
            inner.x += icon_width + 1;
            inner.width = inner.width.saturating_sub(icon_width + 1);
        }
        let label_width = columns.label;
        let value_width = columns.value;
        let values: Vec<_> = data[module]
            .iter()
            .map(|(_, value)| wrap_value(value, value_width))
            .collect();
        let rows: Vec<_> = data[module]
            .iter()
            .zip(&values)
            .map(|((label, _), values)| {
                let value = values
                    .iter()
                    .map(|s| Line::from(s.clone()).right_aligned())
                    .collect::<Vec<_>>();
                Row::new(vec![
                    Cell::from(format!(" {label}")).style(style(MUTED)),
                    Cell::from(value),
                ])
                .height(values.len() as u16)
            })
            .collect();
        let table = Table::new(rows, [Constraint::Length(label_width), Constraint::Min(1)])
            .column_spacing(1)
            .row_highlight_style(style(ACCENT).bg(SELECTED).add_modifier(Modifier::BOLD));
        let mut state = TableState::default().with_selected(Some(app.content.row[module]));
        f.render_stateful_widget(table, inner, &mut state);
        let mut y = inner.y;
        for (index, value) in values.iter().enumerate().skip(state.offset()) {
            if y >= inner.bottom() {
                break;
            }
            let height = (value.len() as u16).min(inner.bottom() - y);
            app.hits.push((
                Rect::new(inner.x, y, inner.width, height),
                Action::ContentRow(module, index),
            ));
            y += height;
        }
    }
}
fn item_dropdown(f: &mut Frame, app: &mut App, area: Rect) {
    let menu = app.item_menu.as_ref().unwrap();
    let actions = crate::item_actions::available(menu.module, menu.row, &app.content);
    let data = crate::item_actions::fields(&app.content);
    let title = if menu.module == crate::item_actions::DECOMPILER_FILE {
        "Current file"
    } else if menu.module == 4 {
        "Permission"
    } else if menu.module == crate::item_actions::DYNAMIC_SELECTION {
        "Code selection"
    } else if menu.module == 2 || menu.module == crate::item_actions::COMPONENT_DETAILS {
        "Component"
    } else {
        data[menu.module][menu.row].0
    };
    let width = 31.min(area.width);
    let height = actions.len() as u16 + 2;
    let popup = Rect::new(
        menu.x.min(area.right() - width).max(area.x),
        menu.y.min(area.bottom() - height).max(area.y),
        width,
        height,
    );
    f.render_widget(Clear, popup);
    let block = panel(title, true);
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    app.hits.clear();
    app.hits.push((f.area(), Action::DismissProjectMenu));
    app.hits.push((popup, Action::DismissProjectMenu));
    for (index, action) in actions.iter().enumerate() {
        let row = Rect::new(inner.x, inner.y + index as u16, inner.width, 1);
        f.render_widget(
            Paragraph::new(format!(
                " {}",
                if menu.module == 2 && *action == crate::item_actions::ItemAction::CopyComponent {
                    "Copy name"
                } else {
                    action.label()
                }
            ))
            .style(if index == menu.selected {
                style(ACCENT).bg(SELECTED)
            } else {
                style(TEXT).bg(PANEL)
            }),
            row,
        );
        app.hits.push((
            row,
            if menu.module == crate::item_actions::DECOMPILER_FILE {
                Action::ItemRoot(index)
            } else {
                Action::ExecuteItem(index)
            },
        ));
    }
    if let Some(selected) = menu.child {
        let width = 22.min(area.width);
        let height = (crate::item_actions::FILE_AI_ACTIONS.len() as u16 + 2).min(area.height);
        let x = if width <= area.right().saturating_sub(popup.right()) {
            popup.right()
        } else {
            popup.x.saturating_sub(width).max(area.x)
        };
        let y = (inner.y + menu.selected as u16).min(area.bottom().saturating_sub(height));
        let child = Rect::new(x, y, width, height);
        f.render_widget(Clear, child);
        let block = panel("AI", true);
        let inner = block.inner(child);
        f.render_widget(block, child);
        app.hits.push((child, Action::DismissProjectMenu));
        for (index, action) in crate::item_actions::FILE_AI_ACTIONS
            .iter()
            .enumerate()
            .take(inner.height as usize)
        {
            let label = match action {
                crate::item_actions::ItemAction::AnalyzeAi => "Analyze",
                crate::item_actions::ItemAction::Deobfuscate => "Deobfuscate",
                crate::item_actions::ItemAction::AiPoc => "Write PoC",
                _ => action.label(),
            };
            let row = Rect::new(inner.x, inner.y + index as u16, inner.width, 1);
            f.render_widget(
                Paragraph::new(format!(" {label}")).style(if selected == index {
                    style(ACCENT).bg(SELECTED)
                } else {
                    style(TEXT).bg(PANEL)
                }),
                row,
            );
            app.hits.push((row, Action::ExecuteItem(index)));
        }
    }
}

pub(crate) fn navigation_label(label: &str, active: bool) -> String {
    if active {
        format!("[{label}]")
    } else {
        format!(" {label} ")
    }
}
/// Filename-only buffer navigation mirrors the main menu.
fn file_tabs(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 || area.width < 5 {
        return;
    }
    let active = app.content.opened.as_ref().and_then(|path| {
        app.content
            .buffers
            .iter()
            .position(|buffer| app.content.root.join(&buffer.file) == *path)
    });
    let visible = (area.width as usize / 24).max(1);
    let start = active
        .unwrap_or(0)
        .saturating_sub(visible.saturating_sub(1));
    let mut x = area.x;
    for (index, buffer) in app.content.buffers.iter().enumerate().skip(start) {
        let room = 24.min(area.right().saturating_sub(x));
        if room < 7 {
            break;
        }
        let title = buffer
            .file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let title = truncate_status(&title, room.saturating_sub(2));
        let label = navigation_label(&title, active == Some(index));
        let width = UnicodeWidthStr::width(label.as_str()) as u16;
        let rect = Rect::new(x, area.y, width, 1);
        f.render_widget(
            Paragraph::new(label).style(style(if active == Some(index) { ACCENT } else { TEXT })),
            rect,
        );
        app.hits.push((rect, Action::Buffer(index)));
        x += width + 1;
    }
    if app.content.is_preview() && x < area.right() {
        f.render_widget(
            Paragraph::new(" [preview · Enter in files to open]")
                .style(style(MUTED).add_modifier(Modifier::ITALIC)),
            Rect::new(x, area.y, area.right() - x, 1),
        );
    }
}

fn decompiler(f: &mut Frame, app: &mut App, area: Rect) {
    let panes =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Percentage(68)]).split(area);
    // Both panes share a bottom border; buffer navigation sits just above it.
    let preview_search = Rect {
        height: panes[1].height.saturating_sub(2),
        ..panes[1]
    };
    app.search_regions.extend([
        (crate::search::Scope::Files, panes[0]),
        (crate::search::Scope::FileGlobal, panes[0]),
        (crate::search::Scope::Code, preview_search),
        (crate::search::Scope::Global, preview_search),
    ]);
    let block = panel(
        if app.decompile_task.is_some() {
            "Decompiled files · JADX running"
        } else {
            "Decompiled files"
        },
        app.content.focus == 0,
    );
    let inner = block.inner(panes[0]);
    f.render_widget(block, panes[0]);
    app.hits.push((panes[0], Action::ContentFocus(0)));
    let items: Vec<_> = app
        .content
        .nodes
        .iter()
        .map(|(path, depth)| {
            let marker = if path.is_dir() {
                if app.content.expanded.contains(path) {
                    "▾ "
                } else {
                    "▸ "
                }
            } else {
                "  "
            };
            ListItem::new(format!(
                "{}{}{}",
                "  ".repeat((*depth).min(20)),
                marker,
                path.file_name().unwrap_or_default().to_string_lossy()
            ))
            .style(style(if path.is_dir() { ACCENT } else { TEXT }))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(app.content.selected));
    f.render_stateful_widget(
        List::new(items).highlight_style(style(ACCENT).bg(SELECTED)),
        inner,
        &mut state,
    );
    for slot in 0..inner.height as usize {
        let index = state.offset() + slot;
        if index >= app.content.nodes.len() {
            break;
        }
        app.hits.push((
            Rect::new(inner.x, inner.y + slot as u16, inner.width, 1),
            Action::TreeRow(index),
        ));
    }
    let title = app
        .content
        .opened
        .as_ref()
        .and_then(|p| p.strip_prefix(&app.content.root).ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "CODE · select a file and press enter".into());
    let block = panel(&title, app.content.focus == 1);
    let inside = block.inner(panes[1]);
    f.render_widget(block, panes[1]);
    app.hits.push((panes[1], Action::ContentFocus(1)));
    let note = app
        .content
        .annotations
        .items
        .iter()
        .rev()
        .find(|a| {
            a.active
                && a.start <= app.content.cursor
                && app.content.cursor < a.end
                && !a.description.is_empty()
        })
        .map(|a| (a.id, a.category, a.description.clone()));
    let note_height = if let Some((id, _, description)) = &note {
        app.content.note.prepare(
            app.content.opened.as_deref().unwrap_or(&app.content.root),
            *id,
            description,
            inside.width.saturating_sub(2),
        );
        app.content.note.height(inside.height)
    } else {
        0
    };
    let rows = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(note_height),
        Constraint::Length(1),
    ])
    .split(inside);
    if let Some((_, category, _)) = note {
        let note = &mut app.content.note;
        note.area = rows[1];
        note.clamp();
        let visible = rows[1].height.saturating_sub(2) as usize;
        let title = if note.lines.len() > visible {
            format!(
                "{} · {}–{}/{} · scroll / Alt+PgUp/PgDn",
                category.label(),
                note.scroll + 1,
                (note.scroll + visible).min(note.lines.len()),
                note.lines.len()
            )
        } else {
            category.label().to_owned()
        };
        f.render_widget(
            Paragraph::new(
                note.lines
                    .iter()
                    .skip(note.scroll)
                    .take(visible)
                    .cloned()
                    .map(Line::from)
                    .collect::<Vec<_>>(),
            )
            .style(style(TEXT))
            .block(panel(&title, false)),
            rows[1],
        );
    }
    let inner = rows[0];
    file_tabs(f, app, rows[2]);
    app.code_area = inner;
    app.content.viewport_height = inner.height as usize;
    app.content.viewport_width = inner.width.saturating_sub(8).max(1) as usize;
    if app.content.preview_image.is_some() {
        image_preview(f, app, inner);
        return;
    }
    let active = app.content.focus == 1
        && !app.modal_search()
        && !app.logcat.focused
        && app.menu.is_none()
        && app.project_menu.is_none()
        && app.browser.is_none();
    if active || app.browser_search() {
        app.content.ensure_cursor_visible();
    }
    let selection = if app.content.anchor.is_some() {
        app.content.selection()
    } else {
        None
    };
    let definition = app.definition_range();
    let lines: Vec<_> = app
        .content
        .highlighted
        .iter()
        .enumerate()
        .skip(app.content.scroll)
        .take(inner.height as usize)
        .map(|(index, line)| {
            let category = app
                .content
                .annotations
                .items
                .iter()
                .rev()
                .find(|a| {
                    a.active
                        && a.start.line <= index
                        && (a.end.line > index || (a.end.line == index && a.end.column > 0))
                })
                .map(|a| a.category);
            let marker = if active && app.content.cursor.line == index {
                "›"
            } else if category.is_some() {
                "●"
            } else {
                " "
            };
            let mut spans = vec![Span::styled(
                format!("{marker}{:>4} │ ", index + 1),
                style(category.map(|c| c.color()).unwrap_or(
                    if active && app.content.cursor.line == index {
                        ACCENT
                    } else {
                        MUTED
                    },
                )),
            )];
            let painted =
                crate::annotations::paint(line, index, &app.content.annotations, selection);
            let line = if matches!(
                app.last_scope,
                Some(
                    crate::search::Scope::Code
                        | crate::search::Scope::Global
                        | crate::search::Scope::FileGlobal
                )
            ) && !app.last_query.is_empty()
            {
                crate::highlight::mark(&painted, &app.last_query)
            } else {
                painted
            };
            let line = if let Some((start, end, resolved)) =
                definition.filter(|(start, _, _)| start.line == index)
            {
                crate::highlight::range(
                    &line,
                    start.column,
                    end.column,
                    style(if resolved { ACCENT } else { MUTED }).add_modifier(Modifier::UNDERLINED),
                )
            } else {
                line
            };
            spans.extend(crate::highlight::clip(&line, app.content.column));
            Line::from(spans)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
    if active
        && app.code_menu.is_none()
        && app.annotation_draft.is_none()
        && app.content.annotation_popup.is_none()
        && inner.width > 8
        && inner.height > 0
        && let Some(text) = app.content.code.get(app.content.cursor.line)
    {
        let column = UnicodeWidthStr::width(
            text.chars()
                .take(app.content.cursor.column)
                .collect::<String>()
                .as_str(),
        )
        .saturating_sub(app.content.column);
        if !app.ai.focused {
            f.set_cursor_position((
                inner.x + 8 + (column as u16).min(inner.width.saturating_sub(9)),
                inner.y
                    + app
                        .content
                        .cursor
                        .line
                        .saturating_sub(app.content.scroll)
                        .min(inner.height.saturating_sub(1) as usize) as u16,
            ));
        }
    }
    if app.content.annotation_popup.is_some() {
        annotation_popup(f, app, panes[1]);
    }
}
fn project_dropdown(f: &mut Frame, app: &mut App, area: Rect, title: Rect) {
    let recent = app.recent_projects();
    let width = area.width.min(48);
    let height = (recent.len().max(1) as u16 + 5).min(area.height.saturating_sub(1));
    let popup = Rect::new(area.right() - width, title.y + 1, width, height);
    f.render_widget(Clear, popup);
    let block = panel("PROJECTS", true);
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    app.hits.clear();
    // Clicks outside the popup dismiss it without activating the page underneath.
    app.hits.push((f.area(), Action::DismissProjectMenu));
    app.hits.push((popup, Action::ProjectMenu));
    app.hits.push((title, Action::ProjectMenu));
    let selected = app.project_menu.unwrap();
    let list_item = |f: &mut Frame, app: &mut App, row: Rect, label: String, index, action| {
        f.render_widget(
            Paragraph::new(label).style(if index == selected {
                style(ACCENT).bg(SELECTED)
            } else {
                style(TEXT).bg(PANEL)
            }),
            row,
        );
        app.hits.push((row, action));
    };
    list_item(
        f,
        app,
        Rect::new(inner.x, inner.y, inner.width, 1),
        "  All projects".into(),
        0,
        Action::Back,
    );
    f.render_widget(
        Paragraph::new("  RECENT PROJECTS").style(style(MUTED)),
        Rect::new(inner.x, inner.y + 2, inner.width, 1),
    );
    if recent.is_empty() {
        f.render_widget(
            Paragraph::new("  No other recent projects").style(style(MUTED)),
            Rect::new(inner.x, inner.y + 3, inner.width, 1),
        );
    }
    for (slot, index) in recent.iter().enumerate() {
        let y = inner.y + 3 + slot as u16;
        if y >= inner.bottom() {
            break;
        }
        let project = &app.projects[*index];
        list_item(
            f,
            app,
            Rect::new(inner.x, y, inner.width, 1),
            format!("  {}", project.name),
            slot + 1,
            Action::Open(*index),
        );
    }
}

fn browser(f: &mut Frame, app: &mut App, area: Rect) {
    app.hits.clear(); // The modal owns all pointer input.
    let popup = area.inner(Margin::new(if area.width > 100 { 10 } else { 2 }, 2));
    app.search_regions
        .push((crate::search::Scope::Picker, popup));
    f.render_widget(Clear, popup);
    let block = panel("ADD APPLICATIONS", true);
    let inner = block.inner(popup).inner(Margin::new(1, 0));
    f.render_widget(block, popup);
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let browser = app.browser.as_ref().unwrap();
    input(
        f,
        rows[0],
        "PATH · g to edit folder or APK path",
        &browser.path,
        browser.editing && !app.ai.focused,
    );
    app.hits.push((rows[0], Action::BrowserPath));
    f.render_widget(
        Paragraph::new("  SPACE multi-select   ENTER open/add   ← parent").style(style(MUTED)),
        rows[1],
    );
    let items: Vec<_> = browser
        .entries
        .iter()
        .map(|p| {
            let parent = browser.directory.parent().is_some_and(|parent| parent == p);
            let name = if parent {
                "..".to_string()
            } else {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()
            };
            let prefix = if p.is_dir() {
                "  / "
            } else if browser.chosen.contains(p) {
                "[✓] "
            } else {
                "[ ] "
            };
            ListItem::new(format!(
                " {prefix}{name}{}",
                if p.is_dir() && !parent { "/" } else { "" }
            ))
            .style(style(if p.is_dir() { ACCENT } else { TEXT }))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(browser.selected));
    f.render_stateful_widget(
        List::new(items)
            .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD)),
        rows[2],
        &mut state,
    );
    for slot in 0..rows[2].height as usize {
        let index = state.offset() + slot;
        if index >= browser.entries.len() {
            break;
        }
        app.hits.push((
            Rect::new(rows[2].x, rows[2].y + slot as u16, rows[2].width, 1),
            Action::BrowserRow(index),
        ));
    }
    let count = browser.chosen.len();
    button(
        f,
        app,
        rows[3],
        &format!(
            "Add {count} selected APK{}  [a]",
            if count == 1 { "" } else { "s" }
        ),
        true,
        Action::BrowserAccept,
    );
    f.render_widget(
        Paragraph::new("esc cancel   g edit path   / search   a confirm selection")
            .centered()
            .style(style(MUTED)),
        rows[4],
    );
}
pub(crate) fn unfiltered_hits(
    app: &App,
    scope: crate::search::Scope,
    context_width: u16,
) -> Vec<crate::search::Hit> {
    use crate::search::{self, Scope, Target};
    match scope {
        Scope::Components => app
            .content
            .components
            .iter()
            .enumerate()
            .filter(|(_, c)| app.content.table_filters.component(c))
            .map(|(i, c)| search::hit(c.name.clone(), String::new(), Target::Component(i)))
            .collect(),
        Scope::Permissions => app
            .content
            .permissions
            .iter()
            .enumerate()
            .filter(|(_, p)| app.content.table_filters.permission(p))
            .map(|(i, p)| search::hit(p.permission.clone(), String::new(), Target::Permission(i)))
            .collect(),
        Scope::AppInfo | Scope::FileInfo => {
            let module = usize::from(scope == Scope::FileInfo);
            crate::item_actions::fields(&app.content)[module]
                .iter()
                .enumerate()
                .map(|(i, (label, value))| {
                    search::hit((*label).into(), value.clone(), Target::Field(module, i))
                })
                .collect()
        }
        Scope::Projects => app
            .projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                search::hit(
                    p.name.clone(),
                    p.path.display().to_string(),
                    Target::Project(i),
                )
            })
            .collect(),
        Scope::Picker => app
            .browser
            .as_ref()
            .map(|browser| {
                browser
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        search::hit(
                            p.file_name().unwrap_or_default().to_string_lossy().into(),
                            String::new(),
                            Target::Picker(i),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        Scope::Memory => app
            .memory
            .matches
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                search::hit(
                    format!("{} · {}", hit.address, hit.encoding),
                    hit.context.clone(),
                    Target::Memory(index),
                )
            })
            .collect(),
        Scope::DeviceFiles => app
            .device
            .nodes
            .iter()
            .map(|(e, depth)| {
                search::hit(
                    format!(
                        "{}{}{}",
                        "  ".repeat((*depth).min(20)),
                        if e.kind == crate::device::Kind::Directory {
                            "/ "
                        } else {
                            ""
                        },
                        e.name
                    ),
                    String::new(),
                    Target::Device(e.path.clone(), e.kind, None, 0),
                )
            })
            .collect(),
        Scope::Files => app
            .content
            .nodes
            .iter()
            .map(|(p, depth)| {
                search::hit(
                    format!(
                        "{}{}{}",
                        "  ".repeat((*depth).min(20)),
                        if p.is_dir() { "/ " } else { "" },
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    String::new(),
                    Target::File(p.clone(), None, 0),
                )
            })
            .collect(),
        Scope::Details => app
            .content
            .components
            .get(app.content.row[2])
            .map(|c| {
                detail_search_lines(c, context_width)
                    .into_iter()
                    .enumerate()
                    .map(|(i, line)| search::hit(line, String::new(), Target::Detail(i)))
                    .collect()
            })
            .unwrap_or_default(),
        _ => vec![],
    }
}
pub(crate) fn search_input_row(
    f: &mut Frame,
    area: Rect,
    input: &crate::input::Input,
    marker: &str,
    cursor: bool,
) {
    if area.width < 3 || area.height == 0 {
        return;
    }
    f.render_widget(Block::default().style(Style::default().bg(SELECTED)), area);
    f.render_widget(
        Paragraph::new(marker).style(style(ACCENT)),
        Rect::new(area.x, area.y, 2, 1),
    );
    let available = area.width.saturating_sub(3) as usize;
    let prefix = &input.value[..input.cursor];
    let mut start = 0;
    while UnicodeWidthStr::width(&prefix[start..]) > available {
        start += prefix[start..].chars().next().unwrap().len_utf8();
    }
    f.render_widget(
        Paragraph::new(&input.value[start..]).style(style(TEXT)),
        Rect::new(area.x + 2, area.y, area.width - 2, 1),
    );
    if cursor {
        f.set_cursor_position((
            area.x + 2 + UnicodeWidthStr::width(&prefix[start..]) as u16,
            area.y,
        ));
    }
}
fn compact_search_input(f: &mut Frame, area: Rect, search: &crate::search::Search, cursor: bool) {
    search_input_row(
        f,
        area,
        &search.input,
        if matches!(
            search.scope,
            crate::search::Scope::Global
                | crate::search::Scope::FileGlobal
                | crate::search::Scope::DeviceGlobal
        ) {
            "? "
        } else {
            "/ "
        },
        search.editing && cursor,
    );
}

fn inline_search(f: &mut Frame, app: &mut App, area: Rect) {
    use crate::search::{Scope, Target};
    let Some(search) = &app.search else {
        return;
    };
    let Some((_, region)) = app
        .search_regions
        .iter()
        .find(|(scope, _)| *scope == search.scope)
    else {
        return;
    };
    let region = *region;
    let title = search.scope.title();
    let hits = if search.submitted {
        search.batch.hits.clone()
    } else {
        unfiltered_hits(app, search.scope, search.context_width)
    };
    f.render_widget(Clear, region);
    let browser_search = search.scope == Scope::FileGlobal;
    let focused = !browser_search || app.content.focus == 0;
    let block = panel(title, focused);
    let inner = block.inner(region);
    f.render_widget(block, region);
    let input_area = Rect::new(inner.x, inner.y, inner.width, 1);
    let results = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1),
    );
    compact_search_input(f, input_area, search, !app.ai.focused && focused);
    if browser_search {
        app.hits.retain(|(rect, _)| !region.intersects(*rect));
        app.hits.push((region, Action::ContentFocus(0)));
    } else {
        app.hits.clear();
        app.hits.push((area, Action::CloseSearch));
    }
    app.hits.push((region, Action::SearchStay));
    app.hits.push((input_area, Action::SearchEdit));
    if matches!(
        search.scope,
        Scope::Code | Scope::DynamicCode | Scope::DeviceCode
    ) {
        let (scroll, column) = search
            .batch
            .hits
            .get(search.selected)
            .and_then(|hit| match &hit.target {
                Target::File(_, Some(line), column)
                | Target::Device(_, _, Some(line), column)
                | Target::Dynamic { line, column, .. } => Some((*line, column.saturating_sub(8))),
                _ => None,
            })
            .unwrap_or(if search.scope == Scope::DynamicCode {
                (app.dynamic.scroll, app.dynamic.horizontal)
            } else if search.scope == Scope::DeviceCode {
                (app.device.scroll, app.device.column)
            } else {
                (app.content.scroll, app.content.column)
            });
        let highlighted = if search.scope == Scope::DynamicCode {
            &app.dynamic.highlighted
        } else if search.scope == Scope::DeviceCode {
            &app.device.preview.highlighted
        } else {
            &app.content.highlighted
        };
        let lines = highlighted
            .iter()
            .enumerate()
            .skip(scroll)
            .take(results.height as usize)
            .map(|(i, line)| {
                let annotated;
                let line = if search.scope == Scope::Code {
                    annotated = crate::annotations::paint(line, i, &app.content.annotations, None);
                    &annotated
                } else {
                    line
                };
                let marked = crate::highlight::mark(line, &search.input.value);
                let mut spans = vec![Span::styled(format!("{:>5} │ ", i + 1), style(MUTED))];
                spans.extend(crate::highlight::clip(&marked, column));
                Line::from(spans)
            })
            .collect::<Vec<_>>();
        f.render_widget(Paragraph::new(lines), results);
        return;
    }
    if hits.is_empty() {
        f.render_widget(
            Paragraph::new(if search.running {
                "Searching…"
            } else if search.submitted {
                "No matches"
            } else {
                "Enter a query"
            })
            .style(style(MUTED)),
            results,
        );
        return;
    }
    let mut row_heights = vec![];
    let mut table_rows = vec![];
    let mut widths = vec![];
    let mut headers = vec![];
    match search.scope {
        Scope::Components => {
            widths = vec![
                Constraint::Length(8),
                Constraint::Min(1),
                Constraint::Length(8),
            ];
            headers = app.content.table_orders[0].headers(&["Type", "Name", "Exported"]);
            let columns = Layout::horizontal(widths.clone()).spacing(1).split(results);
            for hit in &hits {
                if let Target::Component(index) = hit.target {
                    let component = &app.content.components[index];
                    let name = wrap_value(&component.name, columns[1].width);
                    let height = name.len() as u16;
                    table_rows.push(
                        Row::new(vec![
                            Cell::from(component.kind.clone())
                                .style(style(component_type_color(&component.kind))),
                            Cell::from(name.into_iter().map(Line::from).collect::<Vec<_>>()),
                            Cell::from(component.exported.clone())
                                .style(style(component_exported_color(&component.exported))),
                        ])
                        .height(height),
                    );
                    row_heights.push(height);
                }
            }
        }
        Scope::Permissions => {
            widths = vec![
                Constraint::Percentage(32),
                Constraint::Length(11),
                Constraint::Percentage(20),
                Constraint::Min(8),
            ];
            headers = app.content.table_orders[1].headers(&[
                "Permission",
                "Status",
                "Info",
                "Description",
            ]);
            let columns = Layout::horizontal(widths.clone()).spacing(1).split(results);
            for hit in &hits {
                if let Target::Permission(index) = hit.target {
                    let p = &app.content.permissions[index];
                    let color = match p.status.as_str() {
                        "normal" => ACCENT,
                        "dangerous" => Color::Rgb(255, 112, 112),
                        "signature" | "signatureOrSystem" | "internal" => Color::Rgb(255, 192, 112),
                        _ => MUTED,
                    };
                    table_rows.push(Row::new(vec![
                        Cell::from(truncate_status(&p.permission, columns[0].width)),
                        Cell::from(p.status.clone()).style(style(color)),
                        Cell::from(truncate_status(&p.info, columns[2].width)),
                        Cell::from(truncate_status(&p.description, columns[3].width)),
                    ]));
                    row_heights.push(1);
                }
            }
        }
        Scope::AppInfo | Scope::FileInfo => {
            widths = vec![Constraint::Length(10), Constraint::Min(1)];
            let values = crate::item_actions::fields(&app.content);
            for hit in &hits {
                if let Target::Field(module, index) = hit.target {
                    let (label, value) = &values[module][index];
                    let lines = wrap_value(value, results.width.saturating_sub(11));
                    let height = lines.len() as u16;
                    table_rows.push(
                        Row::new(vec![
                            Cell::from((*label).to_owned()).style(style(MUTED)),
                            Cell::from(
                                lines
                                    .into_iter()
                                    .map(|s| Line::from(s).right_aligned())
                                    .collect::<Vec<_>>(),
                            ),
                        ])
                        .height(height),
                    );
                    row_heights.push(height);
                }
            }
        }
        _ => {}
    }
    if !widths.is_empty() {
        let table = Table::new(table_rows, widths)
            .column_spacing(1)
            .row_highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
        let table = if headers.is_empty() {
            table
        } else {
            table.header(Row::new(headers.clone()).style(style(MUTED)))
        };
        let mut state = TableState::default().with_selected(Some(search.selected));
        f.render_stateful_widget(table, results, &mut state);
        let mut y = results.y + u16::from(!headers.is_empty());
        for (index, height) in row_heights.iter().enumerate().skip(state.offset()) {
            if y >= results.bottom() {
                break;
            }
            let height = (*height).min(results.bottom() - y);
            if search.submitted {
                app.hits.push((
                    Rect::new(results.x, y, results.width, height),
                    Action::SearchResult(index),
                ));
            }
            y += height;
        }
    } else {
        let two_lines = matches!(
            search.scope,
            Scope::Global
                | Scope::FileGlobal
                | Scope::DeviceGlobal
                | Scope::Projects
                | Scope::Memory
        );
        let items = hits
            .iter()
            .map(|hit| {
                let mut lines = vec![Line::from(Span::styled(
                    hit.label.clone(),
                    style(hit.annotation.map(|c| c.color()).unwrap_or(ACCENT)),
                ))];
                if two_lines {
                    lines.push(Line::from(hit.preview.clone()));
                }
                let item = ListItem::new(lines);
                if let Some(category) = hit.annotation {
                    item.style(Style::default().bg(category.background()))
                } else {
                    item
                }
            })
            .collect::<Vec<_>>();
        let mut state = ListState::default().with_selected(Some(search.selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD)),
            results,
            &mut state,
        );
        let height = if two_lines { 2 } else { 1 };
        for slot in 0..results.height as usize / height {
            let index = state.offset() + slot;
            if index >= hits.len() {
                break;
            }
            if search.submitted {
                app.hits.push((
                    Rect::new(
                        results.x,
                        results.y + (slot * height) as u16,
                        results.width,
                        height as u16,
                    ),
                    Action::SearchResult(index),
                ));
            }
        }
    }
}
fn log_level_color(level: char) -> Color {
    match level {
        'D' => Color::Rgb(110, 184, 255),
        'I' => Color::Rgb(112, 224, 157),
        'W' => Color::Rgb(255, 197, 110),
        'E' | 'F' | 'A' => Color::Rgb(255, 115, 130),
        _ => MUTED,
    }
}
fn logcat_drawer(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 4 {
        return;
    }
    let title = format!(
        "Logcat · {}/{}{}",
        app.logcat.filtered.len(),
        app.logcat.entries.len(),
        if app.logcat.paused {
            " · PAUSED"
        } else if app.logcat.follow {
            " · follow"
        } else {
            ""
        }
    );
    let block = panel(&title, app.logcat.focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::LogFocus));
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let controls = Layout::horizontal([
        Constraint::Min(10),
        Constraint::Length(10),
        Constraint::Length(7),
        Constraint::Length(6),
        Constraint::Length(7),
        Constraint::Length(3),
        Constraint::Length(3),
    ])
    .spacing(1)
    .split(rows[0]);
    let query = if app.logcat.input.value.is_empty() && !app.logcat.editing {
        "/ tag: pid: package: msg: -tag: ~regex".to_owned()
    } else {
        format!("/ {}", app.logcat.input.value)
    };
    let cursor_width =
        UnicodeWidthStr::width(&app.logcat.input.value[..app.logcat.input.cursor]) as u16;
    let shift = if app.logcat.editing {
        (cursor_width + 2).saturating_sub(controls[0].width.saturating_sub(1))
    } else {
        0
    };
    f.render_widget(
        Paragraph::new(query)
            .scroll((0, shift))
            .style(style(if app.logcat.editing { ACCENT } else { TEXT }).bg(SELECTED)),
        controls[0],
    );
    app.hits.push((controls[0], Action::LogEdit));
    if app.logcat.focused && app.logcat.editing && !app.ai.focused {
        f.set_cursor_position((
            controls[0].x
                + (cursor_width + 2)
                    .saturating_sub(shift)
                    .min(controls[0].width.saturating_sub(1)),
            controls[0].y,
        ));
    }
    for (i, label, active, action) in [
        (
            1,
            format!("{} ▾", crate::logcat::LEVELS[app.logcat.level]),
            app.logcat.level_menu.is_some(),
            Action::LogLevelMenu,
        ),
        (
            2,
            if app.logcat.paused { "Resume" } else { "Pause" }.into(),
            app.logcat.paused,
            Action::LogPause,
        ),
        (3, "Clear".into(), false, Action::LogClear),
        (4, "Follow".into(), app.logcat.follow, Action::LogFollow),
        (5, "↻".into(), false, Action::LogRestart),
        (6, "×".into(), false, Action::LogToggle),
    ] {
        f.render_widget(
            Paragraph::new(label)
                .style(style(if active { ACCENT } else { MUTED }).bg(if active {
                    SELECTED
                } else {
                    BG
                }))
                .centered(),
            controls[i],
        );
        app.hits.push((controls[i], action));
    }
    let height = rows[1].height as usize;
    let selected = app.logcat.selected;
    let start = if app.logcat.follow {
        app.logcat.filtered.len().saturating_sub(height)
    } else {
        selected
            .saturating_sub(height / 2)
            .min(app.logcat.filtered.len().saturating_sub(height))
    };
    let lines = app
        .logcat
        .filtered
        .iter()
        .enumerate()
        .skip(start)
        .take(height)
        .filter_map(|(position, index)| {
            let e = app.logcat.entries.get(*index)?;
            let process = app.logcat.process(e);
            let line = Line::from(vec![
                Span::styled(
                    format!("{} {:>5}-{:>5} ", e.time, e.pid, e.tid),
                    style(MUTED),
                ),
                Span::styled(
                    format!("{}/{}", e.level, e.tag),
                    style(log_level_color(e.level)),
                ),
                Span::styled(
                    if !process.is_empty() {
                        format!(" [{process}] ")
                    } else {
                        " ".into()
                    },
                    style(MUTED),
                ),
                Span::styled(
                    e.message.clone(),
                    style(if matches!(e.level, 'E' | 'F' | 'A' | 'W') {
                        log_level_color(e.level)
                    } else {
                        TEXT
                    }),
                ),
            ]);
            let mut clipped = Line::from(crate::highlight::clip(&line, app.logcat.column));
            if app.logcat.focused && position == selected {
                clipped = clipped.style(Style::default().bg(SELECTED));
            }
            Some(clipped)
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        f.render_widget(
            Paragraph::new(if app.logcat.entries.is_empty() {
                "Waiting for device logs… · r reconnect"
            } else {
                "No logs match the current filter"
            })
            .style(style(MUTED)),
            rows[1],
        );
    } else {
        f.render_widget(Paragraph::new(lines), rows[1]);
    }
    for y in 0..height.min(app.logcat.filtered.len().saturating_sub(start)) {
        app.hits.push((
            Rect::new(rows[1].x, rows[1].y + y as u16, rows[1].width, 1),
            Action::LogRow(start + y),
        ));
    }
    let lost = app
        .logcat
        .dropped
        .load(std::sync::atomic::Ordering::Relaxed);
    let status = app.logcat.filter_error.clone().unwrap_or_else(|| {
        format!(
            "{} · {} buffered / 50000 · {} evicted · {lost} dropped",
            app.logcat.status,
            app.logcat.entries.len(),
            app.logcat.evicted
        )
    });
    f.render_widget(
        Paragraph::new(truncate_status(&status, rows[2].width)).style(style(
            if app.logcat.filter_error.is_some() {
                Color::Rgb(255, 115, 130)
            } else {
                MUTED
            },
        )),
        rows[2],
    );
    if let Some(selected) = app.logcat.level_menu {
        let popup = Rect::new(
            controls[1].x.min(area.right().saturating_sub(14)),
            (controls[1].y + 1).min(area.bottom().saturating_sub(8)),
            14,
            8.min(area.height),
        );
        f.render_widget(Clear, popup);
        let block = panel("Level", true);
        let inside = block.inner(popup);
        f.render_widget(block, popup);
        for (i, level) in crate::logcat::LEVELS
            .iter()
            .enumerate()
            .take(inside.height as usize)
        {
            let rect = Rect::new(inside.x, inside.y + i as u16, inside.width, 1);
            f.render_widget(
                Paragraph::new(format!(" {level}")).style(
                    style(if i == selected { ACCENT } else { TEXT }).bg(if i == selected {
                        SELECTED
                    } else {
                        BG
                    }),
                ),
                rect,
            );
            app.hits.push((rect, Action::LogLevel(i)));
        }
    }
}
fn install_progress(f: &mut Frame, app: &mut App, area: Rect) {
    let cols = Layout::horizontal([Constraint::Min(1), Constraint::Length(10)]).split(area);
    let finalizing = app.install.stage.starts_with("Finalizing");
    let ratio = if app.install.total > 0 {
        app.install.sent as f64 / app.install.total as f64
    } else {
        0.0
    };
    let label = if app.install.total > 0 && !finalizing {
        format!(
            "{} · {:.1}% ({:.1}/{:.1} MiB)",
            app.install.stage,
            ratio * 100.0,
            app.install.sent as f64 / 1048576.0,
            app.install.total as f64 / 1048576.0
        )
    } else {
        format!(
            "{} {}",
            app.install.stage,
            ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][app
                .install
                .started
                .map(|t| t.elapsed().as_millis() / 100)
                .unwrap_or(0)
                as usize
                % 10]
        )
    };
    f.render_widget(
        ratatui::widgets::Gauge::default()
            .ratio(ratio.clamp(0.0, 1.0))
            .label(label)
            .gauge_style(style(ACCENT).bg(SELECTED)),
        cols[0],
    );
    f.render_widget(
        Paragraph::new(" Cancel ")
            .style(style(ACCENT).bg(SELECTED))
            .centered(),
        cols[1],
    );
    app.hits.push((cols[1], Action::InstallCancel));
}

fn annotation_popup(f: &mut Frame, app: &mut App, area: Rect) {
    use crate::annotations::Popup;
    let Some(Popup::List(selected)) = app.content.annotation_popup else {
        return;
    };
    let count = app.content.annotations.items.len();
    let description = app
        .content
        .annotations
        .items
        .get(selected)
        .map(|a| a.description.clone())
        .unwrap_or_default();
    let width = area.width.saturating_sub(2).min(60);
    let height = (count.max(1) as u16
        + 2
        + if description.is_empty() { 0 } else { 3 }
        + u16::from(count > 0))
    .min(area.height);
    let rect = Rect::new(
        area.x + area.width.saturating_sub(width),
        (app.code_area.y
            + app
                .content
                .cursor
                .line
                .saturating_sub(app.content.scroll)
                .min(area.height as usize) as u16
            + 1)
        .min(area.bottom().saturating_sub(height)),
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = panel("Annotations", true);
    let inside = block.inner(rect);
    f.render_widget(block, rect);
    let rows = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(if description.is_empty() { 0 } else { 3 }),
        Constraint::Length(u16::from(count > 0)),
    ])
    .split(inside);
    app.hits.push((f.area(), Action::AnnotationDismiss));
    app.hits.push((rect, Action::AnnotationDismiss));
    if !description.is_empty() {
        f.render_widget(
            Paragraph::new(description)
                .wrap(Wrap { trim: false })
                .style(style(TEXT)),
            rows[1],
        );
    }
    if count > 0 {
        f.render_widget(
            Paragraph::new(" p  Write PoC with AI").style(style(ACCENT)),
            rows[2],
        );
        app.hits.push((rows[2], Action::AnnotationPoc(selected)));
    }
    let items: Vec<_> = app
        .content
        .annotations
        .items
        .iter()
        .map(|a| {
            ListItem::new(format!(
                " ● {} · L{}:{}–{}:{}{}",
                a.category.label(),
                a.start.line + 1,
                a.start.column + 1,
                a.end.line + 1,
                a.end.column + 1,
                if !a.active {
                    " [STALE]"
                } else if a.relocated {
                    " [moved]"
                } else {
                    ""
                }
            ))
            .style(style(if a.active { a.category.color() } else { MUTED }))
        })
        .collect();
    if items.is_empty() {
        f.render_widget(
            Paragraph::new(
                app.content
                    .annotations
                    .error
                    .as_deref()
                    .unwrap_or("No annotations in this file"),
            )
            .style(style(MUTED)),
            rows[0],
        );
        return;
    }
    let mut state = ListState::default().with_selected(Some(selected));
    f.render_stateful_widget(
        List::new(items)
            .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD)),
        rows[0],
        &mut state,
    );
    for slot in 0..rows[0].height as usize {
        let index = state.offset() + slot;
        if index >= count {
            break;
        }
        app.hits.push((
            Rect::new(rows[0].x, rows[0].y + slot as u16, rows[0].width, 1),
            Action::AnnotationJump(index),
        ));
    }
}
fn annotation_description(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(draft) = &app.annotation_draft else {
        return;
    };
    let width = area.width.min(72);
    let height = 8.min(area.height);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let title = format!("{} · description", draft.category.label());
    let block = panel(&title, true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(format!(
            "L{}:{}–{}:{} · Enter saves, Esc cancels",
            draft.start.line + 1,
            draft.start.column + 1,
            draft.end.line + 1,
            draft.end.column + 1
        ))
        .style(style(MUTED)),
        rows[0],
    );
    let text = if draft.input.value.is_empty() {
        "Describe what this code does…"
    } else {
        &draft.input.value
    };
    f.render_widget(
        Paragraph::new(text)
            .style(
                style(if draft.input.value.is_empty() {
                    MUTED
                } else {
                    TEXT
                })
                .bg(SELECTED),
            )
            .wrap(Wrap { trim: false }),
        rows[1],
    );
    f.render_widget(
        Paragraph::new(" Save description ")
            .style(style(draft.category.color()).bg(SELECTED))
            .centered(),
        rows[2],
    );
    app.hits.push((f.area(), Action::SearchStay));
    app.hits.push((rows[2], Action::AnnotationSave));
    let before = &draft.input.value[..draft.input.cursor];
    let width = rows[1].width.max(1) as usize;
    let cells = UnicodeWidthStr::width(before);
    if !app.ai.focused {
        f.set_cursor_position((
            rows[1].x + (cells % width) as u16,
            rows[1].y + (cells / width).min(rows[1].height.saturating_sub(1) as usize) as u16,
        ));
    }
}

fn image_preview(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(image) = &app.content.preview_image else {
        return;
    };
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    f.render_widget(
        Paragraph::new(format!("{} × {} pixels", image.width(), image.height()))
            .style(style(MUTED)),
        rows[0],
    );
    if let Some(picker) = &mut app.image_picker {
        if app.content.preview_image_protocol.is_none() {
            app.content.preview_image_protocol = Some(picker.new_resize_protocol(image.clone()));
        }
        if let Some(protocol) = &mut app.content.preview_image_protocol {
            f.render_stateful_widget(
                ratatui_image::StatefulImage::default().resize(ratatui_image::Resize::Fit(Some(
                    image::imageops::FilterType::Lanczos3,
                ))),
                rows[1],
                protocol,
            );
        }
    } else {
        f.render_widget(
            Paragraph::new(
                "Image preview requires a terminal with Kitty, Sixel or iTerm2 graphics support.",
            )
            .style(style(MUTED))
            .wrap(Wrap { trim: false }),
            rows[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn annotation_note_expands_and_scrolls_without_moving_code() {
        use crate::annotations::{Annotations, Category, Position};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Notes", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.notes/file.apk".into(),
            size: 0,
            package: "com.notes".into(),
        });
        let root = project.path.join("Android/com.notes/Decompiler");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("Main.java");
        std::fs::write(&file, "class Main {}\n").unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = root.clone();
        app.content.open(file.clone()).unwrap();
        app.content.focus = 1;
        let mut annotations = Annotations::load(&root, &file, &app.content.code);
        let description = "First annotation paragraph.\nSecond annotation paragraph.\n".to_owned()
            + &"Additional details explaining the function.\n".repeat(25)
            + "FINAL SENTENCE";
        annotations
            .apply_description(
                Category::Interesting,
                Position { line: 0, column: 0 },
                Position { line: 0, column: 5 },
                description,
                &app.content.code,
            )
            .unwrap();
        app.content.annotations = annotations;
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let note = app.content.note.area;
        assert!(note.height > 3);
        assert!(app.code_area.height > 3);
        let visible = |terminal: &Terminal<TestBackend>| {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        assert!(visible(&terminal).contains("First annotation paragraph."));
        assert!(visible(&terminal).contains("Second annotation paragraph."));
        let cursor = app.content.cursor;
        app.mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: note.x + 1,
            row: note.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.content.note.scroll, 3);
        assert_eq!(app.content.cursor, cursor);
        for _ in 0..20 {
            app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::ALT));
        }
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        assert!(visible(&terminal).contains("FINAL SENTENCE"));
        assert_eq!(app.content.cursor, cursor);
    }
    #[test]
    fn file_tabs_are_below_preview_and_match_main_navigation() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Tabs", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.tabs/file.apk".into(),
            size: 1,
            package: "com.tabs".into(),
        });
        let root = project.path.join("Android/com.tabs/Decompiler");
        fs::create_dir_all(&root).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = root.clone();
        for i in 0..10 {
            let path = root.join(format!("LongFileName{i}.java"));
            fs::write(&path, "class Example {}\n").unwrap();
            app.content.open(path).unwrap();
        }
        app.key(KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE));
        assert!(
            app.content
                .opened
                .as_ref()
                .unwrap()
                .ends_with("LongFileName8.java")
        );
        for (width, height) in [(64, 23), (120, 35), (160, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let preview = app
                .search_regions
                .iter()
                .find(|(s, _)| *s == crate::search::Scope::Code)
                .unwrap()
                .1;
            let tree = app
                .search_regions
                .iter()
                .find(|(s, _)| *s == crate::search::Scope::Files)
                .unwrap()
                .1;
            let code_panel = app
                .hits
                .iter()
                .find_map(|(rect, action)| {
                    matches!(action, Action::ContentFocus(1)).then_some(*rect)
                })
                .unwrap();
            assert_eq!(
                tree.bottom(),
                code_panel.bottom(),
                "Pane bottom borders must align"
            );
            let tabs: Vec<_> = app
                .hits
                .iter()
                .filter_map(|(rect, action)| {
                    if let Action::Buffer(index) = action {
                        Some((*rect, *index))
                    } else {
                        None
                    }
                })
                .collect();
            assert!(
                tabs.iter().any(|(_, i)| *i == 8),
                "Active tab must stay visible when tabs overflow"
            );
            for (rect, index) in tabs {
                assert_eq!(rect.y, preview.bottom());
                assert_eq!(
                    rect.y + 2,
                    tree.bottom(),
                    "File tabs sit just above the shared bottom border"
                );
                assert!(rect.y >= app.code_area.bottom());
                assert!(rect.right() <= width);
                let cell = &terminal.backend().buffer()[(rect.x, rect.y)];
                assert_eq!(cell.bg, BG, "Tabs share the page background");
                if index == 8 {
                    assert_eq!(cell.symbol(), "[");
                    assert_eq!(cell.fg, ACCENT);
                } else {
                    assert_eq!(cell.fg, TEXT);
                }
                let text: String = (rect.x..rect.right())
                    .map(|x| terminal.backend().buffer()[(x, rect.y)].symbol())
                    .collect();
                assert!(!text.contains('×') && !text.contains(':'));
                if index == 8 {
                    assert!(text.contains("[LongFileName8.java]"));
                }
            }
            let active = app
                .hits
                .iter()
                .find_map(|(r, a)| matches!(a, Action::Buffer(8)).then_some(*r))
                .unwrap();
            assert_eq!(active.height, 1);
            // Search overlays stay above the buffer navigation row.
            app.content.focus = 1;
            app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
            app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
            assert_eq!(
                app.content.buffers.len(),
                10,
                "x in a search field must remain text"
            );
            assert_eq!(app.search.as_ref().unwrap().input.value, "x");
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            for (rect, a) in &app.hits {
                if matches!(a, Action::SearchEdit | Action::SearchResult(_)) {
                    assert!(rect.bottom() <= preview.bottom());
                }
            }
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            if width == 160 {
                app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
                assert_eq!(app.content.buffers.len(), 9);
                while app.content.opened.is_some() {
                    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
                }
                assert!(app.content.buffers.is_empty() && app.content.code.is_empty());
                assert!(app.content.anchor.is_none());
                assert_eq!(app.content.focus, 0);
                assert!(
                    root.join("LongFileName8.java").exists(),
                    "Closing a tab must preserve its source file"
                );
            }
        }
    }
    #[test]
    fn annotations_visual_keyboard_mouse_colors_and_reopen() {
        use crate::annotations::{Category, Position};
        use crossterm::event::{
            KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        };
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Annotations", &store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let root = project.path.join("Android/com.test/Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        let file = root.join("sources/Main.java");
        let source = "public class Main {\n    void vulnerable() {\n        String token = \"中🔎flag\";\n    }\n}\n";
        std::fs::write(&file, source).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = root.clone();
        app.content.focus = 1;
        app.content.open(file.clone()).unwrap();
        let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('V'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('a'));
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Code selection") && text.contains("Highlight"));
        press(&mut app, KeyCode::Right);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        press(&mut app, KeyCode::Char('4'));
        assert!(app.annotation_draft.is_some());
        app.paste("Explains token handling");
        press(&mut app, KeyCode::Enter);
        assert!(app.open_in_vim.is_none());
        assert_eq!(app.content.annotations.items.len(), 1);
        assert_eq!(
            app.content.annotations.items[0].start,
            Position { line: 1, column: 0 }
        );
        assert_eq!(
            app.content.annotations.items[0].end,
            Position { line: 3, column: 0 }
        );
        assert!(app.content.anchor.is_none());
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|c| c.bg == Category::Vulnerability.background())
        );
        app.content.open(file.clone()).unwrap();
        assert_eq!(app.content.annotations.items.len(), 1);
        press(&mut app, KeyCode::Char('A'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.content.cursor.line, 1);
        press(&mut app, KeyCode::Char('d'));
        assert!(app.content.annotations.items.is_empty());
        press(&mut app, KeyCode::Char('u'));
        assert_eq!(app.content.annotations.items.len(), 1);
        // Shift+arrows select characters, including a double-width Unicode character.
        app.content.set_cursor(Position {
            line: 2,
            column: 24,
        });
        press(&mut app, KeyCode::Char('v'));
        press(&mut app, KeyCode::Right);
        assert!(app.content.anchor.is_some());
        press(&mut app, KeyCode::Esc);
        assert!(app.content.anchor.is_none());
        assert!(app.screen == Screen::Workspace);
        // Optional mouse drag selects text; right click keeps that selection and opens the menu.
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let area = app.code_area;
        let event = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.mouse(event(
            MouseEventKind::Down(MouseButton::Left),
            area.x + 8,
            area.y,
        ));
        app.mouse(event(
            MouseEventKind::Drag(MouseButton::Left),
            area.x + 13,
            area.y,
        ));
        app.mouse(event(
            MouseEventKind::Up(MouseButton::Left),
            area.x + 13,
            area.y,
        ));
        assert!(app.content.anchor.is_some());
        app.mouse(event(
            MouseEventKind::Down(MouseButton::Right),
            area.x + 11,
            area.y,
        ));
        assert!(app.code_menu.is_some());
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.content.annotations.items.len(), 2);
        app.content.rebuild();
        assert!(
            app.content
                .nodes
                .iter()
                .all(|(p, _)| !p.starts_with(root.join("Annotations")))
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
        for (width, height) in [(64, 23), (120, 35)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for visible in [false, true] {
                app.logcat.visible = visible;
                app.open_code_menu(crate::code_menu::Target::Decompiler, None);
                terminal.draw(|f| draw(f, &mut app)).unwrap();
                assert!(app.code_menu.is_some());
                assert!(app.code_area.height > 0);
            }
        }
    }
    #[test]
    fn logcat_drawer_project_views_filter_levels_and_install_progress() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        app.current = Some(
            app.store
                .create("Logcat", &app.store.default_root, &[])
                .unwrap(),
        );
        app.logcat.visible = true;
        app.logcat.focused = true;
        app.logcat.entries.push_back(
            crate::logcat::parse("11-20 18:43:47.546 1192 1262 E TestTag: fixture crash").unwrap(),
        );
        app.logcat.apply();
        assert!(app.file_logo.is_some());
        for (width, height) in [(120, 35), (64, 23)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for screen in [Screen::Projects, Screen::Create, Screen::Workspace] {
                app.screen = screen;
                for page in 0..4 {
                    app.page = page;
                    terminal.draw(|f| draw(f, &mut app)).unwrap();
                    let text: String = terminal
                        .backend()
                        .buffer()
                        .content
                        .iter()
                        .map(|c| c.symbol())
                        .collect();
                    if screen == Screen::Workspace {
                        assert!(text.contains("Logcat"));
                        assert!(text.contains("F2 logcat"));
                        assert!(app.logcat_area.bottom() < height);
                    } else {
                        assert_eq!(app.logcat_area.width, 0);
                        assert!(!text.contains("F2 logcat"));
                    }
                }
            }
            app.logcat.level_menu = Some(4);
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            assert!(
                app.hits
                    .iter()
                    .any(|(_, a)| matches!(a, Action::LogLevel(5)))
            );
            app.logcat.level_menu = None;
            app.install.busy = true;
            app.install.total = 4096;
            app.install.sent = 2048;
            app.install.stage = "Sending APK".into();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(text.contains("50.0%"));
            assert!(
                app.hits
                    .iter()
                    .any(|(_, a)| matches!(a, Action::InstallCancel))
            );
            app.install.busy = false;
        }
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        key(&mut app, KeyCode::Char('/'));
        app.paste("msg:crash");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.logcat.filtered.len(), 1);
        assert!(app.search.is_none());
        key(&mut app, KeyCode::Char('l'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.logcat.level, 1);
        app.act(Action::New);
        app.form.name = crate::app::Input::new("draft".into());
        assert!(!app.logcat.visible);
        key(&mut app, KeyCode::F(3));
        assert!(!app.logcat.focused);
        assert_eq!(app.form.name.value, "draft");
        key(&mut app, KeyCode::F(3));
        assert!(!app.logcat.focused);
        key(&mut app, KeyCode::F(2));
        assert!(!app.logcat.visible);
        assert_eq!(app.form.name.value, "draft");
        assert_eq!(
            crate::item_actions::available(1, 0, &app.content),
            vec![
                crate::item_actions::ItemAction::Copy,
                crate::item_actions::ItemAction::Install
            ]
        );
    }
    #[test]
    fn memory_module_is_below_device_panes_and_accepts_literal_input() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Memory", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 3;
        app.content.info.package = "com.test".into();
        let key = |app: &mut App, code| {
            app.key(crossterm::event::KeyEvent::new(
                code,
                crossterm::event::KeyModifiers::NONE,
            ))
        };
        key(&mut app, crossterm::event::KeyCode::Tab);
        key(&mut app, crossterm::event::KeyCode::Tab);
        assert_eq!(app.content.focus, 2);
        key(&mut app, crossterm::event::KeyCode::Char('e'));
        app.paste("qi/?");
        assert!(!app.quit);
        assert!(app.search.is_none());
        assert!(app.memory.input.value.ends_with("qi/?"));
        key(&mut app, crossterm::event::KeyCode::Esc);
        app.memory.matches.push(crate::memory::Match {
            address: "0x1234".into(),
            encoding: "UTF-8".into(),
            protection: "rw-".into(),
            source: "anonymous".into(),
            context: "HTB{synthetic_fixture}".into(),
        });
        for (width, height) in [(120, 35), (64, 23)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let memory = app
                .search_regions
                .iter()
                .find(|(s, _)| *s == crate::search::Scope::Memory)
                .unwrap()
                .1;
            let files = app
                .search_regions
                .iter()
                .find(|(s, _)| *s == crate::search::Scope::DeviceFiles)
                .unwrap()
                .1;
            assert!(memory.y >= files.bottom());
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(text.contains("Memory Scanner"));
            assert!(text.contains("0x1234"));
        }
    }
    #[test]
    fn device_panes_and_inline_preview_search_are_scoped() {
        use crate::{
            device::{Access, Client, Entry, Kind},
            search::Scope,
        };
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Device", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 1,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 3;
        app.content.info.package = "com.test".into();
        app.device.package = "com.test".into();
        let root = "/data/data/com.test".to_owned();
        app.device.client = Some(Client {
            adb: "mock".into(),
            serial: "fixture".into(),
            package: "com.test".into(),
            root: root.clone(),
            access: Access::RunAs,
        });
        app.device.children.insert(
            root.clone(),
            vec![
                Entry {
                    path: format!("{root}/shared_prefs"),
                    name: "shared_prefs".into(),
                    kind: Kind::Directory,
                },
                Entry {
                    path: format!("{root}/prefs.xml"),
                    name: "prefs.xml".into(),
                    kind: Kind::File,
                },
            ],
        );
        app.device.expanded.insert(root.clone());
        app.device.rebuild();
        app.device.preview.path = format!("{root}/prefs.xml");
        app.device.preview.code = vec![
            "<map>".into(),
            "<string>DeviceNeedle</string>".into(),
            "</map>".into(),
        ];
        app.device.preview.highlighted =
            crate::highlight::lines(std::path::Path::new("prefs.xml"), &app.device.preview.code);
        let key = |app: &mut App, code| {
            app.key(crossterm::event::KeyEvent::new(
                code,
                crossterm::event::KeyModifiers::NONE,
            ))
        };
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Device files"));
        assert!(text.contains("shared_prefs"));
        assert!(text.contains("DeviceNeedle"));
        key(&mut app, crossterm::event::KeyCode::Tab);
        key(&mut app, crossterm::event::KeyCode::Char('/'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::DeviceCode);
        app.paste("deviceneedle");
        key(&mut app, crossterm::event::KeyCode::Enter);
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 1);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let preview = app
            .search_regions
            .iter()
            .find(|(s, _)| *s == Scope::DeviceCode)
            .unwrap()
            .1;
        for (r, a) in &app.hits {
            if matches!(a, Action::SearchEdit) {
                assert!(preview.contains((r.x, r.y).into()));
            }
        }
        key(&mut app, crossterm::event::KeyCode::Enter);
        assert_eq!(app.device.scroll, 1);
        assert_eq!(app.page, 3);
        key(&mut app, crossterm::event::KeyCode::Char('?'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::DeviceGlobal);
        key(&mut app, crossterm::event::KeyCode::Esc);
        app.content.focus = 0;
        key(&mut app, crossterm::event::KeyCode::Char('/'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::DeviceFiles);
        let mut small = Terminal::new(TestBackend::new(64, 23)).unwrap();
        small.draw(|f| draw(f, &mut app)).unwrap();
    }
    #[test]
    fn scoped_search_stays_inside_module_and_uses_shared_footer() {
        use crate::search::{Hit, Scope, Search, Target};
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Test", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.content.info.name = "VisibleBankApp".into();
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.INTERNET"/><application><activity android:name=".Needle" android:exported="true"><intent-filter><action android:name="LINKED_ACTION"/></intent-filter></activity><service android:name=".Other"/></application></manifest>"#;
        (app.content.components, app.content.permissions) =
            crate::manifest::parse(xml, &std::collections::HashMap::new()).unwrap();
        let mut search = Search::new(Scope::Components);
        search.input = crate::app::Input::new("Needle".into());
        search.submitted = true;
        search.editing = false;
        search.batch.hits = vec![Hit {
            annotation: None,
            label: "com.test.Needle".into(),
            preview: String::new(),
            target: Target::Component(0),
        }];
        app.search = Some(search);
        for (width, height) in [(140, 40), (64, 23)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let region = app
                .search_regions
                .iter()
                .find(|(scope, _)| *scope == Scope::Components)
                .unwrap()
                .1;
            for (hit, action) in &app.hits {
                if matches!(action, Action::SearchEdit | Action::SearchResult(_)) {
                    assert!(region.contains((hit.x, hit.y).into()));
                    assert!(hit.right() <= region.right() && hit.bottom() <= region.bottom());
                }
            }
            let footer = terminal
                .backend()
                .buffer()
                .content
                .chunks(width as usize)
                .nth(height as usize - 2)
                .unwrap()
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(footer.contains("tab edit"));
            if width == 140 {
                let lines: Vec<_> = terminal
                    .backend()
                    .buffer()
                    .content
                    .chunks(width as usize)
                    .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
                    .collect();
                let text = lines.join("\n");
                assert!(text.contains("VisibleBankApp"));
                assert!(text.contains("File Info"));
                assert!(text.contains("Component details"));
                assert!(text.contains("LINKED_ACTION"));
                assert!(!text.contains("com.test.Other"));
                assert!(
                    lines
                        .iter()
                        .position(|line| line.contains("tab edit"))
                        .unwrap()
                        == height as usize - 2
                );
            }
        }
    }
    #[test]
    fn linked_components_permissions_and_five_module_navigation() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Test", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "test.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 1,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.INTERNET"/><application><activity android:name=".First" android:exported="true"><intent-filter><action android:name="FIRST_ACTION"/></intent-filter></activity><service android:name=".Second" android:exported="false"><intent-filter><action android:name="SECOND_ACTION"/></intent-filter></service></application></manifest>"#;
        (app.content.components, app.content.permissions) =
            crate::manifest::parse(xml, &std::collections::HashMap::new()).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text = |t: &Terminal<TestBackend>| {
            t.backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        assert!(text(&terminal).contains("Main Components (2)"));
        let components_area = app
            .hits
            .iter()
            .find_map(|(r, a)| matches!(a, Action::ContentFocus(2)).then_some(*r))
            .unwrap();
        let details_area = app
            .hits
            .iter()
            .find_map(|(r, a)| matches!(a, Action::ContentFocus(3)).then_some(*r))
            .unwrap();
        assert!(components_area.width > details_area.width);
        let module = |id| {
            app.hits
                .iter()
                .find_map(|(r, a)| {
                    matches!(a,Action::ContentFocus(index) if *index==id).then_some(*r)
                })
                .unwrap()
        };
        let application = module(0);
        let file = module(1);
        let permissions = module(4);
        let webviews = module(5);
        assert_eq!(application.x, file.x);
        assert_eq!(application.width, file.width);
        assert!(file.y >= application.bottom());
        assert!(permissions.x >= application.right());
        assert_eq!(permissions.y, application.y);
        assert_eq!(permissions.bottom(), file.bottom());
        assert!(webviews.y >= components_area.bottom());
        assert!(webviews.width > components_area.width);

        let colors: std::collections::HashSet<_> = ["activity", "service", "receiver", "provider"]
            .iter()
            .map(|kind| component_type_color(kind))
            .collect();
        assert_eq!(colors.len(), 4);
        assert!(!colors.contains(&TEXT));

        assert!(text(&terminal).contains("Component details"));
        assert!(text(&terminal).contains("FIRST_ACTION"));
        assert!(text(&terminal).contains("Permissions (1)"));
        for _ in 0..2 {
            app.key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Tab,
                crossterm::event::KeyModifiers::NONE,
            ));
        }
        assert_eq!(app.content.focus, 2);
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::NONE,
        ));
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        assert!(text(&terminal).contains("SECOND_ACTION"));
        assert!(!text(&terminal).contains("FIRST_ACTION"));
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Tab,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.content.focus, 3);
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Tab,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.content.focus, 4);
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.item_menu.is_some());
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.permission_popup);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        assert!(text(&terminal).contains("Permission details"));
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(!app.permission_popup);
        app.act(Action::Page(1));
        assert_eq!(app.content.focus, 0);
        let mut small = Terminal::new(TestBackend::new(64, 23)).unwrap();
        app.act(Action::Page(0));
        small.draw(|f| draw(f, &mut app)).unwrap();
    }
    #[test]
    fn static_context_menus_and_clean_layout() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Test", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "test.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 1,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.content.info.launcher = Some(".Main".into());
        app.content.info.package = "com.test".into();
        app.content.info.name = "BankApp".into();
        app.content.file.sha256 = "a".repeat(64);
        app.content.icon = Some(image::RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([0, 255, 0, 255]),
        ));
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Application Info"));
        assert!(text.contains("File Info"));
        for removed in ["app_info.json", "file_info.json", "Application:", "╭ Name"] {
            assert!(!text.contains(removed));
        }
        assert!(!text.contains("▀"));
        assert!(!text.contains("appIcon"));
        assert!(text.contains("┌"));
        assert!(!text.contains("╭"));
        let name_row = app
            .hits
            .iter()
            .find(|(_, action)| matches!(action, Action::ContentRow(0, 0)))
            .unwrap()
            .0;
        let application_panel = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .position(|row| {
                row.iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
                    .contains("Application Info")
            })
            .unwrap() as u16;
        assert_eq!(
            name_row.y,
            application_panel + 1,
            "Details should start beside the icon"
        );
        app.message = "Copied to clipboard".into();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let footer = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .nth(30)
            .unwrap()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(footer.contains("m menu"));
        assert!(footer.contains("Copied to clipboard"));
        assert!(footer.find("m menu").unwrap() < footer.find("Copied to clipboard").unwrap());
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.bg == SELECTED)
        );
        app.message.clear();

        assert!(terminal.backend().buffer().content.chunks(100).any(|row| {
            let text: String = row.iter().map(|cell| cell.symbol()).collect();
            text.contains("Name") && text.contains("BankApp")
        }));
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .all(|cell| cell.bg == BG || cell.bg == SELECTED)
        );
        let mut picker = ratatui_image::picker::Picker::halfblocks();
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
        app.image_picker = Some(picker);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.symbol().contains("1337;File="))
        );

        app.act(Action::ContentRow(0, 2));
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Copy"));
        assert!(text.contains("Launch"));
        assert!(!text.contains("VirusTotal"));
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.item_menu.is_none());
        assert!(app.screen == Screen::Workspace);
        app.act(Action::ContentRow(1, 5));
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Check on VirusTotal"));
        app.mouse(crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: crossterm::event::KeyModifiers::NONE,
        });
        assert!(app.item_menu.is_none());
        assert!(app.screen == Screen::Workspace);
    }
    #[test]
    fn clickable_project_title_opens_dropdown_and_mouse_switches_projects() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        store.create("First", &store.default_root, &[]).unwrap();
        store.create("Second", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let title = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::ProjectMenu))
            .unwrap()
            .0;
        let click = |app: &mut App, x, y| {
            app.mouse(crossterm::event::MouseEvent {
                kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                column: x,
                row: y,
                modifiers: crossterm::event::KeyModifiers::NONE,
            })
        };
        click(&mut app, title.x, title.y);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("All projects"));
        assert!(rendered.contains("RECENT PROJECTS"));
        let row = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::Open(_)))
            .unwrap()
            .0;
        click(&mut app, row.x, row.y);
        assert_eq!(app.current.as_ref().unwrap().name, "First");
        assert!(app.project_menu.is_none());
        app.act(Action::ProjectMenu);
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        click(&mut app, 0, 31);
        assert!(app.project_menu.is_none());
        assert!(app.screen == Screen::Workspace);
    }
    #[test]
    fn renders_all_screens_at_supported_and_small_sizes() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        });
        for (w, h) in [(120, 35), (64, 23), (40, 10)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            for screen in [Screen::Projects, Screen::Create, Screen::Workspace] {
                app.screen = screen;
                terminal.draw(|f| draw(f, &mut app)).unwrap();
                let rendered: String = terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(!rendered.contains("ANDROID SECURITY"));
                assert!(!rendered.contains("LOCAL WORKSPACE"));
                assert!(!rendered.contains("v0.1.0"));
                if screen == Screen::Workspace && w >= 64 {
                    assert!(rendered.contains("[Static]"));
                }
                if w >= 64 {
                    let expected = match screen {
                        Screen::Projects => "New project",
                        Screen::Create => "Create project",
                        Screen::Workspace => "Decompiler",
                    };
                    assert!(rendered.contains(expected), "Missing {expected} at {w}x{h}");
                }
                if std::env::var_os("F1_RENDER_PREVIEW").is_some() && w == 120 {
                    for row in terminal.backend().buffer().content.chunks(w as usize) {
                        println!("{}", row.iter().map(|c| c.symbol()).collect::<String>());
                    }
                }
            }
            app.act(Action::New);
            app.act(Action::Browse);
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            app.browser = None;
        }
    }
}
