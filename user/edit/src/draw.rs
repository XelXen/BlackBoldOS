//! How the editor looks

use crate::buffer::{room, Buffer};
use crate::editor::{Ask, Editor, Question};
use crate::search::Search;
use crate::syntax::Class;
use crate::text::{pos, Pos};
use alloc::format;
use alloc::string::String;
use rt::screen::{Screen, Style, BOLD, DIM, UNDERLINE};

const NUMBERS: Style = Style::color(8);
/// line with the cursor
const HERE: u8 = 235;
const SELECTED: u8 = 24;
const FOUND: u8 = 58;
const BAR: Style = Style::PLAIN.on(237);
const ERROR: Style = Style::color(9);
const KEYS: &str = "^S save  ^F find  ^Z undo  ^C copy  ^V paste  F5 run  F1 help  ^Q quit";

fn style(class: Class) -> Style {
    match class {
        Class::Plain => Style::PLAIN,
        Class::Keyword => Style::color(5),
        Class::Constant => Style::color(3),
        Class::Builtin => Style::color(6),
        Class::Name => Style::color(4),
        Class::Text => Style::color(2),
        Class::Comment => Style::color(8),
    }
}

impl Editor {
    /// gives the place for the cursor
    pub fn draw(&mut self, screen: &mut Screen) -> Option<(usize, usize)> {
        screen.clear();
        let (columns, rows) = screen.size();
        let height = self.height();
        let searched = self.searched();
        let buffer = &mut self.buffers[self.current];
        let digits = format!("{}", buffer.text.lines().len()).len().max(3);
        // very small screens have better use for it
        let margin = if columns < 30 { 0 } else { digits + 2 };
        let width = columns.saturating_sub(margin).max(1);
        buffer.follow(width, height);
        let brackets = buffer.brackets();
        for y in 0..height.min(buffer.text.lines().len() - buffer.top) {
            let line = buffer.top + y;
            if margin > 0 {
                let look = match buffer.problem {
                    Some(problem) if problem == line => ERROR.with(BOLD),
                    _ if line == buffer.cursor.line => Style::PLAIN,
                    _ => NUMBERS,
                };
                screen.text(0, y, &format!("{:>digits$}", line + 1), look);
            }
            draw_line(buffer, line, (margin, y, width), searched.as_ref(), brackets, screen);
        }
        let x = margin + buffer.shown_at(buffer.cursor) - buffer.left;
        let cursor = (x, buffer.cursor.line - buffer.top);
        if rows >= 3 {
            self.draw_bar(screen, rows - 2);
        }
        if rows >= 2 {
            if let Some(cursor) = self.draw_last_line(screen, rows - 1) {
                return Some(cursor);
            }
        }
        Some(cursor)
    }

    fn draw_bar(&mut self, screen: &mut Screen, y: usize) {
        let columns = screen.size().0;
        (0..columns).for_each(|x| screen.set(x, y, ' ', BAR));
        let count = self.buffers.len();
        let number = self.current + 1;
        let b = self.buffer();
        let state = match (b.text.modified(), b.read_only) {
            (_, true) => " (read only)",
            (true, _) => " *",
            _ => "",
        };
        let x = screen.text(1, y, b.name(), BAR.with(BOLD));
        let x = screen.text(x, y, state, BAR);
        let selected = b.selected().map(|s| format!("{} selected   ", s.chars().count())).unwrap_or_default();
        let files = if count > 1 { format!("file {number} of {count}   ") } else { String::new() };
        let Pos { line, column } = b.cursor;
        let language = b.language.name();
        let right = format!("{selected}{files}{}:{}   {language} ", line + 1, column + 1);
        let start = columns.saturating_sub(right.chars().count());
        if start > x {
            screen.text(start, y, &right, BAR);
        }
    }

    /// a question, a message, or some useful keys
    fn draw_last_line(&mut self, screen: &mut Screen, y: usize) -> Option<(usize, usize)> {
        let columns = screen.size().0;
        let question = self.question.take();
        let cursor = question.as_ref().and_then(|q| self.draw_question(q, screen, y));
        self.question = question;
        let right = match (&self.message, &self.question) {
            (Some((message, bad)), None) => {
                screen.text(1, y, message, if *bad { ERROR } else { Style::PLAIN });
                None
            }
            (None, None) => {
                // only as many as fit
                let mut x = 1;
                for hint in KEYS.split("  ") {
                    if x + hint.len() < columns {
                        let (key, what) = hint.split_once(' ').unwrap_or((hint, ""));
                        x = screen.text(x, y, key, Style::PLAIN);
                        x = screen.text(x + 1, y, what, NUMBERS) + 2;
                    }
                }
                None
            }
            (Some((message, _)), Some(_)) => Some(message.clone()),
            (None, Some(Question { ask: Ask::Find(_), answer, .. })) if !answer.is_empty() => {
                let search = self.searched()?;
                let b = self.buffer();
                let at = b.selection().map_or(b.cursor, |(from, _)| from);
                Some(match search.count(&b.text, at) {
                    (0, _) => "not found".into(),
                    (all, before) => format!("{} of {all}", (before + 1).min(all)),
                })
            }
            _ => None,
        };
        if let Some(right) = right {
            let start = columns.saturating_sub(right.chars().count() + 1);
            if cursor.is_none_or(|(x, _)| x + 1 < start) {
                screen.text(start, y, &right, NUMBERS);
            }
        }
        cursor
    }

