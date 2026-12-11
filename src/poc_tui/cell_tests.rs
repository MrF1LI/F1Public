use super::*;

fn fixture() -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    let store = crate::store::Store {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let project = store.create("Cells", &store.default_root, &[]).unwrap();
    let mut app = App::new(store);
    app.open_project(project.clone());
    let ws = app.poc_ws();
    let mut book = ws.create_poc(&project, "Reproduction", None).unwrap();
    for title in ["First", "Second", "Third"] {
        book = ws
            .append_poc_cell(
                &project,
                book.notebook.id,
                &book.revision,
                CellInput::new(title, Kind::Python, format!("print('{title}')")),
            )
            .unwrap();
    }
    app.act(Action::Page(crate::app::POC));
    (temp, app)
}
fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn ids(app: &App) -> Vec<u64> {
    app.poc
        .book
        .as_ref()
        .unwrap()
        .notebook
        .cells
        .iter()
        .map(|c| c.id)
        .collect()
}
fn draw(
    app: &mut App,
    width: u16,
    height: u16,
) -> ratatui::Terminal<ratatui::backend::TestBackend> {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    app.hits.clear();
    terminal.draw(|f| super::draw(f, app, f.area())).unwrap();
    terminal
}

#[test]
fn controls_and_shortcuts_reorder_save_edits_and_confirm_deletion() {
    let (_temp, mut app) = fixture();
    let original = ids(&app);
    app.poc_action(Command::Edit);
    app.paste("# saved before moving\n");
    app.poc_action(Command::MoveDown); // Same action as the clickable titlebar control.
    assert_eq!(ids(&app), [original[1], original[0], original[2]]);
    assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
    assert!(app.poc.editor.value.starts_with("# saved before moving\n"));
    key(&mut app, KeyCode::Char('J'));
    assert_eq!(ids(&app), [original[1], original[2], original[0]]);
    let revision = app.poc.book.as_ref().unwrap().revision.clone();
    key(&mut app, KeyCode::Char('J')); // Boundary move is a no-op.
    assert_eq!(app.poc.book.as_ref().unwrap().revision, revision);
    key(&mut app, KeyCode::Char('K'));
    assert_eq!(ids(&app), [original[1], original[0], original[2]]);
    app.poc_action(Command::Delete);
    app.paste("must not change source behind the confirmation");
    key(&mut app, KeyCode::Enter); // Cancel is selected initially.
    assert_eq!(ids(&app).len(), 3);
    key(&mut app, KeyCode::Delete);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    assert_eq!(ids(&app), [original[1], original[2]]);
    assert_eq!(app.poc.current_cell().unwrap().id, original[2]);
    app.load_poc().unwrap();
    assert_eq!(ids(&app), [original[1], original[2]]);
    for _ in 0..2 {
        key(&mut app, KeyCode::Char('d'));
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Enter);
    }
    assert!(ids(&app).is_empty());
    draw(&mut app, 80, 18);
    assert_eq!(app.poc.code_area, Rect::default());
}

#[test]
fn deletion_requires_stopping_the_running_cell_first() {
    let (_temp, mut app) = fixture();
    let book = app.poc.book.as_ref().unwrap().notebook.id;
    let cell = app.poc.current_cell().unwrap().id;
    let (_event_tx, events) = mpsc::channel();
    let (_result_tx, result) = mpsc::channel();
    app.poc.jobs.push(Job {
        book,
        cell,
        cancel: Arc::new(AtomicBool::new(false)),
        worker: None,
        events,
        result,
    });
    app.poc_action(Command::Delete);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    assert_eq!(ids(&app).len(), 3);
    assert!(app.message.contains("Stop this cell first"));
    assert!(app.poc.popup.is_some());
}

