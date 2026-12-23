//! The text of a file, and every change to it so that it can be undone

use alloc::string::String;
use alloc::vec::Vec;

/// a place between two letters, both numbers start at 0
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub line: usize,
    pub column: usize,
}

pub fn pos(line: usize, column: usize) -> Pos {
    Pos { line, column }
}

/// changes of the same kind that follow each other are undone together
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Typing,
    Erasing,
    /// always on its own
    Other,
}

struct Change {
    at: Pos,
    old: String,
    new: String,
}

struct Step {
    /// where the cursor was
    before: Pos,
    after: Pos,
    changes: Vec<Change>,
}

pub struct Text {
    lines: Vec<Vec<char>>,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// this many steps lead to what is on the disk. None: there is no way back
    saved: Option<usize>,
    /// a change of this kind at this place belongs to the last step
    open: Option<(Kind, Pos)>,
    /// first line that is different since the last call of `take_changed`
    changed: usize,
}

/// where something that starts at `at` ends
fn end_of(at: Pos, text: &str) -> Pos {
    match text.rfind('\n') {
        None => pos(at.line, at.column + text.chars().count()),
        Some(last) => pos(at.line + text.matches('\n').count(), text[last + 1..].chars().count()),
    }
}

impl Text {
    pub fn new(content: &str) -> Text {
        let lines = content.split('\n').map(|line| line.chars().collect()).collect();
        Text { lines, done: Vec::new(), undone: Vec::new(), saved: Some(0), open: None, changed: 0 }
    }

    /// there is always at least one
    pub fn lines(&self) -> &[Vec<char>] {
        &self.lines
    }

    pub fn line(&self, line: usize) -> &[char] {
        &self.lines[line]
    }

    pub fn last_line(&self) -> usize {
        self.lines.len() - 1
    }

    pub fn end(&self) -> Pos {
        pos(self.last_line(), self.lines[self.last_line()].len())
    }

    /// the closest place that really exists
    pub fn clamp(&self, at: Pos) -> Pos {
        let line = at.line.min(self.last_line());
        pos(line, at.column.min(self.lines[line].len()))
    }

    pub fn part(&self, from: Pos, to: Pos) -> String {
        let mut part = String::new();
        for line in from.line..=to.line {
            let letters = &self.lines[line];
            let start = if line == from.line { from.column } else { 0 };
            let end = if line == to.line { to.column } else { letters.len() };
            part.extend(&letters[start..end]);
            if line < to.line {
                part.push('\n');
            }
        }
        part
    }

    // ---- changes ----

    /// everything that is replaced from here to `end` is one step
    pub fn begin(&mut self, kind: Kind, cursor: Pos) {
        let more = kind != Kind::Other && self.open == Some((kind, cursor));
        // what was saved has to stay a step of its own
        if !more || self.saved == Some(self.done.len()) {
            self.done.push(Step { before: cursor, after: cursor, changes: Vec::new() });
        }
    }

    pub fn end_step(&mut self, kind: Kind, cursor: Pos) {
        let Some(step) = self.done.last_mut() else { return };
        if step.changes.is_empty() {
            self.done.pop();
            return;
        }
        step.after = cursor;
        self.open = Some((kind, cursor));
        self.undone.clear();
        if self.saved >= Some(self.done.len()) {
            self.saved = None;
        }
    }

    /// the next change starts a new step, whatever it is
    pub fn close(&mut self) {
        self.open = None;
    }

    /// gives the end of the new text
    pub fn replace(&mut self, from: Pos, to: Pos, new: &str) -> Pos {
        let old = self.part(from, to);
        let Some(step) = self.done.last_mut().filter(|_| old != new) else { return to };
        match step.changes.last_mut() {
            Some(last) if old.is_empty() && end_of(last.at, &last.new) == from => last.new.push_str(new),
            _ => step.changes.push(Change { at: from, old, new: new.into() }),
        }
        self.splice(from, to, new)
    }

    fn splice(&mut self, from: Pos, to: Pos, new: &str) -> Pos {
        self.changed = self.changed.min(from.line);
        if from.line == to.line && !new.contains('\n') {
            self.lines[from.line].splice(from.column..to.column, new.chars());
        } else {
            let mut lines: Vec<Vec<char>> = new.split('\n').map(|line| line.chars().collect()).collect();
            lines[0].splice(0..0, self.lines[from.line][..from.column].iter().copied());
            let last = lines.len() - 1;
            lines[last].extend(&self.lines[to.line][to.column..]);
            self.lines.splice(from.line..=to.line, lines);
        }
        end_of(from, new)
    }

    /// gives the place where the cursor was before
    pub fn undo(&mut self) -> Option<Pos> {
        let step = self.done.pop()?;
        for change in step.changes.iter().rev() {
            self.splice(change.at, end_of(change.at, &change.new), &change.old);
        }
        self.open = None;
        let cursor = step.before;
        self.undone.push(step);
        Some(cursor)
    }

    pub fn redo(&mut self) -> Option<Pos> {
        let step = self.undone.pop()?;
        for change in &step.changes {
            self.splice(change.at, end_of(change.at, &change.old), &change.new);
        }
        self.open = None;
        let cursor = step.after;
        self.done.push(step);
        Some(cursor)
    }

    // ---- what happened ----

    pub fn modified(&self) -> bool {
        self.saved != Some(self.done.len())
    }

    pub fn set_saved(&mut self) {
        self.saved = Some(self.done.len());
    }

    pub fn take_changed(&mut self) -> usize {
        core::mem::replace(&mut self.changed, usize::MAX)
    }
}
