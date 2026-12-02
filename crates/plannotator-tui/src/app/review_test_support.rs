//! Isolated file reviews and a recording stand-in for the external delivery transport.

#![allow(clippy::expect_used, reason = "test fixtures assert by panicking")]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use plannotator_tui_schema::{DocumentSource, Provenance};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use super::{App, Open, read_file};
use crate::delivery::{Delivery, DeliveryError};
use crate::store::Location;
use crate::tree::Tree;

#[derive(Debug, Default, Clone, Copy)]
pub(super) enum Outcome {
    #[default]
    Success,
    /// Delivered, with something left for the person to do.
    Noticed,
    Blocked,
    Unavailable,
    Failed,
}

#[derive(Debug, Default, Clone)]
pub(super) struct RecordingDelivery {
    pub(super) calls: Rc<RefCell<Vec<String>>>,
    pub(super) outcome: Rc<Cell<Outcome>>,
}

impl Delivery for RecordingDelivery {
    fn describe(&self) -> String {
        "test agent".into()
    }
    fn is_agent(&self) -> bool {
        true
    }
    fn deliver(&self, text: &str) -> Result<(), DeliveryError> {
        self.calls.borrow_mut().push(text.to_owned());
        match self.outcome.get() {
            Outcome::Success | Outcome::Noticed => Ok(()),
            Outcome::Blocked => Err(DeliveryError::Blocked("at a dialog".into())),
            Outcome::Unavailable => Err(DeliveryError::Unavailable("agent gone".into())),
            Outcome::Failed => Err(DeliveryError::Failed(anyhow::anyhow!("transport failed"))),
        }
    }
    fn notice(&self) -> Option<String> {
        matches!(self.outcome.get(), Outcome::Noticed).then(|| "press Enter there".to_owned())
    }
}

/// A fresh, empty data directory for one test. `App::open` resolves the real one, and a
/// successful send archives into it, so every app under test is pointed here instead:
/// nothing a test does may reach the developer's own Plannotator data.
pub(super) fn scratch_data_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("plannotator-tui-app-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch data dir");
    dir
}

pub(super) fn file_app(tag: &str) -> (PathBuf, App, RecordingDelivery) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "plannotator-review-app-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("docs")).expect("docs");
    let path = root.join("docs/a.md");
    std::fs::write(&path, "# Plan\n\none\n\ntwo\n\nthree\n").expect("document");
    let delivery = RecordingDelivery::default();
    // Do not resolve a persistent source until the app has its private data directory.
    let source = DocumentSource::new(String::new(), "fixture", true, Provenance::Stdin);
    let mut app = App::open(source, 100, Box::new(delivery.clone())).expect("app");
    app.data_dir = root.join("data");
    app.project = "review-tests".into();
    app.open = Open::new(read_file(&path).expect("file"), 100, &app.data_dir, &app.project).expect("open");
    (root, app, delivery)
}

/// `file_app`, reviewing an agent's reply instead of a file.
pub(super) fn reply_app(tag: &str) -> (PathBuf, App, RecordingDelivery) {
    let (root, mut app, delivery) = file_app(tag);
    let source = DocumentSource::new(
        "one\n\ntwo\n".into(),
        "agent reply",
        true,
        Provenance::AgentMessage {
            host: "claude".into(),
            session: None,
            message_id: Some("message-1".into()),
        },
    );
    app.open = Open::new(source, 100, &app.data_dir, &app.project).expect("reply");
    (root, app, delivery)
}

pub(super) fn folder_app(tag: &str) -> (PathBuf, App, RecordingDelivery) {
    let (root, mut app, delivery) = file_app(tag);
    app.tree = Some(Tree::scan(&root.join("docs")).expect("tree"));
    app.refresh_review_counts();
    (root, app, delivery)
}

pub(super) fn press(app: &mut App, ch: char) {
    app.handle_event(&Event::Key(KeyEvent::from(KeyCode::Char(ch)))).expect("key");
}