#[test]
fn outputs_render_below_their_cell_borders_and_follow_cell_ids_after_move() {
    let (_temp, mut app) = fixture();
    let book = app.poc.book.as_ref().unwrap().notebook.id;
    let original = ids(&app);
    for (index, id) in original.iter().enumerate() {
        app.poc.live.insert(
            (book, *id),
            vec![poc::Event {
                kind: "stdout".into(),
                message: format!("cell-output-{index}"),
            }],
        );
    }
    for (width, height) in [(80, 18), (140, 42)] {
        for selected in 0..3 {
            app.poc_action(Command::Cell(selected));
            let terminal = draw(&mut app, width, height);
            let code = app
                .hits
                .iter()
                .find_map(|(r, a)| match a {
                    Action::Poc(Command::Cell(index)) if *index == selected => Some(*r),
                    _ => None,
                })
                .expect("selected cell remains visible");
            let output = app
                .hits
                .iter()
                .find_map(|(r, a)| match a {
                    Action::Poc(Command::CellOutput(index)) if *index == selected => Some(*r),
                    _ => None,
                })
                .expect("selected cell output remains visible");
            assert_eq!(output.y, code.bottom());
            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(code.x, code.bottom() - 1)].symbol(), "└");
            assert_eq!(buffer[(code.x, output.y)].symbol(), " ");
            let row = |y| {
                (output.x..output.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(row(output.y).starts_with("Output"));
            assert!(row(output.y + 1).contains(&format!("cell-output-{selected}")));
            assert_eq!(buffer[(output.x, output.y + 1)].fg, MUTED);
        }
    }
    app.poc_action(Command::MoveUp);
    assert_eq!(app.poc.current_cell().unwrap().id, original[2]);
    let terminal = draw(&mut app, 140, 42);
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("cell-output-2"));
    assert!(
        app.hits
            .iter()
            .any(|(_, a)| matches!(a, Action::Poc(Command::Delete)))
    );
    app.poc_action(Command::CellOutput(0));
    assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
    assert!(app.poc.output_focus);
    app.poc_action(Command::Cell(1));
    assert!(!app.poc.output_focus);
}

#[test]
fn titlebar_and_confirmation_mouse_actions_do_not_click_through_dialogs() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_temp, mut app) = fixture();
    let original = ids(&app);
    let click = |app: &mut App, rect: Rect| {
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        });
    };
    draw(&mut app, 140, 42);
    let down = app
        .hits
        .iter()
        .find(|(_, a)| matches!(a, Action::Poc(Command::MoveDown)))
        .unwrap()
        .0;
    click(&mut app, down);
    assert_eq!(ids(&app), [original[1], original[0], original[2]]);
    app.poc_action(Command::Edit);
    app.paste("# pending edit\n");
    draw(&mut app, 140, 42);
    let delete = app
        .hits
        .iter()
        .find(|(_, a)| matches!(a, Action::Poc(Command::Delete)))
        .unwrap()
        .0;
    click(&mut app, delete);
    let source = app.poc.editor.value.clone();
    app.paste("must be ignored behind dialog");
    assert_eq!(app.poc.editor.value, source);
    draw(&mut app, 140, 42);
    let other_cell = app
        .hits
        .iter()
        .find(|(_, a)| matches!(a, Action::Poc(Command::Cell(0))))
        .unwrap()
        .0;
    click(&mut app, other_cell);
    assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
    assert!(app.poc.popup.is_some());
    let remove = app
        .hits
        .iter()
        .find(|(_, a)| matches!(a, Action::Poc(Command::Confirm(true))))
        .unwrap()
        .0;
    click(&mut app, remove);
    assert!(app.poc.popup.is_none());
    assert_eq!(ids(&app), [original[1], original[2]]);
}

#[test]
fn lowercase_uppercase_and_shift_modified_keys_move_the_cell_while_arrows_select() {
    let (_temp, mut app) = fixture();
    let original = ids(&app);
    for (down, up, modifiers) in [
        ('j', 'k', KeyModifiers::NONE),
        ('J', 'K', KeyModifiers::NONE),
        ('j', 'k', KeyModifiers::SHIFT),
        ('J', 'K', KeyModifiers::SHIFT),
    ] {
        app.key(KeyEvent::new(KeyCode::Char(down), modifiers));
        assert_eq!(ids(&app), [original[1], original[0], original[2]]);
        assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
        app.key(KeyEvent::new(KeyCode::Char(up), modifiers));
        assert_eq!(ids(&app), original);
        assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
    }
    key(&mut app, KeyCode::Down);
    assert_eq!(app.poc.current_cell().unwrap().id, original[1]);
    assert_eq!(ids(&app), original);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.poc.current_cell().unwrap().id, original[0]);
    app.poc_action(Command::Edit);
    for c in ['j', 'k', 'J', 'K'] {
        key(&mut app, KeyCode::Char(c));
    }
    assert!(app.poc.editor.value.starts_with("jkJK"));
    assert_eq!(ids(&app), original);
}

