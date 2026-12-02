//! Drawing: header, optional tree, gutter + document, annotation rail, footer, and the
//! floating toolbar and compose box. Pure over `App` except for recording geometry for
//! hit-testing.

use plannotator_tui_schema::Kind;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::{App, Focus, GUTTER, Geometry, Mode, Selected, TOOLBAR, bubble, glyph, label};
use crate::gate::Gate;
use crate::keys::Action;
use crate::theme::palette;
use crate::ui::chips::chips;
use crate::ui::compose;

const RAIL_WIDTH: u16 = 36;
const RAIL_MIN_WIDTH: u16 = 28;
/// Below this the rail is dropped and annotations are only marked in the gutter.
const RAIL_MIN_TOTAL_WIDTH: u16 = 80;
const TREE_WIDTH: u16 = 28;
/// Below this the tree is hidden unless toggled on; Tab still reaches it.
pub(super) const TREE_MIN_TOTAL_WIDTH: u16 = 120;
/// The frame and the title of the field a comment, a reply or an edit is typed in, in its box
/// (`threads::field`): the text's colour, the terminal's own, with no tint.
pub(super) const FIELD: Style = Style::new();

pub(super) fn accent(kind: Kind) -> Color {
    match kind {
        Kind::Comment => palette().comment,
        Kind::LooksGood => palette().looks_good,
        Kind::Delete => palette().delete,
    }
}

/// The border of a note's bubble lit without the review loop: its kind's colour. Under the
/// loop a bubble lit, and its box, take its state's (`App::lit_bubble`).
pub(super) fn lit(kind: Kind) -> Style {
    Style::new().fg(accent(kind))
}

/// Painting precedence when annotations overlap a cell.
pub(super) fn priority(kind: Kind) -> u8 {
    match kind {
        Kind::Comment => 0,
        Kind::LooksGood => 1,
        Kind::Delete => 2,
    }
}

/// How a passage an annotation of `kind` is on is drawn: in the document's words, and in a
/// box's words for a sub-thread's.
pub(super) fn marked(kind: Kind) -> Style {
    match kind {
        Kind::Comment => Style::new().bg(palette().comment_bg),
        Kind::LooksGood => Style::new().bg(palette().approve_bg),
        Kind::Delete => Style::new().fg(palette().delete).add_modifier(Modifier::CROSSED_OUT | Modifier::DIM),
    }
}

