//! One open file: its text, the cursor and everything that can be done to them

use crate::syntax::{Class, Language, State};
use crate::text::{pos, Kind, Pos, Text};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const TAB: usize = 4;
/// brackets are only looked for this many lines away
const FAR: usize = 2000;

pub struct Buffer {
    /// None: it was never saved
    pub path: Option<String>,
    /// if there is no path
    pub title: &'static str,
    pub text: Text,
    pub cursor: Pos,
    /// the selection goes from here to the cursor
    pub mark: Option<Pos>,
    /// where up and down would like to be, even if the lines in between are too short
    goal: Option<usize>,
    /// what is in the upper left corner
    pub top: usize,
    pub left: usize,
    pub language: Language,
    /// how every line starts for the highlighter, as far as we know
    starts: Vec<State>,
    /// what the tab key inserts
    unit: String,
    crlf: bool,
    /// the last line gets a line break when it is saved, if it has none. only files
    /// that never had one stay like that
    complete: bool,
    pub read_only: bool,
    /// of the file when we read or wrote it
    pub stamp: Option<(u64, u64)>,
    /// a line with a mistake
    pub problem: Option<usize>,
    /// "no" was the answer when we asked if it should be saved
    pub unwanted: bool,
}

/// how much room a letter takes at this place
pub fn room(c: char, x: usize) -> usize {
    if c == '\t' {
        TAB - x % TAB
    } else {
        1
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// brackets in texts and comments don't count
fn is_code(class: Class) -> bool {
    !matches!(class, Class::Text | Class::Comment)
}

fn blank(line: &[char]) -> bool {
    line.iter().all(|c| c.is_whitespace())
}

/// how many spaces and tabs there are at the start
fn indent(line: &[char]) -> usize {
    line.iter().take_while(|c| matches!(c, ' ' | '\t')).count()
}

/// what the tab key should do in a file that looks like this
fn usual_indent(lines: &[Vec<char>], language: Language) -> String {
    let indented = lines.iter().take(1000).filter(|line| !blank(line));
    let spaces = indented.clone().map(|line| line.iter().take_while(|c| **c == ' ').count());
    if indented.clone().any(|line| line[0] == '\t') {
        return "\t".into();
    }
    let usual = if language == Language::Crisp { 2 } else { 4 };
    " ".repeat(spaces.filter(|n| (2..=8).contains(n)).min().unwrap_or(usual))
}

impl Buffer {
    pub fn new(path: Option<String>, bytes: Vec<u8>) -> Buffer {
        let language = path.as_deref().map_or(Language::Plain, Language::of);
        let (mut content, mut read_only) = match String::from_utf8(bytes) {
            Ok(content) => (content, false),
            // saving would break it
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        read_only |= content.contains('\0');
        let breaks = content.matches('\n').count();
        let crlf = breaks > 0 && breaks == content.matches("\r\n").count();
        if crlf {
            content = content.replace("\r\n", "\n");
        }
        let complete = content.is_empty() || content.ends_with('\n');
        let text = Text::new(&content);
        Buffer {
            path,
            title: "new file",
            unit: usual_indent(text.lines(), language),
            text,
            cursor: Pos::default(),
            mark: None,
            goal: None,
            top: 0,
            left: 0,
            language,
            starts: vec![State::Normal],
            crlf,
            complete,
            read_only,
            stamp: None,
            problem: None,
            unwanted: false,
        }
    }

    /// the way it goes into the file
    pub fn content(&self) -> String {
        let mut content = self.text.part(Pos::default(), self.text.end());
        if self.complete && !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        if self.crlf {
            content = content.replace('\n', "\r\n");
        }
        content
    }

    pub fn name(&self) -> &str {
        self.path.as_deref().map_or(self.title, rt::fs::file_name)
    }

    /// it is saved under this name now
    pub fn rename(&mut self, path: String) {
        self.language = Language::of(&path);
        self.starts.truncate(1);
        self.path = Some(path);
    }

    /// closing it now would lose something
    pub fn unsaved(&self) -> bool {
        self.text.modified() && !self.unwanted
    }

    /// nothing was ever done with it
    pub fn untouched(&self) -> bool {
        self.path.is_none() && !self.text.modified() && self.text.end() == Pos::default()
    }

    // ---- moving around ----

    /// how far to the right a place is
    pub fn shown_at(&self, at: Pos) -> usize {
        self.text.line(at.line)[..at.column].iter().fold(0, |x, c| x + room(*c, x))
    }

    fn column_at(&self, line: usize, shown: usize) -> usize {
        let line = self.text.line(line);
        let mut x = 0;
        for (column, c) in line.iter().enumerate() {
            x += room(*c, x);
            if x > shown {
                return column;
            }
        }
        line.len()
    }

    pub fn go(&mut self, to: Pos, select: bool) {
        if !select {
            self.mark = None;
        } else if self.mark.is_none() {
            self.mark = Some(self.cursor);
        }
        self.cursor = to;
        self.goal = None;
    }

    /// up and down, as far as there are lines
    pub fn go_lines(&mut self, by: isize, select: bool) {
        let goal = self.goal.unwrap_or_else(|| self.shown_at(self.cursor));
        let line = self.cursor.line.saturating_add_signed(by).min(self.text.last_line());
        let to = match line == self.cursor.line {
            true if by < 0 => Pos::default(),
            true => self.text.end(),
            false => pos(line, self.column_at(line, goal)),
        };
        self.go(to, select);
        self.goal = Some(goal);
    }

    fn step(&self, forward: bool) -> Pos {
        let Pos { line, column } = self.cursor;
        match forward {
            true if column < self.text.line(line).len() => pos(line, column + 1),
            true if line < self.text.last_line() => pos(line + 1, 0),
            false if column > 0 => pos(line, column - 1),
            false if line > 0 => pos(line - 1, self.text.line(line - 1).len()),
            _ => self.cursor,
        }
    }

    fn word(&self, forward: bool) -> Pos {
        let Pos { line, column } = self.cursor;
        let letters = self.text.line(line);
        if column == if forward { letters.len() } else { 0 } {
            return self.step(forward);
        }
        let column = if forward {
            let start = (column..letters.len()).find(|&i| is_word(letters[i])).unwrap_or(letters.len());
            (start..letters.len()).find(|&i| !is_word(letters[i])).unwrap_or(letters.len())
        } else {
            let end = letters[..column].iter().rposition(|c| is_word(*c)).map_or(0, |i| i + 1);
            letters[..end].iter().rposition(|c| !is_word(*c)).map_or(0, |i| i + 1)
        };
        pos(line, column)
    }

    pub fn go_sideways(&mut self, forward: bool, word: bool, select: bool) {
        let to = match self.selection() {
            Some((_, end)) if !select && !word && forward => end,
            Some((start, _)) if !select && !word => start,
            _ if word => self.word(forward),
            _ => self.step(forward),
        };
        self.go(to, select);
    }

    /// to the first letter, and from there to the very start
    pub fn go_home(&mut self, select: bool) {
        let line = self.cursor.line;
        let first = indent(self.text.line(line));
        self.go(pos(line, if self.cursor.column == first { 0 } else { first }), select);
    }

    pub fn go_end(&mut self, select: bool) {
        let line = self.cursor.line;
        self.go(pos(line, self.text.line(line).len()), select);
    }

    /// moves the picture so that the cursor is on it
    pub fn follow(&mut self, width: usize, height: usize) {
        self.cursor = self.text.clamp(self.cursor);
        let line = self.cursor.line;
        let edge = 3.min((height - 1) / 2);
        if line + height < self.top || line > self.top + 2 * height {
            self.top = line.saturating_sub(height / 2); // far away, so put it in the middle
        }
        self.top = self.top.max((line + edge + 1).saturating_sub(height)).min(line.saturating_sub(edge));
        self.top = self.top.min(self.text.lines().len().saturating_sub(height));
        let x = self.shown_at(self.cursor);
        if x < width {
            self.left = 0;
        } else if x < self.left + 8 {
            self.left = x - 8;
        } else if x + 8 >= self.left + width {
            self.left = x + 9 - width;
        }
    }

    /// moves the picture, and the cursor only if it would be left behind
    pub fn scroll(&mut self, by: isize, height: usize) {
        let most = self.text.lines().len().saturating_sub(height);
        self.top = self.top.saturating_add_signed(by).min(most);
        let edge = 3.min((height - 1) / 2);
        let line = self.cursor.line.min(self.top + height - 1 - edge);
        let line = if self.top == 0 { line } else { line.max(self.top + edge) };
        if line != self.cursor.line {
            self.go_lines(line as isize - self.cursor.line as isize, false);
        }
    }

    // ---- the selection ----

    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let mark = self.mark.filter(|mark| *mark != self.cursor)?;
        Some((mark.min(self.cursor), mark.max(self.cursor)))
    }

    pub fn selected(&self) -> Option<String> {
        self.selection().map(|(from, to)| self.text.part(from, to))
    }

    pub fn select(&mut self, from: Pos, to: Pos) {
        self.go(from, false);
        self.go(to, true);
    }

    /// first and last line of the selection, or the one with the cursor
    fn selected_lines(&self) -> (usize, usize) {
        match self.selection() {
            None => (self.cursor.line, self.cursor.line),
            // nothing in the last line is really selected
            Some((from, to)) if to.column == 0 => (from.line, to.line - 1),
            Some((from, to)) => (from.line, to.line),
        }
    }

    // ---- changing the text ----

    pub fn change(&mut self, kind: Kind, change: impl FnOnce(&mut Buffer)) {
        if self.read_only {
            return;
        }
        if self.selection().is_none() {
            self.mark = None; // it could end up behind the end of the text
        }
        self.text.begin(kind, self.cursor);
        change(self);
        self.text.end_step(kind, self.cursor);
        self.goal = None;
        self.problem = None;
    }

    /// instead of the selection, or at the cursor
    pub fn put(&mut self, kind: Kind, text: &str) {
        self.change(kind, |b| {
            let (from, to) = b.selection().unwrap_or((b.cursor, b.cursor));
            b.cursor = b.text.replace(from, to, text);
            b.mark = None;
        });
    }

    pub fn type_letter(&mut self, c: char) {
        let before = &self.text.line(self.cursor.line)[..self.cursor.column];
        let start = blank(before);
        // every word is undone on its own
        if !c.is_whitespace() && before.last().is_some_and(|b| b.is_whitespace()) {
            self.text.close();
        }
        let open = match c {
            '}' => '{',
            ']' => '[',
            ')' => '(',
            _ => return self.put(Kind::Typing, c.encode_utf8(&mut [0; 4])),
        };
        // goes below the start of the line that it closes
        if start && self.selection().is_none() && self.language != Language::Plain {
            if let Some(opener) = self.search_back(self.cursor, open, c) {
                let line = self.text.line(opener.line);
                let text: String = line[..indent(line)].iter().chain([&c]).collect();
                self.mark = Some(pos(self.cursor.line, 0));
                return self.put(Kind::Typing, &text);
            }
        }
        self.put(Kind::Typing, c.encode_utf8(&mut [0; 4]));
    }

    /// the new line starts where the one before did
    pub fn new_line(&mut self) {
        let from = self.selection().map_or(self.cursor, |(from, _)| from);
        let to = self.selection().map_or(self.cursor, |(_, to)| to);
        let before = &self.text.line(from.line)[..from.column];
        let after = &self.text.line(to.line)[to.column..];
        let start: String = before[..indent(before)].iter().collect();
        let open = before.iter().rfind(|c| !c.is_whitespace());
        let close = after.iter().find(|c| !c.is_whitespace());
        let opens = matches!(open, Some('{' | '[' | '('));
        let pair = |a, b| open == Some(&a) && close == Some(&b);
        let closes = pair('{', '}') || pair('[', ']') || pair('(', ')');
        let deeper = if opens { &self.unit[..] } else { "" };
        let text = format!("\n{start}{deeper}");
        let rest = if closes { format!("\n{start}") } else { String::new() };
        let spaces = indent(after);
        // don't leave spaces behind in an empty line
        let empty = blank(before) && !before.is_empty();
        self.change(Kind::Other, |b| {
            let from = if empty { pos(from.line, 0) } else { from };
            let to = pos(to.line, to.column + spaces);
            b.cursor = b.text.replace(from, to, &text);
            b.text.replace(b.cursor, b.cursor, &rest);
            b.mark = None;
        });
    }

    pub fn erase(&mut self, forward: bool, word: bool) {
        if self.selection().is_none() {
            let before = &self.text.line(self.cursor.line)[..self.cursor.column];
            let to = if word {
                self.word(forward)
            } else if !forward && !before.is_empty() && before.iter().all(|c| *c == ' ') {
                // back to the step before
                let unit = self.unit.len();
                pos(self.cursor.line, (before.len() - 1) / unit * unit)
            } else {
                self.step(forward)
            };
            self.mark = Some(to);
        }
        self.put(Kind::Erasing, "");
    }

    /// replaces a part of a line, cursor and selection stay with their letters
    fn edit_line(&mut self, line: usize, from: usize, to: usize, new: &str) {
        self.text.replace(pos(line, from), pos(line, to), new);
        let end = from + new.chars().count();
        for at in [Some(&mut self.cursor), self.mark.as_mut()].into_iter().flatten() {
            if at.line == line && at.column >= to && at.column > 0 {
                at.column = at.column - to + end;
            } else if at.line == line && at.column > from {
                at.column = at.column.min(end);
            }
        }
    }

    /// the tab key: indents the selected lines, or goes to the next step
    pub fn tab(&mut self) {
        let (first, last) = self.selected_lines();
        if self.selection().is_none_or(|(from, to)| from.line == to.line) {
            let text = match &self.unit[..] {
                "\t" => "\t".into(),
                unit => " ".repeat(unit.len() - self.shown_at(self.cursor) % unit.len()),
            };
            return self.put(Kind::Typing, &text);
        }
        self.change(Kind::Other, |b| {
            for line in first..=last {
                if !b.text.line(line).is_empty() {
                    let unit = b.unit.clone();
                    b.edit_line(line, 0, 0, &unit);
                }
            }
        });
    }

    pub fn untab(&mut self) {
        let (first, last) = self.selected_lines();
        self.change(Kind::Other, |b| {
            for line in first..=last {
                let letters = b.text.line(line);
                let count = match letters.first() {
                    Some('\t') => 1,
                    _ => letters.iter().take(b.unit.len().max(2)).take_while(|c| **c == ' ').count(),
                };
                b.edit_line(line, 0, count, "");
            }
        });
    }

    /// turns lines into comments and back
    pub fn comment(&mut self) {
        let Some(sign) = self.language.comment() else { return };
        let sign: Vec<char> = sign.chars().collect();
        let (first, last) = self.selected_lines();
        let lines: Vec<usize> = (first..=last).filter(|l| !blank(self.text.line(*l))).collect();
        let is_comment = |l: &usize| self.text.line(*l)[indent(self.text.line(*l))..].starts_with(&sign);
        let undo = lines.iter().all(is_comment);
        let column = lines.iter().map(|l| indent(self.text.line(*l))).min().unwrap_or(0);
        self.change(Kind::Other, |b| {
            for line in lines {
                if undo {
                    let letters = b.text.line(line);
                    let from = indent(letters);
                    let space = letters.get(from + sign.len()) == Some(&' ');
                    b.edit_line(line, from, from + sign.len() + space as usize, "");
                } else {
                    let text: String = sign.iter().chain([&' ']).collect();
                    b.edit_line(line, column, column, &text);
                }
            }
        });
    }

    /// takes the selected lines one up or down
    pub fn move_lines(&mut self, down: bool) {
        let (first, last) = self.selected_lines();
        if if down { last == self.text.last_line() } else { first == 0 } {
            return;
        }
        let (top, bottom) = if down { (first, last + 1) } else { (first - 1, last) };
        let end = |b: &Buffer, line| pos(line, b.text.line(line).len());
        let lines = self.text.part(pos(first, 0), end(self, last));
        let other = if down { last + 1 } else { first - 1 };
        let other = self.text.part(pos(other, 0), end(self, other));
        let new = if down { format!("{other}\n{lines}") } else { format!("{lines}\n{other}") };
        self.change(Kind::Other, |b| {
            b.text.replace(pos(top, 0), end(b, bottom), &new);
            let end = b.text.end();
            for at in [Some(&mut b.cursor), b.mark.as_mut()].into_iter().flatten() {
                at.line = if down { at.line + 1 } else { at.line - 1 };
                // there may be no line below the selection any more
                *at = (*at).min(end);
            }
        });
    }

    /// a copy of the selection behind it, or of the line below it
    pub fn duplicate(&mut self) {
        self.change(Kind::Other, |b| match b.selection() {
            Some((from, to)) => {
                let copy = b.text.part(from, to);
                b.cursor = b.text.replace(to, to, &copy);
                b.mark = Some(to);
            }
            None => {
                let Pos { line, column } = b.cursor;
                let copy = b.text.part(pos(line, 0), pos(line, b.text.line(line).len()));
                b.text.replace(pos(line, 0), pos(line, 0), &format!("{copy}\n"));
                b.cursor = pos(line + 1, column);
            }
        });
    }

    /// the lines with everything that belongs to them
    pub fn whole_lines(&self) -> String {
        let (first, last) = self.selected_lines();
        self.text.part(pos(first, 0), pos(last, self.text.line(last).len())) + "\n"
    }

    pub fn delete_lines(&mut self) {
        let (first, last) = self.selected_lines();
        let column = self.cursor.column;
        self.change(Kind::Other, |b| {
            let end = pos(last, b.text.line(last).len());
            // the last line has no line break of its own, so take the one before
            let (from, to) = if last < b.text.last_line() {
                (pos(first, 0), pos(last + 1, 0))
            } else if first > 0 {
                (pos(first - 1, b.text.line(first - 1).len()), end)
            } else {
                (pos(first, 0), end)
            };
            b.text.replace(from, to, "");
            b.cursor = b.text.clamp(pos(first, column));
            b.mark = None;
        });
    }

    pub fn paste_lines(&mut self, lines: &str) {
        self.change(Kind::Other, |b| {
            let start = pos(b.cursor.line, 0);
            let end = b.text.replace(start, start, lines);
            b.cursor.line = end.line;
        });
    }

    pub fn undo(&mut self) -> bool {
        let cursor = self.text.undo();
        self.moved(cursor)
    }

    pub fn redo(&mut self) -> bool {
        let cursor = self.text.redo();
        self.moved(cursor)
    }

    fn moved(&mut self, cursor: Option<Pos>) -> bool {
        if let Some(cursor) = cursor {
            self.go(cursor, false);
            self.problem = None;
        }
        cursor.is_some()
    }

    // ---- what the letters mean ----

    /// the classes of all letters in a line
    pub fn classes(&mut self, line: usize) -> Vec<Class> {
        let changed = self.text.take_changed();
        self.starts.truncate(changed.saturating_add(1).max(1));
        let mut classes = Vec::new();
        while self.starts.len() <= line {
            let last = self.starts.len() - 1;
            let next = self.language.paint(self.text.line(last), self.starts[last], &mut classes);
            self.starts.push(next);
        }
        self.language.paint(self.text.line(line), self.starts[line], &mut classes);
        classes
    }

    /// the bracket that opens what `close` would close at this place
    fn search_back(&mut self, from: Pos, open: char, close: char) -> Option<Pos> {
        let mut depth = 0;
        for line in (from.line.saturating_sub(FAR)..=from.line).rev() {
            let classes = self.classes(line);
            let letters = self.text.line(line);
            let end = if line == from.line { from.column } else { letters.len() };
            for column in (0..end).rev().filter(|i| is_code(classes[*i])) {
                if letters[column] == close {
                    depth += 1;
                } else if letters[column] == open {
                    if depth == 0 {
                        return Some(pos(line, column));
                    }
                    depth -= 1;
                }
            }
        }
        None
    }

    fn search_on(&mut self, from: Pos, open: char, close: char) -> Option<Pos> {
        let mut depth = 0;
        for line in from.line..=(from.line + FAR).min(self.text.last_line()) {
            let classes = self.classes(line);
            let letters = self.text.line(line);
            let start = if line == from.line { from.column } else { 0 };
            for column in (start..letters.len()).filter(|i| is_code(classes[*i])) {
                if letters[column] == open {
                    depth += 1;
                } else if letters[column] == close {
                    if depth == 0 {
                        return Some(pos(line, column));
                    }
                    depth -= 1;
                }
            }
        }
        None
    }

    /// the bracket next to the cursor and the one that belongs to it
    pub fn brackets(&mut self) -> Option<[Pos; 2]> {
        let Pos { line, column } = self.cursor;
        let classes = self.classes(line);
        for column in [column, column.wrapping_sub(1)] {
            let here = pos(line, column);
            let Some(&letter) = self.text.line(line).get(column) else { continue };
            if !is_code(classes[column]) {
                continue;
            }
            let other = match letter {
                '(' => self.search_on(pos(line, column + 1), '(', ')'),
                '[' => self.search_on(pos(line, column + 1), '[', ']'),
                '{' => self.search_on(pos(line, column + 1), '{', '}'),
                ')' => self.search_back(here, '(', ')'),
                ']' => self.search_back(here, '[', ']'),
                '}' => self.search_back(here, '{', '}'),
                _ => continue,
            };
            return other.map(|other| [here, other]);
        }
        None
    }

    // ---- words ----

    /// the word that ends at the cursor
    pub fn word_before(&self) -> Pos {
        let line = &self.text.line(self.cursor.line)[..self.cursor.column];
        let start = line.iter().rposition(|c| !is_word(*c)).map_or(0, |i| i + 1);
        pos(self.cursor.line, start)
    }

    /// every word of the text, the ones close to the cursor first
    pub fn words(&self) -> Vec<String> {
        let mut lines: Vec<usize> = (0..self.text.lines().len()).collect();
        lines.sort_by_key(|line| line.abs_diff(self.cursor.line));
        let words = lines.iter().flat_map(|&line| self.text.line(line).split(|c| !is_word(*c)));
        words.filter(|word| !word.is_empty()).map(|word| word.iter().collect()).collect()
    }
}