fn empty_editor(app: &mut App, kind: Kind) {
    let mut cell = app.poc.current_cell().unwrap().clone();
    cell.input = CellInput::new("Editing", kind, "");
    app.edit_poc(Edit::PutCell {
        id: Some(cell.id),
        cell: cell.input,
        after: None,
    })
    .unwrap();
    app.poc.select_cell(app.poc.selected);
    app.poc_action(Command::Edit);
}
#[test]
fn suggestions_pairing_acceptance_undo_and_literal_paste_in_notebook_editors() {
    let (_temp, mut app) = fixture();
    empty_editor(&mut app, Kind::Python);
    for c in "pr".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert!(
        app.poc
            .completion
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|c| c.label == "print")
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.poc.editor.value, "print");
    key(&mut app, KeyCode::Char('('));
    key(&mut app, KeyCode::Char('"'));
    assert_eq!(app.poc.editor.value, "print(\"\")");
    app.paste("λ");
    key(&mut app, KeyCode::Char('"'));
    key(&mut app, KeyCode::Char(')'));
    assert_eq!(app.poc.editor.value, "print(\"λ\")");
    app.key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
    assert_eq!(app.poc.editor.value, "print(\"\")");
    app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert_eq!(app.poc.editor.value, "print(\"λ\")");
    empty_editor(&mut app, Kind::Frida);
    for c in "Java.pe".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.poc.editor.value, "Java.perform");
    key(&mut app, KeyCode::Char('('));
    assert_eq!(app.poc.editor.value, "Java.perform()");
    key(&mut app, KeyCode::Backspace);
    assert_eq!(app.poc.editor.value, "Java.perform");
    app.paste("(function () { console.log('λ'); });");
    assert_eq!(
        app.poc.editor.value,
        "Java.perform(function () { console.log('λ'); });"
    );
    empty_editor(&mut app, Kind::Adb);
    app.paste("adb shell am st");
    app.key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.poc.editor.value, "adb shell am start");
    assert!(!app.poc.busy());
}
#[test]
fn notebook_completion_mouse_click_accepts_instead_of_moving_the_cursor() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_temp, mut app) = fixture();
    empty_editor(&mut app, Kind::Python);
    for c in "pr".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    draw(&mut app, 80, 23);
    let rect = app
        .hits
        .iter()
        .find_map(|(rect, action)| {
            matches!(action, Action::Poc(Command::Complete(0))).then_some(*rect)
        })
        .unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.poc.editor.value, "print");
    assert!(app.poc.completion.is_none());
    assert!(app.poc.editing);
}

#[test]
fn notebook_marks_both_matching_brackets_and_clears_when_cursor_moves_away() {
    let (_temp, mut app) = fixture();
    empty_editor(&mut app, Kind::Python);
    let source = "λ\t{\n    'key': [1, 2]\n}";
    app.paste(source);
    app.poc.editor.cursor = source.find('{').unwrap();
    for cursor in [app.poc.editor.cursor, source.rfind('}').unwrap()] {
        app.poc.editor.cursor = cursor;
        let terminal = draw(&mut app, 100, 28);
        let yellow: Vec<_> = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| {
                cell.fg == ratatui::style::Color::Yellow
                    && matches!(cell.symbol(), "{" | "}" | "[" | "]")
            })
            .collect();
        assert_eq!(yellow.len(), 2);
        assert!(yellow.iter().all(|cell| matches!(cell.symbol(), "{" | "}")));
    }
    app.poc.editor.cursor = source.find("key").unwrap();
    let terminal = draw(&mut app, 100, 28);
    assert!(
        !terminal
            .backend()
            .buffer()
            .content
            .iter()
            .any(|cell| cell.fg == ratatui::style::Color::Yellow)
    );
    assert_eq!(app.poc.editor.value, source);
}