pub(super) fn click(app: &mut App, rect: Rect) {
    app.handle_event(&Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + rect.width / 2,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("click");
}

/// Where the `nth` (from 0) `needle` starts on a screen `draw` returned: (column, row). One
/// character of the screen is one cell, the second cell of a wide one a space.
pub(super) fn on_screen(screen: &str, needle: &str, nth: usize) -> (u16, u16) {
    let found = screen.lines().enumerate().flat_map(|(y, row)| {
        row.match_indices(needle).map(move |(at, _)| (row.get(..at).unwrap_or_default().chars().count(), y))
    });
    let (x, y) = found.into_iter().nth(nth).expect(needle);
    (x as u16, y as u16)
}

/// Press the mouse at `from`, drag it to `to` and let go, screen (column, row) both.
pub(super) fn drag(app: &mut App, from: (u16, u16), to: (u16, u16)) {
    let steps = [
        (MouseEventKind::Down(MouseButton::Left), from),
        (MouseEventKind::Drag(MouseButton::Left), to),
        (MouseEventKind::Up(MouseButton::Left), to),
    ];
    for (kind, (column, row)) in steps {
        let event = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
        app.handle_event(&Event::Mouse(event)).expect("mouse");
    }
}

/// `drag` over the `nth` (from 0) `needle` on `screen`, as a person selects it.
pub(super) fn drag_over(app: &mut App, screen: &str, needle: &str, nth: usize) {
    let (x, y) = on_screen(screen, needle, nth);
    drag(app, (x, y), (x + needle.chars().count() as u16 - 1, y));
}

pub(super) fn draw(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal.draw(|frame| app.draw(frame)).expect("draw");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .filter_map(|x| buffer.cell((x, y)))
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Give the open file's note at `index` (in record order) `replies` and `state` in its record
/// on disk, as another client of the record would, and read the record back.
pub(super) fn answer_on_disk(app: &mut App, index: usize, replies: serde_json::Value, state: &str) {
    let path = match &app.open.source.provenance {
        Provenance::File { path } => Some(path.clone()),
        _ => None,
    };
    let record = Location::for_file(&app.data_dir, &app.project, &path.expect("a file review")).record;
    let text = std::fs::read_to_string(&record).expect("record");
    let mut json: serde_json::Value = serde_json::from_str(&text).expect("json");
    let note = json.get_mut("annotations").and_then(|notes| notes.get_mut(index)).expect("the note");
    note["replies"] = replies;
    note["state"] = state.into();
    std::fs::write(&record, json.to_string()).expect("write record");
    reopen(app);
}

/// One reply in the record's shape, by `author`.
pub(super) fn reply_json(body: &str, author: &str) -> serde_json::Value {
    serde_json::json!({
        "id": format!("reply-{author}-{}", body.len()), "annotation_id": "x", "body": body, "author": author,
        "created_at": "2026-11-05T10:00:00.000Z", "updated_at": "2026-11-05T10:00:00.000Z"
    })
}

/// `file_app` with a list between two paragraphs (blocks `Intro`, `- alpha`, `- beta`,
/// `- gamma`, `After`) and a note on the whole list, as 0.14.0 made them before each item
/// was a block.
pub(super) fn whole_list_note_app(tag: &str) -> (PathBuf, App) {
    let (root, mut app, _) = file_app(tag);
    std::fs::write(root.join("docs/a.md"), "Intro\n\n- alpha\n- beta\n- gamma\n\nAfter\n").expect("document");
    reopen(&mut app);
    app.add_quote_annotation(
        "- alpha\n- beta\n- gamma",
        plannotator_tui_schema::Kind::Comment,
        "on the list".into(),
    )
    .expect("note");
    (root, app)
}

pub(super) fn reopen(app: &mut App) {
    let Provenance::File { path } = &app.open.source.provenance else { return };
    app.open = Open::new(read_file(path).expect("read"), 100, &app.data_dir, &app.project).expect("reopen");
    app.refresh_review_counts();
    app.derive_send_state();
}