    fn draw_question(
        &mut self,
        question: &Question,
        screen: &mut Screen,
        y: usize,
    ) -> Option<(usize, usize)> {
        let name = self.buffer().name();
        let label = match &question.ask {
            Ask::Open => "open: ".into(),
            Ask::SaveAs(_) => "save as: ".into(),
            Ask::Line => "go to line: ".into(),
            Ask::Find(_) => "find: ".into(),
            Ask::Replace => "replace: ".into(),
            Ask::ReplaceWith(what) => format!("replace {what} with: "),
            Ask::Each { with, .. } if with.is_empty() => {
                "remove this one?  y yes  n no  a all of them  esc stop".into()
            }
            Ask::Each { with, .. } => format!("make this {with}?  y yes  n no  a all of them  esc stop"),
            Ask::Unsaved(_) => format!("save {name}?  y yes  n no  esc back to the text"),
            Ask::Overwrite { path, why, .. } => {
                format!("{} {why}. overwrite it?  y yes  n no", rt::fs::file_name(path))
            }
        };
        let x = screen.text(1, y, &label, Style::PLAIN.with(BOLD));
        let last = screen.size().0 - 1;
        if matches!(question.ask, Ask::Each { .. } | Ask::Unsaved(_) | Ask::Overwrite { .. }) {
            return Some(((x + 1).min(last), y));
        }
        // the end of a long answer is more interesting than its start
        let room = screen.size().0.saturating_sub(x + 1).max(1);
        let skip = (question.cursor + 1).saturating_sub(room);
        let look = if question.guess { Style::PLAIN.on(SELECTED) } else { Style::PLAIN };
        let shown: String = question.answer.iter().skip(skip).take(room).collect();
        screen.text(x, y, &shown, look);
        Some(((x + question.cursor - skip).min(last), y))
    }
}

fn draw_line(
    buffer: &mut Buffer,
    line: usize,
    (margin, y, width): (usize, usize, usize),
    searched: Option<&Search>,
    brackets: Option<[Pos; 2]>,
    screen: &mut Screen,
) {
    let classes = buffer.classes(line);
    let letters = buffer.text.line(line);
    let selection = buffer.selection();
    let selected =
        |column| selection.is_some_and(|(from, to)| from <= pos(line, column) && pos(line, column) < to);
    let here = line == buffer.cursor.line && selection.is_none();
    let mut found = searched.map(|s| s.in_line(letters, 0).map(|at| at..at + s.len())).unwrap_or(None);
    let mut x = 0;
    let mut put = |x: usize, c, style| {
        if x >= buffer.left && x < buffer.left + width {
            screen.set(margin + x - buffer.left, y, c, style);
        }
    };
    for (column, &c) in letters.iter().enumerate() {
        if x > buffer.left + width {
            break; // nobody sees the rest
        }
        if let (Some(place), Some(search)) = (&found, searched) {
            if column >= place.end {
                found = search.in_line(letters, column).map(|at| at..at + search.len());
            }
        }
        let mut look = style(classes[column]);
        if brackets.is_some_and(|b| b.contains(&pos(line, column))) {
            look = look.with(BOLD | UNDERLINE);
        }
        let background = match &found {
            _ if selected(column) => Some(SELECTED),
            Some(place) if place.contains(&column) => Some(FOUND),
            _ => None,
        };
        if let Some(background) = background {
            if background == FOUND || matches!(classes[column], Class::Comment | Class::Name) {
                look.fg = None; // hard to read on top of a color
            }
            look = look.on(background);
        } else if here {
            look = look.on(HERE);
        }
        let end = x + room(c, x);
        put(x, if c == '\t' { ' ' } else { c }, look);
        (x + 1..end).for_each(|x| put(x, ' ', look));
        x = end;
    }
    if selected(letters.len()) && x < buffer.left + width {
        put(x, ' ', Style::PLAIN.on(SELECTED)); // the line break
        x += 1;
    }
    if here {
        (x..buffer.left + width).for_each(|x| put(x, ' ', Style::PLAIN.on(HERE)));
    }
    // there is more behind the edges
    if buffer.left > 0 && !letters.is_empty() {
        put(buffer.left, '‹', NUMBERS.with(DIM));
    }
    if x > buffer.left + width {
        put(buffer.left + width - 1, '›', NUMBERS.with(DIM));
    }
}