#[test]
fn capture_into_existing_notebook_preserves_page_source_selection_and_notebook_editor() {
    let (_temp, mut app) = fixture();
    let project = app.current.clone().unwrap();
    let original = app.poc.book.as_ref().unwrap().notebook.id;
    let ws = app.poc_ws();
    let other = ws
        .create_poc(&project, "Another", None)
        .unwrap()
        .notebook
        .id;
    app.poc.select_cell(1);
    app.poc.editor.cursor = 5;
    let selected = app.poc.selected;
    let notebook_editor = app.poc.editor.value.clone();
    app.page = 1;
    app.content.focus = 1;
    app.content.cursor = crate::annotations::Position { line: 2, column: 3 };
    app.content.anchor = Some(crate::annotations::Position { line: 1, column: 0 });
    let cursor = app.content.cursor;
    let anchor = app.content.anchor;
    app.send_to_poc(CellInput::new(
        "Selected code",
        Kind::Snippet,
        "void test() {}",
    ));
    assert_eq!(app.page, 1);
    key(&mut app, KeyCode::Up); // Choose the original, not the registry's active notebook.
    key(&mut app, KeyCode::Enter);
    assert!(!app.poc.capturing());
    assert_eq!((app.page, app.content.focus), (1, 1));
    assert_eq!(app.content.cursor, cursor);
    assert_eq!(app.content.anchor, anchor);
    assert_eq!(app.poc.selected, selected);
    assert_eq!(app.poc.editor.cursor, 5);
    assert_eq!(app.poc.editor.value, notebook_editor);
    assert_eq!(ws.pocs(&project).unwrap().active, Some(other));
    let book = ws.poc(&project, original).unwrap();
    assert_eq!(book.notebook.cells.len(), 4);
    assert_eq!(book.notebook.cells[3].input.source, "void test() {}");
    assert!(!app.poc.busy());
}
#[test]
fn capture_creates_notebook_from_dynamic_without_typing_into_or_leaving_the_script() {
    let (_temp, mut app) = fixture();
    let project = app.current.clone().unwrap();
    app.page = 2;
    app.dynamic.focus = 2;
    app.dynamic.editing = true;
    app.dynamic.config.tabs[0].scripts[0].source = "keep source".into();
    app.dynamic.cursor = 4;
    app.send_to_poc(CellInput::new(
        "Hook",
        Kind::Frida,
        "console.log('evidence');",
    ));
    key(&mut app, KeyCode::Down); // Existing notebook -> + New PoC.
    key(&mut app, KeyCode::Enter);
    app.paste("New capture");
    app.key(KeyEvent::new_with_kind(
        KeyCode::Char('x'),
        KeyModifiers::NONE,
        crossterm::event::KeyEventKind::Release,
    ));
    key(&mut app, KeyCode::Enter);
    assert!(!app.poc.capturing());
    assert_eq!(app.page, 2);
    assert!(app.dynamic.editing);
    assert_eq!(app.dynamic.cursor, 4);
    assert_eq!(app.dynamic.source(), "keep source");
    assert!(app.dynamic.run.is_none());
    let ws = app.poc_ws();
    let id = ws.pocs(&project).unwrap().active.unwrap();
    let book = ws.poc(&project, id).unwrap();
    assert_eq!(book.notebook.name, "New capture");
    assert_eq!(book.notebook.cells.len(), 1);
    assert_eq!(book.notebook.cells[0].input.kind, Kind::Frida);
    app.send_to_poc(CellInput::new("Cancelled", Kind::Adb, "shell am start"));
    key(&mut app, KeyCode::Enter);
    assert_eq!(ws.poc(&project, id).unwrap().notebook.cells.len(), 2);
    app.send_to_poc(CellInput::new("Not saved", Kind::Adb, "shell am start"));
    key(&mut app, KeyCode::Esc);
    assert_eq!(ws.poc(&project, id).unwrap().notebook.cells.len(), 2);
    assert_eq!(app.dynamic.source(), "keep source");
}
#[test]
fn capture_overlay_is_global_and_mouse_cannot_navigate_the_page_behind_it() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_temp, mut app) = fixture();
    app.page = 0;
    app.send_to_poc(CellInput::new("Command", Kind::Adb, "shell am start"));
    for (width, height) in [(64, 23), (140, 40)] {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Add to PoC") && text.contains("Reproduction"));
        assert!(text.contains("[Static]"));
    }
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.poc.capturing());
    assert_eq!(app.page, 0);
    assert_eq!(app.poc.book.as_ref().unwrap().notebook.cells.len(), 3);
}

