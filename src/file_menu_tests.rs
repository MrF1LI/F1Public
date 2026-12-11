use crate::{
    app::{Action, App, Screen},
    item_actions::{self, ItemAction},
    store::{Apk, Store},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend, layout::Rect};
fn fixture() -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let mut project = store.create("File menu", &store.default_root, &[]).unwrap();
    project.apks.push(Apk {
        name: "file.apk".into(),
        package: "com.test".into(),
        file: "Android/com.test/file.apk".into(),
        size: 7,
    });
    let base = project.path.join("Android/com.test");
    let root = base.join("Decompiler");
    std::fs::create_dir_all(root.join("sources")).unwrap();
    std::fs::write(base.join("file.apk"), b"fixture").unwrap();
    let file = root.join("sources/Main.java");
    std::fs::write(
        &file,
        "class Main {\n void first() {}\n void last() {}\n}\n",
    )
    .unwrap();
    let mut app = App::new(store);
    app.current = Some(project);
    app.screen = Screen::Workspace;
    app.page = 1;
    app.content.root = root;
    app.content.open(file).unwrap();
    app.content.focus = 1;
    (temp, app)
}
fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn open_ai(app: &mut App) {
    key(app, KeyCode::Enter);
    key(app, KeyCode::Up);
    key(app, KeyCode::Right);
}
fn draw(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect()
}
fn hit(app: &App, find: impl Fn(&Action) -> bool) -> Rect {
    app.hits.iter().rev().find(|(_, a)| find(a)).unwrap().0
}
fn mouse(app: &mut App, kind: MouseEventKind, rect: Rect) {
    app.mouse(MouseEvent {
        kind,
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    });
}
#[test]
fn hierarchy_renders_and_keyboard_navigation_only_executes_on_confirmation() {
    let (_temp, mut app) = fixture();
    let source = app.content.code.clone();
    let cursor = app.content.cursor;
    assert_eq!(
        item_actions::available(item_actions::DECOMPILER_FILE, 0, &app.content),
        [ItemAction::OpenVim, ItemAction::AddPoc, ItemAction::AiMenu]
    );
    open_ai(&mut app);
    for (w, h) in [(64, 23), (120, 35)] {
        let text = draw(&mut app, w, h);
        assert!(
            text.contains("Open in Vim")
                && text.contains("Add to PoC")
                && text.contains("Analyze")
                && text.contains("Deobfuscate")
                && text.contains("Write PoC")
        );
    }
    key(&mut app, KeyCode::Right);
    assert_eq!(app.item_menu.as_ref().unwrap().child, Some(0));
    assert!(
        app.open_in_vim.is_none()
            && app.deobfuscation.dialog.is_none()
            && app.ai.run.is_none()
            && !app.poc.capturing()
    );
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Left);
    assert!(app.item_menu.as_ref().unwrap().child.is_none());
    assert_eq!(app.item_menu.as_ref().unwrap().selected, 2);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    assert!(app.item_menu.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.item_menu.is_none());
    assert_eq!(app.content.code, source);
    assert_eq!(app.content.cursor, cursor);
}
#[test]
fn keyboard_parent_selection_previews_children_without_acting_or_trapping_the_parent_list() {
    let (_temp, mut app) = fixture();
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.item_menu.as_ref().unwrap().child, Some(0));
    assert!(!app.item_menu.as_ref().unwrap().child_focus);
    let shown = draw(&mut app, 120, 35);
    assert!(shown.contains("Deobfuscate") && shown.contains("Write PoC"));
    assert!(app.ai.run.is_none() && app.deobfuscation.dialog.is_none());
    key(&mut app, KeyCode::Up);
    assert_eq!(app.item_menu.as_ref().unwrap().selected, 1);
    assert!(app.item_menu.as_ref().unwrap().child.is_none());
    key(&mut app, KeyCode::Down);
    assert!(app.item_menu.as_ref().unwrap().child.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.item_menu.is_none());
}
#[test]
fn child_actions_reuse_existing_full_file_analysis_poc_and_deobfuscation() {
    for choice in 0..3 {
        let (_temp, mut app) = fixture();
        let source = app.content.code.join("\n");
        open_ai(&mut app);
        for _ in 0..choice {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Enter);
        assert!(app.item_menu.is_none());
        if choice == 1 {
            let dialog = app
                .deobfuscation
                .dialog
                .as_ref()
                .expect("deobfuscation dialog");
            assert_eq!(dialog.fields[0].value, "sources/Main.java");
            assert!(app.deobfuscation.run.is_none());
        } else {
            assert!(app.ai.visible);
            assert_eq!(app.ai.selection.as_ref().unwrap().code, source);
            if choice == 2 {
                assert!(app.ai.transcript.contains("write-poc · sources/Main.java"));
                assert!(
                    !app.ai.transcript.contains("configured execution policy"),
                    "Internal task instructions should not be printed as user messages"
                );
            }
            app.ai.stop();
            app.ai.run = None;
        }
        assert_eq!(app.page, 1);
        assert_eq!(app.content.code.join("\n"), source);
    }
    let (_temp, mut app) = fixture();
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert!(app.poc.capturing());
    assert_eq!(app.page, 1);
}
#[test]
fn mouse_hover_and_click_handle_parent_and_child_without_clicking_through_ai_panel() {
    let (_temp, mut app) = fixture();
    app.ai.visible = true;
    draw(&mut app, 120, 35);
    key(&mut app, KeyCode::Enter);
    draw(&mut app, 120, 35);
    let ai = hit(&app, |a| matches!(a, Action::ItemRoot(2)));
    mouse(&mut app, MouseEventKind::Moved, ai);
    assert_eq!(app.item_menu.as_ref().unwrap().child, Some(0));
    draw(&mut app, 120, 35);
    let row = hit(&app, |a| matches!(a, Action::ExecuteItem(1)));
    let deobfuscate = Rect::new(row.right() - 1, row.y, 1, 1);
    assert!(app.ai.area.contains((deobfuscate.x, deobfuscate.y).into()));
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        deobfuscate,
    );
    assert!(app.deobfuscation.dialog.is_some());
    assert!(app.item_menu.is_none());
}

#[test]
fn deobfuscation_dialog_takes_mouse_priority_over_an_open_file_menu() {
    let (_temp, mut app) = fixture();
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::F(7));
    assert!(app.deobfuscation.dialog.is_some());
    draw(&mut app, 120, 35);
    let cancel = hit(&app, |a| matches!(a, Action::DeobfuscationChoice(3)));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), cancel);
    assert!(app.deobfuscation.dialog.is_none());
    assert!(app.deobfuscation.run.is_none());
}
