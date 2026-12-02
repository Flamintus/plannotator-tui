//! Threads through the journal: the agent's replies, statuses and what is new drawn in the
//! boxes under the passage, the person's replies, resolving, folding by hand, and a sub-thread
//! not saved across a reply (sub-threads from a passage selected in a box: `words`).

#![allow(clippy::expect_used, clippy::indexing_slicing, reason = "tests assert by panicking")]

use std::rc::Rc;

use ratatui::crossterm::event::{Event as Input, KeyCode};

use super::super::super::App;
use super::super::super::review_test_support::{RecordingDelivery, drag_over, draw};
use super::{loop_app_of, press, press_resolve};
use crate::journal::stand_in::{Comment, StandIn};

/// The newest reply, a comment `c1` sent on "turns the new checkout off", and the review open
/// on it, drawn once, its block selected.
pub(super) fn commented() -> (App, Rc<StandIn>) {
    let journal = Rc::new(StandIn::default());
    let c1 = Comment::on_message("c1", "m2", "turns the new checkout off", "Who watches at night?", false);
    journal.state.borrow_mut().comments.push(c1);
    let mut app = loop_app_of(&journal, RecordingDelivery::default());
    app.poll_journal();
    draw(&mut app, 80, 30);
    app.select_block(1);
    (app, journal)
}

/// A reply typed in c1's box: `j` from its block onto the box's head, where a comment's keys act.
pub(super) fn reply_with(app: &mut App, text: &str) {
    press(app, KeyCode::Char('j'));
    press(app, KeyCode::Char('C'));
    app.handle_event(&Input::Paste(text.into())).expect("typed");
    press(app, KeyCode::Enter);
}

pub(super) fn row_with<'a>(screen: &'a str, needle: &str) -> &'a str {
    screen.lines().find(|row| row.contains(needle)).expect(needle)
}

#[test]
fn an_answered_comment_is_a_box_right_under_the_block_its_passage_is_in() {
    let (mut app, journal) = commented();
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet.");
    app.poll_journal();
    // Under 80 columns the rail is gone: what is left is the document's own column.
    let screen = draw(&mut app, 70, 30);
    let rows: Vec<&str> = screen.lines().collect();
    let row = |needle: &str| rows.iter().position(|row| row.contains(needle)).expect(needle);
    assert_eq!(row("\u{256d}"), row("The on-call engineer") + 2, "a blank row, then the box: {screen}");
    assert!(row("\u{2502} You") < row("Who watches at night?"), "{screen}");
    assert!(row("\u{2502} Claude Code") < row("Nobody yet."), "{screen}");
    assert_eq!(row("We ship on Friday."), row("\u{2570}") + 2, "{screen}");
    let screen = draw(&mut app, 110, 30);
    assert_eq!(screen.matches("Nobody yet.").count(), 1, "not repeated in the bubble: {screen}");
    assert!(screen.contains("2 messages"), "{screen}");
}

#[test]
fn the_agents_reply_comes_into_the_box_marked_new_once_its_journal_moves() {
    let (mut app, journal) = commented();
    assert!(!app.poll_journal(), "nothing moved");
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet: a pager rotation.");
    assert!(app.poll_journal(), "the journal was written by another process");
    let screen = draw(&mut app, 80, 30);
    // The box's head, `▾` before its quote, which is cut to leave its round and state room.
    assert!(row_with(&screen, "\u{256d} \u{25be}").contains("Replied"), "{screen}");
    assert!(row_with(&screen, "Claude Code").contains("Claude Code \u{b7} New"), "{screen}");
    assert!(screen.contains("Nobody yet: a pager rotation."), "{screen}");
    reply_with(&mut app, "OK for the rotation.");
    let screen = draw(&mut app, 80, 30);
    assert!(!screen.contains("\u{b7} New"), "acting on the thread sees its replies: {screen}");
}

