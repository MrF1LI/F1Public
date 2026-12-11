//! Module-scoped built-in filtering and asynchronous CodeShare discovery/review.
use super::*;
use crate::codeshare::{self, Reply, Request};

#[derive(Default)]
pub struct Catalog {
    pub input: Option<Input>,
    pub query: String,
    pub remote: Option<Remote>,
}
pub struct Remote {
    pub input: Input,
    editing: bool,
    results: Vec<codeshare::Project>,
    selected: usize,
    preview: Option<Preview>,
    status: String,
    job: Option<codeshare::Run>,
}
struct Preview {
    script: codeshare::Script,
    lines: Vec<Line<'static>>,
    scroll: usize,
}
impl Catalog {
    pub fn accepts_paste(&self) -> bool {
        self.input.is_some() || self.remote.as_ref().is_some_and(|r| r.editing)
    }
    pub fn paste(&mut self, text: &str) -> bool {
        let input = if let Some(input) = &mut self.input {
            Some(input)
        } else {
            self.remote
                .as_mut()
                .filter(|r| r.editing)
                .map(|r| &mut r.input)
        };
        if let Some(input) = input {
            if input.value.len() + text.len() <= 256 {
                input.insert(text);
            }
            return true;
        }
        false
    }
    pub fn matches(&self, entries: &[crate::scripts::Entry]) -> Vec<usize> {
        let query = self
            .input
            .as_ref()
            .map(|i| i.value.as_str())
            .unwrap_or(&self.query)
            .to_lowercase();
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                format!("{} {}", entry.id, entry.name)
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub fn poll(&mut self) {
        if let Some(input) = &self.input {
            self.query = input.value.clone();
        }
        let Some(remote) = &mut self.remote else {
            return;
        };
        let reply = remote.job.as_mut().and_then(codeshare::Run::poll);
        if let Some(reply) = reply {
            remote.job = None;
            match reply {
                Ok(Reply::Search(results)) => {
                    remote.status = format!("{} results · enter preview · / query", results.len());
                    remote.results = results;
                    remote.selected = 0;
                }
                Ok(Reply::Script(script)) => {
                    let code = script
                        .source
                        .split('\n')
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    let lines =
                        crate::highlight::lines(std::path::Path::new("codeshare.js"), &code);
                    remote.status = format!("SHA-256 {} · Enter imports disabled", script.sha256);
                    remote.preview = Some(Preview {
                        script,
                        lines,
                        scroll: 0,
                    });
                }
                Err(error) => remote.status = error,
            }
        }
    }
}
fn next_builtin(state: &mut State, down: bool) {
    let matches = state.catalog.matches(&state.builtins);
    if let Some(at) = matches.iter().position(|&i| i == state.row) {
        let next = if down {
            (at + 1).min(matches.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        state.row = matches[next];
    } else if let Some(&first) = matches.first() {
        state.row = first;
    }
}
pub(super) fn key(state: &mut State, event: KeyEvent) -> Result<bool> {
    use KeyCode::*;
    if state.focus == 1 && state.config.tabs[state.config.active].target.is_none() {
        let matches = state.catalog.matches(&state.builtins);
        if !matches.contains(&state.row) {
            state.row = matches.first().copied().unwrap_or(0);
        }
    }
    if state.focus != 2 {
        state.catalog.remote = None;
    }
    if state.focus != 1 {
        state.catalog.input = None;
    }
    if state.catalog.remote.is_some() {
        // Own the catalogue separately so importing can use the editor's existing save path.
        let mut catalog = std::mem::take(&mut state.catalog);
        let result = remote_key(&mut catalog, state, event);
        state.catalog = catalog;
        return result;
    }
    if state.catalog.input.is_some() {
        match event.code {
            Esc => {
                state.catalog.input = None;
                state.catalog.query.clear();
            }
            Enter | Tab | BackTab => {
                state.catalog.query = state.catalog.input.take().unwrap().value;
                if event.code != Enter {
                    return Ok(false);
                }
            }
            Up | Down => next_builtin(state, event.code == Down),
            Char('u') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                state.catalog.input = Some(Input::default());
                state.catalog.query.clear();
            }
            code if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let input = state.catalog.input.as_mut().unwrap();
                if input.value.len() < 256 || !matches!(code, Char(_)) {
                    input.key(code);
                }
                state.catalog.query = input.value.clone();
                if !state.catalog.matches(&state.builtins).contains(&state.row) {
                    state.row = state
                        .catalog
                        .matches(&state.builtins)
                        .first()
                        .copied()
                        .unwrap_or(0);
                }
            }
            _ => (),
        }
        return Ok(true);
    }
    if state.editing || state.naming.is_some() {
        return Ok(false);
    }
    if state.focus == 1 && state.config.tabs[state.config.active].target.is_none() {
        if event.code == Char('/') && !event.modifiers.contains(KeyModifiers::SHIFT) {
            state.catalog.input = Some(Input::new(state.catalog.query.clone()));
            return Ok(true);
        }
        if !state.catalog.query.is_empty() {
            match event.code {
                Esc => {
                    state.catalog.query.clear();
                    return Ok(true);
                }
                Up | Down => {
                    next_builtin(state, event.code == Down);
                    return Ok(true);
                }
                Enter | Char(' ') if state.catalog.matches(&state.builtins).is_empty() => {
                    return Ok(true);
                }
                _ => (),
            }
        }
    }
    if state.output_menu.is_none()
        && !state.hook_menu
        && state.choices.is_none()
        && !event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        && (event.code == Char('?')
            || event.code == Char('/') && event.modifiers.contains(KeyModifiers::SHIFT))
    {
        state.focus = 2;
        state.completion = None;
        state.visual = None;
        state.catalog.remote = Some(Remote {
            input: Input::default(),
            editing: true,
            results: vec![],
            selected: 0,
            preview: None,
            status: "Search public Frida scripts · Enter searches".into(),
            job: None,
        });
        return Ok(true);
    }
    Ok(false)
}
fn remote_key(catalog: &mut Catalog, state: &mut State, event: KeyEvent) -> Result<bool> {
    use KeyCode::*;
    let remote = catalog.remote.as_mut().unwrap();
    if matches!(event.code, Tab | BackTab) {
        catalog.remote = None;
        return Ok(false);
    }
    if remote.editing {
        match event.code {
            Esc => {
                if remote.results.is_empty() {
                    catalog.remote = None;
                } else {
                    remote.editing = false;
                }
            }
            Enter => {
                ensure!(
                    !remote.input.value.trim().is_empty(),
                    "Enter a CodeShare search keyword"
                );
                remote.job = Some(codeshare::Run::start(Request::Search {
                    query: remote.input.value.clone(),
                    limit: 100,
                }));
                remote.status = format!("Searching CodeShare for {}…", remote.input.value);
                remote.preview = None;
                remote.results.clear();
                remote.selected = 0;
                remote.editing = false;
            }
            Char('u') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                remote.input = Input::default()
            }
            code if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if remote.input.value.len() < 256 || !matches!(code, Char(_)) {
                    remote.input.key(code);
                }
            }
            _ => (),
        }
        return Ok(true);
    }
    if let Some(preview) = &mut remote.preview {
        match event.code {
            Esc => {
                remote.preview = None;
                remote.status =
                    format!("{} results · enter preview · / query", remote.results.len());
            }
            Up => preview.scroll = preview.scroll.saturating_sub(1),
            Down => {
                preview.scroll = (preview.scroll + 1).min(preview.lines.len().saturating_sub(1))
            }
            PageUp => preview.scroll = preview.scroll.saturating_sub(10),
            PageDown => {
                preview.scroll = (preview.scroll + 10).min(preview.lines.len().saturating_sub(1))
            }
            Home => preview.scroll = 0,
            End => preview.scroll = preview.lines.len().saturating_sub(1),
            Enter => {
                state.save()?;
                let tab_id = state.config.tabs[state.config.active].id;
                let imported = dynamic::import_script(
                    &state.base,
                    tab_id,
                    &preview.script.filename(),
                    &preview.script.source,
                )?;
                let name = imported.name.clone();
                state.accept_workspace(imported.config, imported.revision);
                state.dirty = false;
                state.fields();
                state.focus = 2;
                state.log(Event::new(
                    "info",
                    format!(
                        "Imported {name} (disabled) from {} · SHA-256 {}",
                        preview.script.project.url, preview.script.sha256
                    ),
                ));
                catalog.remote = None;
            }
            _ => (),
        }
        return Ok(true);
    }
    match event.code {
        Esc => catalog.remote = None,
        Char('/') => {
            remote.editing = true;
            remote.job = None;
        }
        Up => remote.selected = remote.selected.saturating_sub(1),
        Down => remote.selected = (remote.selected + 1).min(remote.results.len().saturating_sub(1)),
        PageUp => remote.selected = remote.selected.saturating_sub(10),
        PageDown => {
            remote.selected = (remote.selected + 10).min(remote.results.len().saturating_sub(1))
        }
        Enter if remote.job.is_none() => {
            if let Some(project) = remote.results.get(remote.selected) {
                remote.job = Some(codeshare::Run::start(Request::Fetch {
                    owner: project.owner.clone(),
                    slug: project.slug.clone(),
                }));
                remote.status = format!("Reading {}/{}…", project.owner, project.slug);
            }
        }
        _ => (),
    }
    Ok(true)
}
pub(super) fn editor_title(catalog: &Catalog) -> &'static str {
    match &catalog.remote {
        Some(remote) if remote.preview.is_some() => "CodeShare preview",
        Some(_) => "CodeShare search",
        None => "Frida Script Editor",
    }
}
pub(super) fn builtins_title(catalog: &Catalog) -> &'static str {
    if catalog.input.is_some() {
        "Search built-in scripts"
    } else {
        "Built-in Scripts"
    }
}
pub(super) fn draw_builtins(f: &mut Frame, app: &mut App, area: Rect) {
    let searching = app.dynamic.catalog.input.is_some();
    let rows = Layout::vertical([Constraint::Length(u16::from(searching)), Constraint::Min(0)])
        .split(area);
    let matches = app.dynamic.catalog.matches(&app.dynamic.builtins);
    if searching {
        let input = app.dynamic.catalog.input.as_ref().unwrap();
        crate::ui::search_input_row(f, rows[0], input, "/ ", !app.ai.focused);
    }
    let at = matches
        .iter()
        .position(|&i| i == app.dynamic.row)
        .unwrap_or(0);
    let first = if app.dynamic.focus == 1 {
        at.saturating_sub(rows[1].height.saturating_sub(1) as usize)
    } else {
        0
    };
    for (visible, index) in matches
        .into_iter()
        .skip(first)
        .take(rows[1].height as usize)
        .enumerate()
    {
        let entry = &app.dynamic.builtins[index];
        let id = &entry.id;
        let label = &entry.name;
        let checked = app.dynamic.config.tabs[app.dynamic.config.active]
            .builtins
            .iter()
            .any(|b| b == id);
        hit(
            f,
            app,
            row(rows[1], visible as u16),
            format!("[{}] {label}", if checked { 'x' } else { ' ' }),
            app.dynamic.focus == 1 && app.dynamic.row == index,
            Command::Builtin(index),
        );
    }
    if app
        .dynamic
        .catalog
        .matches(&app.dynamic.builtins)
        .is_empty()
    {
        f.render_widget(
            Paragraph::new("No matching built-ins").style(Style::default().fg(MUTED)),
            rows[1],
        );
    }
}
pub(super) fn draw_remote(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(remote) = &app.dynamic.catalog.remote else {
        return;
    };
    app.dynamic.editor_area = Rect::default();
    app.hits
        .retain(|(rect, _)| !area.contains((rect.x, rect.y).into()));
    f.render_widget(ratatui::widgets::Clear, area);
    f.render_widget(
        ratatui::widgets::Block::default().style(Style::default().bg(BG)),
        area,
    );
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(area);
    crate::ui::search_input_row(
        f,
        rows[0],
        &remote.input,
        "? ",
        remote.editing && !app.ai.focused,
    );
    f.render_widget(
        Paragraph::new(remote.status.clone()).style(Style::default().fg(MUTED)),
        rows[1],
    );
    if let Some(preview) = &remote.preview {
        let first = preview
            .scroll
            .min(preview.lines.len().saturating_sub(rows[2].height as usize));
        let lines: Vec<_> = preview
            .lines
            .iter()
            .enumerate()
            .skip(first)
            .take(rows[2].height as usize)
            .map(|(i, line)| {
                let mut spans = vec![Span::styled(
                    format!("{:>4} │", i + 1),
                    Style::default().fg(MUTED),
                )];
                spans.extend(line.spans.clone());
                Line::from(spans)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), rows[2]);
    } else {
        let first = remote
            .selected
            .saturating_sub(rows[2].height.saturating_sub(1) as usize);
        let lines: Vec<_> = remote
            .results
            .iter()
            .enumerate()
            .skip(first)
            .take(rows[2].height as usize)
            .map(|(index, p)| {
                Line::from(vec![
                    Span::styled(p.title.clone(), Style::default().fg(TEXT)),
                    Span::raw("  "),
                    Span::styled(
                        format!("@{}/{}", p.owner, p.slug),
                        Style::default().fg(Color::Rgb(183, 157, 255)),
                    ),
                    Span::styled(format!(" · {} likes", p.likes), Style::default().fg(MUTED)),
                ])
                .style(
                    Style::default()
                        .bg(if index == remote.selected {
                            SELECTED
                        } else {
                            BG
                        })
                        .add_modifier(if index == remote.selected {
                            ratatui::style::Modifier::BOLD
                        } else {
                            ratatui::style::Modifier::empty()
                        }),
                )
            })
            .collect();
        f.render_widget(Paragraph::new(lines), rows[2]);
    }
}
pub(super) fn hint(catalog: &Catalog) -> Option<&'static str> {
    if let Some(remote) = &catalog.remote {
        return Some(if remote.editing {
            "CodeShare · enter search  ctrl+u clear  esc close  tab focus"
        } else if remote.preview.is_some() {
            "CodeShare · ↑↓ scroll  enter import disabled  esc results"
        } else {
            "CodeShare · ↑↓ results  enter preview  / query  esc close  tab focus"
        });
    }
    catalog
        .input
        .as_ref()
        .map(|_| "Built-ins · type to filter  ↑↓ select  enter accept  esc clear")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Screen,
        store::{Apk, Store},
    };
    use ratatui::{Terminal, backend::TestBackend};
    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Catalogue", &store.default_root, &[]).unwrap();
        project.apks.push(Apk {
            name: "test.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let base = project.path.join("Android/com.fixture");
        std::fs::create_dir_all(&base).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 2;
        app.content.info.package = "com.fixture".into();
        app.dynamic.load(base).unwrap();
        (temp, app)
    }
    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    #[test]
    fn slash_searches_only_the_current_frida_buffer_and_cycles_matches() {
        let (_temp, mut app) = fixture();
        app.dynamic.focus = 2;
        let source = "// café 中\n\tconsole.log('needle');\nconsole.log('needle');\n";
        app.dynamic.config.tabs[0].scripts[0].source = source.into();
        press(&mut app, KeyCode::Char('/'));
        assert_eq!(app.page, 2);
        assert_eq!(
            app.search.as_ref().unwrap().scope,
            crate::search::Scope::DynamicCode
        );
        app.paste("needle");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Current Frida script"));
        let region = app
            .search_regions
            .iter()
            .find(|(scope, _)| *scope == crate::search::Scope::DynamicCode)
            .unwrap()
            .1;
        assert_eq!(
            terminal.backend().buffer()[(region.x + 1, region.y + 1)].symbol(),
            "/"
        );
        press(&mut app, KeyCode::Enter);
        assert!(app.search.is_none());
        assert_eq!(app.dynamic.cursor, source.find("needle").unwrap());
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.dynamic.cursor, source.rfind("needle").unwrap());
        assert_eq!(app.page, 2);
        assert!(source.is_char_boundary(app.dynamic.cursor));
        app.dynamic.config.tabs[0]
            .add_script("other".into(), "console.log('other');".into())
            .unwrap();
        press(&mut app, KeyCode::Char('n'));
        assert!(app.message.contains("script changed"));
        assert_eq!(app.page, 2);
        app.dynamic.cursor = 0;
        app.dynamic.editing = true;
        press(&mut app, KeyCode::Char('/'));
        assert!(app.search.is_none());
        assert!(app.dynamic.source().starts_with('/'));
    }
    #[test]
    fn builtin_search_filters_live_and_toggles_the_actual_matched_script() {
        let (_temp, mut app) = fixture();
        app.dynamic.focus = 1;
        press(&mut app, KeyCode::Char('/'));
        for ch in "ROOT".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        assert_eq!(app.dynamic.catalog.matches(&app.dynamic.builtins), vec![3]);
        assert_eq!(app.dynamic.row, 3);
        assert!(app.search.is_none());
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Root detection bypass"));
        assert!(!text.contains("SSL pinning bypass"));
        let rect = app
            .hits
            .iter()
            .find_map(|(rect, action)| {
                matches!(action, Action::Dynamic(Command::Focus(1))).then_some(*rect)
            })
            .unwrap();
        assert_eq!(
            terminal.backend().buffer()[(rect.x + 1, rect.y + 1)].symbol(),
            "/"
        );
        assert!(text.contains("Search built-in scripts"));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.dynamic.config.tabs[0].builtins, vec!["root"]);
        press(&mut app, KeyCode::Char('/'));
        app.paste("no match");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.dynamic.config.tabs[0].builtins, vec!["root"]);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.dynamic.catalog.matches(&app.dynamic.builtins).len(), 5);
    }
    #[test]
    fn codeshare_shortcut_opens_from_every_global_and_component_module() {
        for component in [false, true] {
            for focus in 0..if component { 5 } else { 4 } {
                for event in [
                    KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
                    KeyEvent::new(KeyCode::Char('/'), KeyModifiers::SHIFT),
                ] {
                    let (_temp, mut app) = fixture();
                    if component {
                        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.fixture"><application><activity android:name=".Main" android:exported="true"/></application></manifest>"#;
                        let target = crate::manifest::parse(xml, &Default::default())
                            .unwrap()
                            .0
                            .remove(0);
                        app.dynamic
                            .config
                            .send_component("com.fixture", &target)
                            .unwrap();
                    }
                    app.dynamic.focus = focus;
                    let active = app.dynamic.config.active;
                    let source = app.dynamic.source().to_owned();
                    app.key(event);
                    assert_eq!(app.page, 2, "focus {focus}");
                    assert_eq!(app.dynamic.focus, 2);
                    assert!(app.search.is_none());
                    assert!(app.dynamic.catalog.remote.is_some());
                    assert_eq!(app.dynamic.config.active, active);
                    app.paste("root bypass");
                    assert_eq!(
                        app.dynamic.catalog.remote.as_ref().unwrap().input.value,
                        "root bypass"
                    );
                    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
                    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
                    assert!(
                        terminal
                            .backend()
                            .buffer()
                            .content
                            .iter()
                            .map(|c| c.symbol())
                            .collect::<String>()
                            .contains("CodeShare search")
                    );
                    press(&mut app, KeyCode::Esc);
                    assert!(app.dynamic.catalog.remote.is_none());
                    assert_eq!(app.page, 2);
                    assert_eq!(app.dynamic.source(), source);
                }
            }
        }
    }
    #[test]
    fn codeshare_stays_inside_editor_and_imports_reviewed_code_disabled() {
        let (_temp, mut app) = fixture();
        app.dynamic.focus = 2;
        app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::SHIFT));
        assert!(app.dynamic.catalog.remote.is_some());
        assert!(app.search.is_none());
        app.paste("android bypass");
        assert_eq!(
            app.dynamic.catalog.remote.as_ref().unwrap().input.value,
            "android bypass"
        );
        for (w, h) in [(64, 23), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(text.contains("CodeShare"));
            assert_eq!(app.dynamic.editor_area, Rect::default());
            let rect = app
                .hits
                .iter()
                .find_map(|(rect, action)| {
                    matches!(action, Action::Dynamic(Command::Focus(2))).then_some(*rect)
                })
                .unwrap();
            assert_eq!(
                terminal.backend().buffer()[(rect.x + 1, rect.y + 1)].symbol(),
                "?"
            );
        }
        let script = codeshare::Script {
            project: codeshare::Project {
                owner: "tester".into(),
                slug: "android-bypass".into(),
                title: "Fixture".into(),
                description: "".into(),
                frida_version: "17".into(),
                likes: 1,
                url: "https://codeshare.frida.re/@tester/android-bypass/".into(),
            },
            source: "console.log('public fixture');".into(),
            sha256: dynamic::script_hash("console.log('public fixture');"),
        };
        let remote = app.dynamic.catalog.remote.as_mut().unwrap();
        remote.editing = false;
        remote.preview = Some(Preview {
            lines: vec![Line::from(script.source.clone())],
            script: script.clone(),
            scroll: 0,
        });
        press(&mut app, KeyCode::Enter);
        assert!(app.dynamic.catalog.remote.is_none());
        assert!(app.dynamic.run.is_none());
        let (saved, _) = dynamic::load(&app.dynamic.base).unwrap();
        let tab = &saved.tabs[0];
        let imported = &tab.scripts[tab.selected_script];
        assert_eq!(imported.source, script.source);
        assert!(!imported.enabled);
        assert!(imported.name.ends_with(".js"));
        assert!(
            app.dynamic
                .logs
                .iter()
                .any(|event| event.message.contains(&script.sha256))
        );
        app.dynamic.editing = true;
        press(&mut app, KeyCode::Char('?'));
        assert!(app.dynamic.catalog.remote.is_none());
        assert!(app.dynamic.source().contains('?'));
    }
}