impl App {
    pub(crate) fn draw(&mut self, frame: &mut Frame) {
        let area = self.viewport(frame.area());
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(self.header_height(area.width)),
            Constraint::Min(1),
            Constraint::Length(self.footer_height(area.width)),
        ])
        .areas(area);

        let show_tree = self.tree_shown(area.width) || (self.tree.is_some() && self.focus == Focus::Tree);
        let tree_width = if show_tree { TREE_WIDTH } else { 0 };
        // A hidden rail gives its columns to the text, which reflows below as on a resize.
        let rail_fits = area.width.saturating_sub(tree_width) >= RAIL_MIN_TOTAL_WIDTH;
        let rail_width = if self.rail_shown() && rail_fits {
            (area.width * 3 / 10).clamp(RAIL_MIN_WIDTH, RAIL_WIDTH)
        } else {
            0
        };
        // `[ui] doc_width` is the reading column: text wraps to it, and it sits centred in the
        // columns the tree and the rail leave. Only a cap that binds moves anything.
        let gap = u16::from(rail_width > 0);
        let room = body.width.saturating_sub(tree_width + GUTTER + gap + rail_width);
        let cap = self.ui.doc_width.max(20);
        let (margin, text, spare) = if self.ui.doc_width > 0 && room > cap {
            ((room - cap) / 2, Constraint::Length(cap), Constraint::Min(gap))
        } else {
            (0, Constraint::Min(20), Constraint::Length(gap))
        };
        let [tree, _margin, gutter, doc, _spare, rail] = Layout::horizontal([
            Constraint::Length(tree_width),
            Constraint::Length(margin),
            Constraint::Length(GUTTER),
            text,
            spare,
            Constraint::Length(rail_width),
        ])
        .areas(body);
        let old_height = self.geometry.doc.height;
        self.geometry = Geometry {
            screen: frame.area(),
            tree,
            doc,
            width: area.width,
            column_room: room,
            ..Geometry::default()
        };
        self.settle_layout_for_view();

        // A layout is at least one column wide, so an empty pane must not count as a resize.
        let layout_width = usize::from(doc.width).max(1);
        if self.open.layout.width != layout_width {
            self.open.layout.reflow(layout_width);
            self.clear_selection();
            self.scroll_by(0);
            // Clearing the selection can change the footer's height, so lay out again.
            return self.draw(frame);
        }
        if doc.height < old_height {
            self.keep_focus_in_view(old_height);
        }
        self.sync_threads();
        self.keep_field_in_view();

        self.draw_header(frame, header);
        if show_tree {
            // A resize may have changed the tree's height; keep the window in range.
            self.tree_scroll_by(0);
            self.draw_tree(frame, tree);
        }
        self.draw_document(frame, gutter, doc);
        self.draw_threads(frame.buffer_mut(), gutter, doc);
        if rail_width > 0 {
            self.draw_rail(frame, rail);
        }
        self.draw_footer(frame, footer);
        match &self.mode {
            Mode::Compose | Mode::Edit(_) | Mode::Reply(_) => self.draw_typed(frame),
            Mode::AttachImage(_) => {
                self.draw_compose(frame, " image path \u{b7} enter attaches \u{b7} esc cancels ");
            }
            Mode::Browse if self.pending.is_some() => self.draw_toolbar(frame),
            Mode::Pick => self.draw_pick(frame),
            Mode::FileSearch => self.draw_file_search(frame),
            Mode::Archive => self.draw_archive(frame),
            Mode::ReviewMenu => self.draw_review_menu(frame),
            Mode::PickTarget => self.draw_pi_picker(frame),
            Mode::Browse | Mode::ConfirmQuit | Mode::ConfirmClearAll | Mode::ConfirmLiveOn | Mode::Search => {
            }
        }
    }

    fn draw_tree(&self, frame: &mut Frame, area: Rect) {
        let Some(tree) = &self.tree else { return };
        let focused = self.focus == Focus::Tree;
        let border =
            if focused { Style::new().fg(palette().accent) } else { Style::new().fg(Color::DarkGray) };
        let block = Block::default().borders(Borders::RIGHT).border_style(border);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let open_path = match &self.open.source.provenance {
            plannotator_tui_schema::Provenance::File { path } => Some(path.as_path()),
            _ => None,
        };
        let lines: Vec<Line<'static>> = tree
            .rows
            .iter()
            .enumerate()
            .skip(self.tree_scroll)
            .take(usize::from(inner.height))
            .map(|(i, row)| {
                let indent = "  ".repeat(row.depth);
                let name = if row.is_dir {
                    let arrow = if row.expanded { "\u{25be}" } else { "\u{25b8}" };
                    format!("{indent}{arrow} {}/", row.name)
                } else {
                    format!("{indent}{}", row.name)
                };
                let mut style = if row.is_dir { Style::new().dim() } else { Style::new() };
                if open_path == Some(row.path.as_path()) {
                    style = style.bold().fg(palette().accent);
                }
                let row_bg = (focused && i == self.tree_cursor).then(|| palette().block_bg);
                if let Some(bg) = row_bg {
                    style = style.bg(bg);
                }
                // Name on the left, annotation count right-aligned; nothing shown at zero.
                let count = if row.annotations > 0 { row.annotations.to_string() } else { String::new() };
                let width = usize::from(inner.width);
                let name: String = name.chars().take(width.saturating_sub(count.len() + 2)).collect();
                let pad = width.saturating_sub(1 + name.chars().count() + count.len());
                let with_bg = |s: Style| row_bg.map_or(s, |bg| s.bg(bg));
                Line::from(vec![
                    Span::styled(format!(" {name}"), style),
                    Span::styled(" ".repeat(pad), with_bg(Style::new())),
                    Span::styled(count, with_bg(Style::new().fg(palette().comment))),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn draw_document(&self, frame: &mut Frame, gutter: Rect, doc: Rect) {
        let placed = self.open.store.placed();
        // The places whose quote is gone: their rows marked in the gutter, grey, as the passage
        // is not there to highlight (`plannotator_tui_schema::place`).
        let kept_places: Vec<std::ops::Range<usize>> =
            self.open.store.kept_places().into_iter().map(|(place, _)| place.range.clone()).collect();
        let doc_focused = self.focus == Focus::Document;
        // The selected unit's rows: a block's, or none here when it is a stop of the boxes
        // (`unit`), drawn selected by the same code there.
        let selected = self.unit_rows(&self.selected_unit());
        let buf = frame.buffer_mut();

        for y in 0..doc.height {
            let row_index = self.scroll + usize::from(y);
            let (Some(row), Some(line)) =
                (self.open.layout.row(row_index), self.open.layout.drawn_line(row_index))
            else {
                continue;
            };
            let screen_y = doc.y + y;
            buf.set_line(doc.x, screen_y, &line, doc.width);
            let on_selected = self.mark_selected(buf, (gutter, doc), (row_index, screen_y), &selected);

            let mut row_has_annotation = false;
            let cells = &row.cells;
            for (col, cell) in cells.iter().enumerate().take(usize::from(doc.width)) {
                // A cell with no source byte, such as the space a soft line break is drawn as
                // between two sentences, is marked as the passage it lies inside: the one that
                // holds the source bytes on both sides of it on the row.
                let bounds = cell.map(|offset| (offset, offset)).or_else(|| {
                    let before = cells.iter().take(col).rev().find_map(|cell| *cell);
                    let after = cells.iter().skip(col + 1).find_map(|cell| *cell);
                    before.zip(after)
                });
                let kind = bounds.and_then(|(before, after)| {
                    placed
                        .iter()
                        .filter(|p| p.range.contains(&before) && p.range.contains(&after))
                        .map(crate::store::Placed::kind)
                        .max_by_key(|&k| priority(k))
                });
                let Some(kind) = kind else { continue };
                row_has_annotation = true;
                buf.set_style(Rect { x: doc.x + col as u16, y: screen_y, width: 1, height: 1 }, marked(kind));
            }

            // Search matches paint over the annotation tints, in a colour of their own, and
            // under the selection and the cursor.
            if let Some(styles) = self.search_styles(&row.cells) {
                for (col, style) in styles.iter().enumerate().take(usize::from(doc.width)) {
                    if let Some(style) = style {
                        buf.set_style(
                            Rect { x: doc.x + col as u16, y: screen_y, width: 1, height: 1 },
                            *style,
                        );
                    }
                }
            }

            if let Some(cols) = self.selection.and_then(|s| s.columns_on(row_index, row.cells.len().max(1))) {
                let start = cols.start.min(usize::from(doc.width)) as u16;
                let end = cols.end.min(usize::from(doc.width)) as u16;
                if end > start {
                    let rect = Rect { x: doc.x + start, y: screen_y, width: end - start, height: 1 };
                    buf.set_style(rect, palette().selection);
                }
            }

            // Keyboard cursor, visible while roaming or selecting with the keyboard.
            if doc_focused
                && (self.roam || self.selection.is_some_and(|s| s.dragging))
                && row_index == self.cursor.0
            {
                let x = doc.x + (self.cursor.1.min(usize::from(doc.width).saturating_sub(1))) as u16;
                buf.set_style(Rect { x, y: screen_y, width: 1, height: 1 }, palette().cursor);
            }

            if !on_selected {
                let in_place = row
                    .cells
                    .iter()
                    .flatten()
                    .any(|offset| kept_places.iter().any(|range| range.contains(offset)));
                let marker = if row_has_annotation {
                    Span::styled("▍", Style::new().fg(palette().comment))
                } else if in_place {
                    Span::styled("▍", Style::new().fg(palette().idle_fg))
                } else {
                    Span::raw(" ")
                };
                buf.set_span(gutter.x, screen_y, &marker, 1);
            }
        }
    }

    /// Screen position for a floating widget anchored at the pending selection: one row
    /// above its first row when there is room, else just below its last row.
    fn float_origin(&self, height: u16, width: u16) -> Option<Rect> {
        let pending = self.pending.as_ref()?;
        let doc = self.geometry.doc;
        let (row, col) = pending.at;
        if row < self.scroll || row >= self.scroll + usize::from(doc.height) {
            return None;
        }
        let screen_row = doc.y + (row - self.scroll) as u16;
        let width = width.min(doc.width);
        let x = (doc.x + col as u16).min(doc.right().saturating_sub(width));
        let y = if screen_row >= doc.y + height {
            screen_row - height
        } else {
            let last_row = self.selection.map_or(row, |s| s.ordered().1.0);
            let below = doc.y + last_row.saturating_sub(self.scroll) as u16 + 1;
            below.min(doc.bottom().saturating_sub(height))
        };
        Some(Rect { x, y, width, height })
    }

    fn draw_toolbar(&mut self, frame: &mut Frame) {
        let labels: Vec<String> = TOOLBAR
            .iter()
            .map(|(g, l, a, _)| match self.keys.hint(*a) {
                key if key.is_empty() => format!(" {g} {l} "),
                key => format!(" {g} {l} ({key}) "),
            })
            .collect();
        let width: u16 = labels.iter().map(|l| l.width() as u16).sum::<u16>() + 1;
        let Some(rect) = self.float_origin(1, width) else { return };
        frame.render_widget(Clear, rect);
        let buf = frame.buffer_mut();
        buf.set_style(rect, Style::new().bg(palette().toolbar_bg));
        let mut x = rect.x + 1;
        let mut spans = [0..0, 0..0, 0..0];
        for ((label, item), span) in labels.iter().zip(TOOLBAR.iter()).zip(spans.iter_mut()) {
            let w = label.width() as u16;
            let style = Style::new().fg(chips().toolbar(item.3)).bg(palette().toolbar_bg).bold();
            buf.set_span(x, rect.y, &Span::styled(label.as_str(), style), w);
            *span = x..x + w;
            x += w;
        }
        self.geometry.toolbar = Some((rect, spans));
    }

    /// What is typed, as the compose box's title names it.
    fn compose_verb(&self) -> &'static str {
        let general = self.pending.as_ref().is_some_and(|pending| matches!(pending.on, Selected::Document));
        match &self.mode {
            Mode::Reply(_) => "Reply",
            Mode::Edit(_) => "Edit",
            Mode::Compose if general => "General comment",
            _ => "Comment",
        }
    }

    /// The compose box title, or its discard question.
    fn compose_title(&self, verb: &str) -> String {
        self.compose.heading(verb, self.shift_enter, &self.keys)
    }

    /// The titles of the field typed in a box (`threads::field`), from the compose box's
    /// (`compose_title`): what is typed, on its top edge; the rest, its keys or the discard
    /// question's answers, on its bottom edge.
    pub(in crate::app) fn compose_titles(&self) -> (String, String) {
        let title = self.compose_title(self.compose_verb());
        match title.trim().split_once(" \u{b7} ") {
            Some((head, rest)) => (format!(" {head} "), format!(" {rest} ")),
            None => (title, String::new()),
        }
    }

    /// The compose box: in the box the person types about, when there is one
    /// (`threads::field`), else floating.
    fn draw_typed(&mut self, frame: &mut Frame) {
        if let Some(field) = self.typed_field() {
            self.draw_field(frame, field);
        } else {
            let title = self.compose_title(self.compose_verb());
            self.draw_compose(frame, &title);
        }
    }

    /// What the person types over the rows of its field, in the box it is about
    /// (`threads::field`), `field` as `typed_field` gives it: the rows of it in view, the words
    /// wrapped to the field's.
    fn draw_field(&self, frame: &mut Frame, (first, rows, left): (usize, usize, usize)) {
        let doc = self.geometry.doc;
        let view = self.scroll..self.scroll + usize::from(doc.height);
        let shown = first.max(view.start)..(first + rows).min(view.end);
        if shown.is_empty() {
            return;
        }
        let width = usize::from(doc.width).saturating_sub(2 * left);
        let words = Rect {
            x: doc.x + left as u16,
            y: doc.y + (shown.start - self.scroll) as u16,
            width: width as u16,
            height: shown.len() as u16,
        };
        self.compose_words(frame, words, width);
    }

    /// The comment's words wrapped to `wrap` columns, in `area`'s rows: when it is taller, the
    /// rows past them scroll so the cursor's row is in view; the cursor on it.
    fn compose_words(&self, frame: &mut Frame, area: Rect, wrap: usize) {
        let (lines, cursor_row, cursor_col) = self.compose.wrapped(wrap);
        let rows = usize::from(area.height).max(1);
        let scroll = cursor_row.saturating_sub(rows - 1);
        for (i, line) in lines.iter().skip(scroll).take(rows).enumerate() {
            let row = Rect { y: area.y + i as u16, height: 1, ..area };
            frame.render_widget(Paragraph::new(Line::from(line.clone())), row);
        }
        let cursor_x = area.x + cursor_col as u16;
        let cursor_y = area.y + (cursor_row - scroll) as u16;
        frame.set_cursor_position((cursor_x.min(area.right().saturating_sub(1)), cursor_y));
    }

    /// `[ui] comment_width`, raised to where the title still fits on the box's two borders.
    fn compose_width(&self) -> u16 {
        self.ui.comment_width.max(38)
    }

    /// The columns the compose box wraps to: the field's in a box (`draw_field`); else as last
    /// drawn or, for keys that arrive before its first frame, as configured.
    pub(super) fn compose_wrap(&self) -> usize {
        if let Some((_, _, left)) = self.typed_field() {
            return usize::from(self.geometry.doc.width).saturating_sub(2 * left);
        }
        match self.geometry.compose_wrap {
            0 => usize::from(self.compose_width().saturating_sub(compose::CHROME)),
            drawn => drawn,
        }
    }

    /// The compose box: at the pending selection when there is one, else over the rail
    /// bubble being edited, else centered. `[ui] comment_width` caps its width; a narrower
    /// pane narrows it further.
    fn compose_rect(&self, area: Rect, height: u16) -> Rect {
        let width = self.compose_width();
        self.float_origin(height, width).or_else(|| self.edit_origin(height, width)).unwrap_or_else(|| {
            let area = self.viewport(area);
            let width = width.min(area.width);
            Rect { x: area.x + (area.width - width) / 2, y: area.y + area.height / 2, width, height }
        })
    }

    fn draw_compose(&mut self, frame: &mut Frame, title: &str) {
        let width = self.compose_rect(frame.area(), 1).width;
        let wrap_width = usize::from(width.saturating_sub(compose::CHROME));
        self.geometry.compose_wrap = wrap_width;
        let rect = self.compose_rect(frame.area(), compose::height(&self.compose, wrap_width));
        compose::draw(frame, rect, &self.compose, title);
    }

    fn edit_origin(&self, height: u16, width: u16) -> Option<Rect> {
        let (Mode::Edit(id) | Mode::AttachImage(id) | Mode::Reply(id)) = &self.mode else { return None };
        let (rect, _) = self.geometry.bubbles.iter().find(|(_, bubble_id)| bubble_id == id)?;
        let area = self.geometry.doc.union(*rect);
        let x = rect.right().saturating_sub(width).max(area.x);
        Some(Rect { x, y: rect.y, width: width.min(area.width), height })
    }

    /// The notes' bubbles. Under the review loop they stack from the top, in the document's
    /// order, a sub-thread's after its thread's note, as the column of Plannotator's screens
    /// lists its comments, and the ones lit are the boxes lit (`lit_notes`): the current note's,
    /// which the keys act on, in the rail or in a box at any depth, every comment of the
    /// selected block on a line of the document, not the sub-threads under them, each in its
    /// state's colour; its title says what the head of its box says, and under its words, what
    /// its box holds (`threads::bubble_title`, `threads::held`). Without it each sits level with
    /// its passage, as it always did, and every note on the selected block is lit, one that covers
    /// it from a block before included.
    fn draw_rail(&mut self, frame: &mut Frame, rail: Rect) {
        let view_end = self.scroll + usize::from(rail.height);
        let rail_focused = self.focus == Focus::Rail;
        // Under the review loop the replies are under the passage, in a box or a folded line.
        let in_loop = self.open.store.is_journal();
        let inner_width = usize::from(rail.width.saturating_sub(4));
        // Under the review loop the bubbles are stacked from the top, one blank row above them.
        let top = u16::from(in_loop);
        let mut next_y = rail.y + top;
        let notes = self.open.store.notes();
        // The bubbles lit are the boxes lit (`lit_notes`): in a box, a sub-thread's alone, though
        // its note is on its thread's block.
        let lit_notes = if in_loop { self.lit_notes() } else { Vec::new() };
        let first_lit = notes.iter().position(|p| lit_notes.contains(&p.annotation.id));
        let held = |placed: &crate::store::Placed<'_>| in_loop.then(|| self.held(placed));
        let lines_of = |placed: &crate::store::Placed<'_>| {
            bubble::lines(placed.annotation, label(placed.kind()), inner_width, held(placed).as_deref())
        };
        let first = if in_loop {
            first_stacked(&notes, first_lit, rail.height.saturating_sub(top), |placed| {
                lines_of(placed).len() + 2
            })
        } else {
            0
        };
        let mut bubbles = Vec::new();
        for (index, placed) in notes.iter().enumerate().skip(first) {
            let Some(block) = self.open.doc.block_containing(placed.range.start) else { continue };
            let y = if in_loop {
                next_y
            } else {
                let Some(rendered) = self.open.layout.blocks.get(block) else { continue };
                let anchor_row =
                    self.open.layout.first_row_in_range(block, placed.range).unwrap_or(rendered.first_row);
                if anchor_row + 1 < self.scroll.saturating_sub(2)
                    || anchor_row >= view_end
                    || next_y >= rail.bottom()
                {
                    continue;
                }
                let anchored_y = rail.y + anchor_row.saturating_sub(self.scroll) as u16;
                anchored_y.max(next_y)
            };
            let kind = placed.kind();
            let lines = lines_of(placed);
            let height = (lines.len() as u16 + 2).min(rail.bottom().saturating_sub(y));
            if height < 3 {
                break;
            }
            // A note lights up from any block it covers, not only the one it starts in.
            let highlighted = if in_loop {
                lit_notes.contains(&placed.annotation.id)
            } else if rail_focused {
                index == self.rail_cursor
            } else {
                self.open.doc.overlaps(self.selected, placed.range)
            };
            // Lit as the box of the same note is (`threads`): under the review loop, in its
            // state's colour.
            let border = match (highlighted, in_loop) {
                (true, true) => self.lit_bubble(&placed.annotation.id),
                (true, false) => lit(kind),
                (false, _) => Style::new().fg(Color::DarkGray),
            };
            let border = if rail_focused && index == self.rail_cursor { border.bold() } else { border };
            let bubble =
                Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(border);
            // Under the review loop the bubble's top edge says what the head of its box says.
            let bubble = if in_loop { bubble } else { bubble.title(self.bubble_title_off_loop(placed)) };
            let rect = Rect { x: rail.x, y, width: rail.width, height };
            let inner = bubble.inner(rect);
            frame.render_widget(bubble, rect);
            if in_loop {
                let top = self.bubble_title(placed, usize::from(rect.width), border);
                frame.buffer_mut().set_line(rect.x, rect.y, &top, rect.width);
            }
            let text_area = Rect { x: inner.x + 1, width: inner.width.saturating_sub(1), ..inner };
            frame.render_widget(Paragraph::new(lines), text_area);
            bubbles.push((rect, placed.annotation.id.clone()));
            next_y = y + height;
        }
        self.geometry.bubbles = bubbles;
    }

    /// A note's bubble title without the review loop, as it always was: its kind's glyph, the
    /// tail of its id, its author when named, its images, and in a file's review whether it was
    /// sent, in its kind's colour.
    fn bubble_title_off_loop(&self, placed: &crate::store::Placed<'_>) -> Line<'static> {
        let kind = placed.kind();
        let sent = if self.is_file_review() && !self.open.store.is_pending(placed.annotation) {
            " \u{b7} sent"
        } else {
            ""
        };
        let images = match placed.annotation.plannotator_tui.images.len() {
            0 => String::new(),
            1 => " \u{b7} 1 image".to_owned(),
            n => format!(" \u{b7} {n} images"),
        };
        let from = match &placed.annotation.author_name {
            Some(name) => format!(" \u{b7} {name}"),
            None => String::new(),
        };
        let words = format!(" {} {}{from}{images}{sent} ", glyph(kind), short_id(&placed.annotation.id));
        Line::from(Span::styled(words, Style::new().fg(accent(kind))))
    }

    fn draw_footer(&mut self, frame: &mut Frame, mut area: Rect) {
        if self.mode == Mode::ConfirmQuit {
            // The question owns the footer: the browse help would name keys that are not
            // live while it is up.
            let answers = [(Action::Yes, "send"), (Action::No, "quit"), (Action::Back, "cancel")]
                .into_iter()
                .filter_map(|(action, label)| self.keys.labelled(action, label))
                .collect::<Vec<_>>()
                .join(" · ");
            let question =
                format!(" send feedback to {} before quitting? {answers}", self.delivery.describe());
            frame.render_widget(Paragraph::new(Line::from(Span::raw(question).bold())), area);
            return;
        }
        if self.mode == Mode::Search {
            self.draw_search_prompt(frame, area);
            return;
        }
        if self.mode == Mode::ConfirmClearAll {
            let answers = [(Action::Yes, "clear"), (Action::No, "cancel")]
                .into_iter()
                .filter_map(|(action, label)| self.keys.labelled(action, label))
                .collect::<Vec<_>>()
                .join(" · ");
            let question =
                format!(" clear all {} annotation(s) on current document? {answers}", self.open.store.len());
            frame.render_widget(Paragraph::new(Line::from(Span::raw(question).bold())), area);
            return;
        }
        if self.mode == Mode::ConfirmLiveOn {
            let answers = [(Action::Yes, "live mode"), (Action::No, "cancel")]
                .into_iter()
                .filter_map(|(action, label)| self.keys.labelled(action, label))
                .collect::<Vec<_>>()
                .join(" \u{b7} ");
            let waiting = self.live_mode_drafts();
            let question =
                format!(" {waiting} draft(s) go now, then every new note as it is saved \u{b7} {answers}");
            frame.render_widget(Paragraph::new(Line::from(Span::raw(question).bold())), area);
            return;
        }
        let (text, hint_rows) = self.footer_text(area.width);
        // A pane too short for any footer has no row to put the button on.
        if let Some(label) = self.undo_label().filter(|_| area.height > 0) {
            let width = (label.width() as u16).min(area.width);
            let y = area.bottom().saturating_sub(1);
            let rect = Rect { x: area.right() - width, y, width, height: 1 };
            frame
                .render_widget(Paragraph::new(label.as_str()).style(Style::new().fg(palette().accent)), rect);
            self.geometry.undo_button = Some(rect);
            area.width = area.width.saturating_sub(width);
        }
        if self.draw_loop_help(frame, area, &text) {
            return;
        }
        // Paired from the bottom, so a pane too short for every row keeps the one with the text.
        for (index, (hints, y)) in hint_rows.iter().rev().zip((area.y..area.bottom()).rev()).enumerate() {
            let row = Rect { y, height: 1, ..area };
            let hints = if hints.is_empty() { String::new() } else { format!("{hints} ") };
            let help_area = if index == 0 {
                let [text_area, help_area] =
                    Layout::horizontal([Constraint::Min(0), Constraint::Length(hints.width() as u16)])
                        .areas(row);
                frame.render_widget(Paragraph::new(Line::from(Span::raw(text.as_str()).dim())), text_area);
                help_area
            } else {
                row
            };
            frame
                .render_widget(Paragraph::new(Line::from(Span::raw(hints).dim()).right_aligned()), help_area);
        }
    }

    /// The footer's rows at `width`; the questions that take it over need one.
    fn footer_height(&self, width: u16) -> u16 {
        if matches!(self.mode, Mode::ConfirmQuit | Mode::ConfirmClearAll | Mode::ConfirmLiveOn | Mode::Search)
        {
            return 1;
        }
        self.footer_text(width).1.len() as u16
    }

    /// The button that undoes a finished review, as drawn at the end of the footer.
    fn undo_label(&self) -> Option<String> {
        if self.mode != Mode::Browse || self.undo_archive.is_empty() {
            return None;
        }
        let label = self.keys.labelled(Action::UndoFinish, "Undo finish");
        Some(format!(" {} ", label.as_deref().unwrap_or("Undo finish")))
    }

    /// The footer's left text and its key hints in rows; the last row sits beside the text.
    fn footer_text(&self, viewport_width: u16) -> (String, Vec<String>) {
        let orphans = self.open.store.orphans();
        // The status leads: it is the transient half of the line, and the name and counters
        // it pushes right are on screen for the whole session anyway.
        let mut parts: Vec<String> = self.status.iter().cloned().collect();
        parts.extend(self.search_label());
        parts.extend([
            self.open.source.name.clone(),
            format!(
                "{} annotations{}",
                self.open.store.len(),
                if orphans > 0 { format!(" ({orphans} orphaned)") } else { String::new() }
            ),
            match &self.pending {
                Some(p) => {
                    let chars = match &p.on {
                        Selected::Source(range) => {
                            self.open.doc.source.get(range.clone()).map_or(0, |s| s.chars().count())
                        }
                        Selected::Passage(passage) => passage.on.quote.chars().count(),
                        Selected::Document => 0,
                    };
                    format!("selected {chars} chars")
                }
                None if self.open.doc.blocks.is_empty() => "empty document".to_owned(),
                None => format!("block {}/{}", self.selected + 1, self.open.doc.blocks.len()),
            },
        ]);
        if self.notes_rail.closed() {
            parts.push(match self.keys.hint(Action::ToggleNotes) {
                key if key.is_empty() => "notes hidden".to_owned(),
                key => format!("notes hidden: {key} shows them"),
            });
        } else if self.rail_shown() && viewport_width < RAIL_MIN_TOTAL_WIDTH {
            parts.push("rail hidden: widen to ≥80 cols".into());
        }
        let text = format!(" {}", parts.join(" · "));
        // Under the review loop the key help is one row, beside the text (`draw_loop_help`).
        if self.loop_help().is_some() {
            return (text, vec![String::new()]);
        }
        let undo = self.undo_label().map_or(0, |label| label.width());
        // One column stays free after the hints, and one between them and the text.
        let width = usize::from(viewport_width).saturating_sub(undo + 1);
        let beside_text = width.saturating_sub(text.width() + 1);
        (text, crate::ui::hints::flow(&self.footer_help(), width, beside_text))
    }

    /// Under the review loop, the footer's one row: `text`, then what the selection lets the
    /// keys do and, past a `|`, the keys that do not change with it (`journal::help`), each key
    /// in the key colour and what it does dim. The status must stay readable at any width, so
    /// the key help yields columns to it (and is clipped) rather than the other way round.
    /// Whether the loop drew it.
    fn draw_loop_help(&self, frame: &mut Frame, area: Rect, text: &str) -> bool {
        let Some(groups) = self.loop_help() else { return false };
        let key = Style::new().fg(palette().key);
        let mut spans: Vec<Span<'static>> = Vec::new();
        for (index, group) in groups.into_iter().filter(|group| !group.is_empty()).enumerate() {
            if index > 0 {
                spans.push(Span::raw(" | ").dim());
            }
            for (position, hint) in group.into_iter().enumerate() {
                if position > 0 {
                    spans.push(Span::raw(" \u{b7} ").dim());
                }
                spans.push(Span::styled(hint.keys, key));
                if let Some(label) = hint.label {
                    spans.push(Span::raw(format!(" {label}")).dim());
                }
            }
        }
        if !spans.is_empty() {
            spans.push(Span::raw(" ").dim());
        }
        let help = Line::from(spans);
        let status_width = self.status.as_ref().map_or(0, |s| s.width() + 1) as u16;
        let help_width = (help.width() as u16).min(area.width.saturating_sub(status_width.max(10)));
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Min(10), Constraint::Length(help_width)]).areas(area);
        frame.render_widget(Paragraph::new(Line::from(Span::raw(text.to_owned()).dim())), left_area);
        frame.render_widget(Paragraph::new(help.right_aligned()), right_area);
        true
    }

    /// `down` and `up`'s first keys run together, as the hints show them: `j/k`; none when
    /// both are unbound.
    pub(super) fn up_down_hint(&self) -> Option<String> {
        let keys: Vec<String> = [Action::Down, Action::Up]
            .map(|action| self.keys.hint(action))
            .into_iter()
            .filter(|k| !k.is_empty())
            .collect();
        (!keys.is_empty()).then(|| keys.join("/"))
    }

    /// The key help for the focused pane, in the user's keys, without the review loop's
    /// (`journal::help`).
    fn footer_help(&self) -> Vec<String> {
        // A text box takes every key and its border names the ones it answers.
        if matches!(self.mode, Mode::Compose | Mode::Edit(_) | Mode::Reply(_) | Mode::AttachImage(_)) {
            return Vec::new();
        }
        // Each hint names its action's first key; an unbound action drops out of the line.
        let key = |action, label| self.keys.labelled(action, label);
        let bare = |hint: String| (!hint.is_empty()).then_some(hint);
        let up_down = self.up_down_hint();
        let tab = bare(self.keys.hint(Action::CycleFocus));
        // `send-and-close` is bound only in a reply review, so only a reply review names it.
        let send_and_close =
            if self.is_file_review() { None } else { key(Action::SendAndClose, "send+quit") };
        let quit = [send_and_close, key(Action::Quit, "quit")];
        let approve = (self.gate == Gate::Approve).then(|| key(Action::Approve, "approve")).flatten();
        // The image keys act on the current note; removing is offered only when it has one.
        let note = self.current_note();
        let has_images = note.as_deref().is_some_and(|id| self.open.store.has_images(id));
        let remove_image = has_images.then(|| key(Action::RemoveImage, "remove image")).flatten();
        // One hint for both: the footer has to fit 80 columns.
        let marks = [Action::LooksGood, Action::Delete]
            .map(|action| self.keys.hint(action))
            .into_iter()
            .filter(|hint| !hint.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        let marks = bare(marks).map(|keys| format!("{keys} mark"));
        // While a search is shown its steps lead, and its Esc clears it; `/` starts one
        // otherwise.
        let search_steps = self.has_search().then(|| {
            let keys = [Action::NextMatch, Action::PreviousMatch]
                .map(|action| self.keys.hint(action))
                .into_iter()
                .filter(|hint| !hint.is_empty())
                .collect::<Vec<_>>()
                .join("/");
            bare(keys).map(|keys| format!("{keys} match"))
        });
        let search_steps = search_steps.flatten();
        let clear_search = self.has_search().then(|| key(Action::Back, "clear search")).flatten();
        let help: Vec<Option<String>> = match self.focus {
            _ if self.pending.is_some() => vec![
                key(Action::LooksGood, "looks good"),
                key(Action::Comment, "comment"),
                key(Action::Delete, "delete"),
                (!self.ui.copy_on_select).then(|| key(Action::CopySelection, "copy")).flatten(),
                key(Action::Back, "clear"),
            ],
            Focus::Tree => vec![
                up_down,
                key(Action::Confirm, "open"),
                key(Action::ToggleHidden, "hidden"),
                key(Action::Send, "send"),
                approve,
                key(Action::ToggleTree, "hide"),
                key(Action::Quit, "quit"),
            ],
            Focus::Rail => [
                up_down,
                key(Action::Edit, "edit"),
                key(Action::Remove, "remove"),
                key(Action::AttachImage, "image"),
                remove_image,
                key(Action::ToggleNotes, "hide"),
                tab,
            ]
            .into_iter()
            .chain(quit)
            .collect(),
            Focus::Document if self.roam => [
                bare(self.keys.directions_hint()).map(|keys| format!("{keys} move")),
                key(Action::Visual, "select"),
                key(Action::Comment, "comment"),
                key(Action::Back, "blocks"),
            ]
            .into_iter()
            .chain(quit)
            .collect(),
            Focus::Document => [
                search_steps,
                clear_search,
                key(Action::MoveCursor, "move"),
                key(Action::Visual, "select"),
                key(Action::Comment, "comment"),
                marks,
                note.is_some().then(|| key(Action::AttachImage, "image")).flatten(),
                remove_image,
                key(Action::Send, "send"),
                approve,
                (!self.has_search()).then(|| key(Action::Search, "search")).flatten(),
                tab,
            ]
            .into_iter()
            .chain(quit)
            .collect(),
        };
        // Quick Open works from any pane of a folder review, so every pane's help names it,
        // last.
        let find =
            if self.tree.is_some() && self.pending.is_none() { key(Action::QuickOpen, "find") } else { None };
        help.into_iter().chain([find]).flatten().collect()
    }
}

/// The first of the stacked bubbles drawn: the top one, unless the first of those lit
/// (`first_lit`, by its place in `notes`) would be cut; then the rail scrolls only as far as
/// shows it whole. `tall` is a bubble's height, its edges with it.
fn first_stacked(
    notes: &[crate::store::Placed<'_>],
    first_lit: Option<usize>,
    height: u16,
    tall: impl Fn(&crate::store::Placed<'_>) -> usize,
) -> usize {
    let mut first = first_lit.unwrap_or(0).min(notes.len().saturating_sub(1));
    let mut used = notes.get(first).map_or(0, &tall);
    while let Some(above) = first.checked_sub(1).and_then(|index| notes.get(index)) {
        used += tall(above);
        if used > usize::from(height) {
            break;
        }
        first -= 1;
    }
    first
}

/// The tail of an id, enough to tell bubbles apart: `anno_…F0123` → `F0123`.
pub(super) fn short_id(id: &str) -> String {
    let tail: Vec<char> = id.chars().rev().take(5).collect();
    tail.into_iter().rev().collect()
}