#[test]
fn the_persons_reply_is_a_draft_that_e_sends() {
    let (mut app, journal) = commented();
    reply_with(&mut app, "And on weekends?");
    assert_eq!(app.status.as_deref(), Some("reply saved"));
    let reply = journal.state.borrow().comments.last().cloned().expect("a reply");
    assert_eq!(
        (reply.re.as_deref(), reply.text.as_str(), reply.draft),
        (Some("c1"), "And on weekends?", true)
    );
    let screen = draw(&mut app, 80, 30);
    assert!(row_with(&screen, "You \u{b7} Draft").starts_with("  \u{2502}"), "{screen}");
    press(&mut app, KeyCode::Char('E'));
    let sent = journal.state.borrow().sends.last().map(|(_, ids, _)| ids.clone()).expect("a send");
    assert_eq!(sent, [reply.id]);
    let screen = draw(&mut app, 80, 30);
    assert_eq!(screen.matches("You \u{b7} Sent").count(), 2, "the comment and the reply wait: {screen}");
}

#[test]
fn resolve_folds_the_thread_and_opens_it_again() {
    let (mut app, journal) = commented();
    // A comment's keys act in its box, not from its block.
    press(&mut app, KeyCode::Char('j'));
    press_resolve(&mut app);
    assert!(journal.state.borrow().comments[0].resolved);
    let screen = draw(&mut app, 80, 30);
    assert!(row_with(&screen, "\" \u{b7} 1 message").contains("Resolved"), "{screen}");
    press_resolve(&mut app);
    assert!(!journal.state.borrow().comments[0].resolved);
    assert!(draw(&mut app, 80, 30).contains("Who watches at night?"));
}

#[test]
fn a_folded_thread_is_drawn_open_by_hand_and_folded_again() {
    let (mut app, journal) = commented();
    journal.state.borrow_mut().comments[0].resolved = true;
    journal.state.borrow_mut().written += 1;
    app.poll_journal();
    // Under 80 columns the rail is gone: what is left is the document's own column.
    assert!(!draw(&mut app, 70, 30).contains("Who watches at night?"), "folded");
    // On the box's folded line: a comment's keys act in its box, not from its block.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('f'));
    let screen = draw(&mut app, 70, 30);
    assert!(screen.contains("Who watches at night?"), "{screen}");
    assert!(row_with(&screen, "\u{256d}").contains("Resolved"), "drawn open, still resolved: {screen}");
    press(&mut app, KeyCode::Char('f'));
    assert!(!draw(&mut app, 70, 30).contains("Who watches at night?"), "folded again");
}

#[test]
fn a_comment_whose_words_are_gone_is_boxed_under_the_last_block() {
    let (mut app, journal) = commented();
    let gone = Comment::on_message("c2", "m2", "words no longer there", "Still?", false);
    journal.state.borrow_mut().comments.push(gone);
    journal.state.borrow_mut().written += 1;
    app.poll_journal();
    let screen = draw(&mut app, 80, 30);
    let rows: Vec<&str> = screen.lines().collect();
    let last = rows.iter().position(|row| row.contains("We ship on Friday.")).expect("last block");
    let head = rows.iter().position(|row| row.contains("Orphaned")).expect("marked");
    assert_eq!(head, last + 2, "a blank row, then the box: {screen}");
}

#[test]
fn a_reply_that_comes_while_a_comment_is_typed_waits_and_the_comment_is_kept() {
    let (mut app, journal) = commented();
    app.select_block(2);
    press(&mut app, KeyCode::Char('c'));
    app.handle_event(&Input::Paste("Why Friday?".into())).expect("typed");
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet: a pager rotation.");
    assert!(!app.poll_journal(), "nothing is read while the person types");
    draw(&mut app, 80, 30);
    press(&mut app, KeyCode::Enter);
    let texts: Vec<String> = journal.state.borrow().comments.iter().map(|c| c.text.clone()).collect();
    assert!(texts.contains(&"Why Friday?".to_owned()), "{texts:?}");
    assert!(app.poll_journal(), "what came is read once the comment is saved");
    assert!(draw(&mut app, 80, 30).contains("Nobody yet: a pager rotation."));
}