#[test]
fn output_dropdown_captures_raw_value_and_closes_without_editing_cell() {
    let (_temp, mut app) = fixture();
    let revision = app.poc.book.as_ref().unwrap().revision.clone();
    let book = app.poc.book.as_ref().unwrap().notebook.id;
    let cell = app.poc.current_cell().unwrap().id;
    app.poc.live.insert(
        (book, cell),
        [
            ("status", "Running Python"),
            ("stdout", "dGVz"),
            ("stdout", "dAo=\n"),
            ("finished", "Succeeded"),
        ]
        .into_iter()
        .map(|(kind, message)| poc::Event {
            kind: kind.into(),
            message: message.into(),
        })
        .collect(),
    );
    draw(&mut app, 80, 23);
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    assert!(app.poc.output_focus && !app.poc.editing);
    let Some(Popup::Output { value, .. }) = &app.poc.popup else {
        panic!("Expected output menu");
    };
    assert_eq!(value, "dGVzdAo=\n");
    app.poc
        .live
        .get_mut(&(book, cell))
        .unwrap()
        .push(poc::Event {
            kind: "stdout".into(),
            message: "later".into(),
        });
    for (width, height) in [(64, 23), (140, 38)] {
        let terminal = draw(&mut app, width, height);
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Copy value"));
        let actions: Vec<_> = app
            .hits
            .iter()
            .filter(|(_, a)| matches!(a, Action::Poc(Command::CopyOutput)))
            .collect();
        assert_eq!(actions.len(), 1);
        assert!(actions[0].0.right() <= width && actions[0].0.bottom() <= height);
    }
    key(&mut app, KeyCode::Esc);
    assert!(app.poc.popup.is_none() && app.poc.output_focus && !app.poc.editing);
    assert_eq!(app.poc.book.as_ref().unwrap().revision, revision);
    assert!(app.action_job.is_none());
    key(&mut app, KeyCode::Tab);
    assert!(!app.poc.output_focus);
    key(&mut app, KeyCode::Enter);
    assert!(app.poc.editing);
}

#[test]
fn markdown_cells_render_outside_edit_mode_and_keep_source_unchanged() {
    let (_temp, mut app) = fixture();
    let project = app.current.clone().unwrap();
    let book = app.poc.book.as_ref().unwrap().clone();
    let source = "# Evidence\n\nA **confirmed** finding with `Main`.\n\n- first\n- second\n\n```java\nclass Main {}\n```";
    let ws = app.poc_ws();
    ws.edit_poc(
        &project,
        book.notebook.id,
        &book.revision,
        Edit::PutCell {
            id: Some(book.notebook.cells[0].id),
            after: None,
            cell: CellInput::new("Evidence", Kind::Markdown, source),
        },
    )
    .unwrap();
    app.load_poc().unwrap();
    for (w, h) in [(64, 23), (120, 35), (160, 45)] {
        let terminal = draw(&mut app, w, h);
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("Evidence"));
        assert!(
            !text.contains("# Evidence")
                && !text.contains("**confirmed**")
                && !text.contains("```")
        );
        assert!(!text.contains("Output"));
    }
    app.poc_action(Command::Edit);
    let terminal = draw(&mut app, 120, 35);
    let text = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(text.contains("# Evidence") && text.contains("**confirmed**"));
    key(&mut app, KeyCode::Esc);
    assert!(!app.poc.editing);
    let saved = ws.poc(&project, book.notebook.id).unwrap();
    assert_eq!(saved.notebook.cells[0].input.source, source);
}
