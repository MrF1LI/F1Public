use crate::{app, editor, store, ui};
use anyhow::{Context, Result, bail};
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event,
    },
    execute,
};
use std::{
    io::{self, IsTerminal},
    time::Duration,
};

pub fn launch(project: Option<&str>) -> Result<()> {
    launch_context(project, None, None)
}
pub fn launch_context(
    project: Option<&str>,
    package: Option<&str>,
    device: Option<&str>,
) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("F1 needs an interactive terminal. Run `f1` in your terminal.");
    }
    let mut app = app::App::new(store::Store::new()?);
    if let Some(selector) = project {
        let selected =
            crate::api::Workspace::with_store(app.store.clone()).project(Some(selector))?;
        let index = app.projects.iter().position(|p| p.path == selected.path);
        if let Some(index) = index {
            app.act(app::Action::Open(index));
        } else {
            app.open_project(selected);
        }
    }
    app.configure(package, device)?;
    let mut terminal = ratatui::init(); // Also installs Ratatui's panic restoration hook.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crate::terminal_keyboard::disable();
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        previous_hook(info);
    }));
    let result = run(&mut terminal, &mut app);
    app.ai.stop();
    app.ai.run = None;
    if let Some(mut task) = app.decompile_task.take() {
        task.shutdown();
    }
    if let Err(e) = app.save_editor() {
        eprintln!("Cannot save editor session: {e:#}");
    }
    app.poc.shutdown();
    app.dynamic.shutdown();
    app.logcat.shutdown();
    app.install.shutdown();
    app.settings.android.shutdown();
    let keyboard_cleanup = crate::terminal_keyboard::disable();
    let cleanup = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    result?;
    keyboard_cleanup?;
    cleanup.context("Could not restore terminal input modes")?;
    Ok(())
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut app::App) -> Result<()> {
    // Query graphics capabilities before starting the event reader.
    app.image_picker = ratatui_image::picker::Picker::from_query_stdio()
        .ok()
        .filter(|picker| picker.protocol_type() != ratatui_image::picker::ProtocolType::Halfblocks);
    execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
    crate::terminal_keyboard::enable()?;
    while !app.quit {
        if let Some(path) = app.open_in_vim.take() {
            app.definitions.clear_link();
            let scroll = app.content.scroll;
            let column = app.content.column;
            let cursor = app.content.cursor;
            let result = editor::edit(terminal, &path);
            if let Err(error) = app.content.reload(path) {
                app.message = format!("Cannot reload preview: {error:#}");
            } else {
                app.content.scroll = scroll.min(app.content.code.len().saturating_sub(1));
                app.content.column = column;
                app.content.set_cursor(cursor);
                app.message = result
                    .map(|_| "Returned from Vim".into())
                    .unwrap_or_else(|e| format!("{e:#}"));
            }
        }
        app.poll_job();
        crate::terminal_keyboard::navigation(app.definition_context())?;
        terminal.draw(|frame| ui::draw(frame, app))?;
        let interval = if app.poc.busy()
            || app.poc.editing
            || app.definitions.busy()
            || app.definitions.active()
            || app.ai.run.is_some()
            || app.search.as_ref().is_some_and(|s| s.running)
        {
            25
        } else {
            200
        };
        if event::poll(Duration::from_millis(interval))? {
            match event::read()? {
                Event::Key(key) => app.key(key),
                Event::Mouse(mouse) => app.mouse(mouse),
                Event::Paste(text) => app.paste(&text),
                _ => {}
            }
        }
    }
    Ok(())
}