#[test]
fn a_selection_waiting_for_its_action_survives_a_box_growing_above_it() {
    let (mut app, journal) = commented();
    app.select_quote_for_snapshot("on Friday").expect("selected");
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet: a pager rotation.");
    assert!(app.poll_journal());
    draw(&mut app, 80, 30);
    press(&mut app, KeyCode::Char('c'));
    app.handle_event(&Input::Paste("Why Friday?".into())).expect("typed");
    press(&mut app, KeyCode::Enter);
    let state = journal.state.borrow();
    let made = state.comments.iter().find(|c| c.text == "Why Friday?").expect("the comment");
    assert_eq!(made.quote, "on Friday");
}

#[test]
fn a_read_that_failed_is_tried_again_after_a_pause_and_misses_no_reply() {
    let (mut app, journal) = commented();
    journal.state.borrow_mut().refused.push("view");
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet: a pager rotation.");
    assert!(app.poll_journal(), "the journal moved: read");
    assert!(app.status.clone().unwrap_or_default().starts_with("review loop:"), "{:?}", app.status);
    journal.state.borrow_mut().refused.clear();
    assert!(!app.poll_journal(), "not on every wake");
    let review_loop = app.review_loop.as_mut().expect("the loop runs");
    review_loop.failed = review_loop.failed.and_then(|failed| failed.checked_sub(super::super::RETRY));
    assert!(app.poll_journal(), "after the pause");
    assert!(draw(&mut app, 80, 30).contains("Nobody yet: a pager rotation."));
}

#[test]
fn a_note_not_saved_in_a_thread_survives_a_reply_rewriting_the_thread() {
    let (mut app, journal) = commented();
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Use the admin panel.");
    app.poll_journal();
    let screen = draw(&mut app, 80, 30);
    // A sub-thread on a passage selected in the reply, in its box.
    drag_over(&mut app, &screen, "admin panel", 0);
    journal.state.borrow_mut().refused.push("comment");
    press(&mut app, KeyCode::Char('c'));
    app.handle_event(&Input::Paste("Which one?".into())).expect("typed");
    press(&mut app, KeyCode::Enter);
    app.poll_journal();
    journal.state.borrow_mut().agent_replies("rep_2", "c1", "And the runbook.");
    app.poll_journal();
    assert!(draw(&mut app, 80, 30).contains("And the runbook."), "the thread was drawn again");
    // c1's note, then its sub-thread's.
    let notes = app.open.store.notes();
    let bodies: Vec<&str> = notes.iter().map(|note| note.annotation.body.as_str()).collect();
    assert_eq!(bodies, ["Who watches at night?", "Which one?"], "the person's words are not lost");
    assert!(app.open.store.journal_unsaved(&notes[1].annotation.id), "its bubble says Not saved");
}

#[test]
fn a_folded_threads_bubble_counts_its_replies_rather_than_repeat_them() {
    let (mut app, journal) = commented();
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "Nobody yet: a pager rotation.");
    journal.state.borrow_mut().comments[0].resolved = true;
    app.poll_journal();
    let screen = draw(&mut app, 110, 30);
    assert!(screen.contains("\" \u{b7} 2 messages"), "folded: {screen}");
    assert!(screen.contains("\u{2502} 2 messages"), "{screen}");
    assert!(!screen.contains("Nobody yet"), "nor in the bubble: {screen}");
    assert!(screen.contains(" Resolved \u{256e}"), "the bubble's title says so: {screen}");
}

#[test]
fn under_the_loop_a_long_document_is_laid_out_whole_before_its_boxes() {
    let long = format!("{}The last words.\n", "A paragraph.\n\n".repeat(300));
    let journal = Rc::new(StandIn::default());
    journal.state.borrow_mut().comments.push(Comment::on_message(
        "c1",
        "m2",
        "The last words",
        "Why?",
        false,
    ));
    let mut app = super::last_app_with(&[("m2", &long)], true, RecordingDelivery::default());
    app.review_in_journal(Ok(Some(journal.clone())));
    app.poll_journal();
    draw(&mut app, 80, 30);
    // A row no block holds reads as a box's: none may be a block's still in the background.
    assert!(app.open.layout.is_complete());
}

#[test]
fn a_box_follows_its_list_item_when_the_list_is_joined_and_split_again() {
    let journal = Rc::new(StandIn::default());
    journal.state.borrow_mut().comments.push(Comment::on_message("c1", "m2", "two", "Why two?", false));
    let list = "Intro.\n\n- one\n- two\n- three\n\nAfter.\n";
    let mut app = super::last_app_with(&[("m2", list)], true, RecordingDelivery::default());
    app.review_in_journal(Ok(Some(journal.clone())));
    app.poll_journal();
    let box_after = |app: &mut App| {
        let screen = draw(app, 70, 30);
        let rows: Vec<&str> = screen.lines().collect();
        let row = |needle: &str| rows.iter().position(|row| row.contains(needle)).expect(needle);
        (row("\u{256d}") > row("\u{2219} two"), row("\u{256d}") > row("\u{2219} three"))
    };
    // Each item is a block: the box is under its own item, before the next one.
    assert_eq!(box_after(&mut app), (true, false));
    app.select_block(2);
    press(&mut app, KeyCode::Char('J'));
    assert_eq!(box_after(&mut app), (true, true), "under the whole list once it is one block");
    press(&mut app, KeyCode::Char('K'));
    assert_eq!(box_after(&mut app), (true, false), "under its item again");
}

#[test]
fn under_the_loop_a_line_of_the_document_takes_no_block_mark_nor_rows_selection() {
    let (mut app, journal) = commented();
    for key in ['a', 'd', 'V'] {
        press(&mut app, KeyCode::Char(key));
    }
    assert_eq!(journal.state.borrow().comments.len(), 1, "no note written");
    assert!(app.selection.is_none() && app.pending.is_none());
}

#[test]
fn a_comment_at_the_end_of_a_long_reply_is_found_at_opening_and_after_a_read() {
    let long = format!("{}Ship the **login page** by Friday.\n", "A paragraph.\n\n".repeat(300));
    let journal = Rc::new(StandIn::default());
    let c1 = Comment::on_message("c1", "m2", "Ship the login page by Friday", "Why Friday?", false);
    journal.state.borrow_mut().comments.push(c1);
    let mut app = super::last_app_with(&[("m2", &long)], true, RecordingDelivery::default());
    app.review_in_journal(Ok(Some(journal.clone())));
    let placed = |app: &App| app.open.store.placed().iter().any(|placed| placed.annotation.id == "c1");
    // Its words are past the rows laid out first: found in the whole text all the same.
    assert!(placed(&app), "at opening");
    journal.state.borrow_mut().agent_replies("rep_1", "c1", "The launch.");
    app.open.store.mark_journal_stale();
    assert!(app.poll_journal());
    assert!(placed(&app), "after the view is read again");
}

#[test]
fn under_the_loop_the_agent_picker_stays_shut_where_the_journal_sends() {
    use super::super::super::Mode;
    let (mut app, _journal) = commented();
    let agent = app.delivery.describe();
    // The journal sends each round to the session the review is of: no other agent takes it.
    press(&mut app, KeyCode::Char('P'));
    assert_eq!((app.mode == Mode::Browse, app.delivery.describe()), (true, agent));
    // A reply the journal does not keep (no id) is sent as it always was: the picker opens.
    let mut app = super::last_app_with(&[("", "Words.\n")], true, RecordingDelivery::default());
    app.review_in_journal(Ok(Some(Rc::new(StandIn::default()))));
    assert!(app.review_loop_runs() && !app.open.store.is_journal());
    press(&mut app, KeyCode::Char('P'));
    assert_eq!(app.mode, Mode::PickTarget);
}
