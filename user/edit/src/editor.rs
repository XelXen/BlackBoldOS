//! Everything around the open files: what the keys do, and the questions that need
//! an answer first

use crate::buffer::Buffer;
use crate::search::Search;
use crate::syntax::Language;
use crate::text::{pos, Kind, Pos};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use rt::keys::{Code, Key};

/// what the editor needs from the system
pub trait Files {
    /// None if there is no such file yet
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String>;
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    /// different after every change of the file, None if there is no such file
    fn stamp(&mut self, path: &str) -> Option<(u64, u64)>;
    /// the same file always has the same one
    fn full_path(&mut self, path: &str) -> String;
    /// all paths that start with this
    fn complete(&mut self, start: &str) -> Vec<String>;
}

/// what has to be done outside of the editor after a key
#[derive(Debug, PartialEq)]
pub enum Wish {
    Nothing,
    Quit,
    /// run this file and call `ran`
    Run(String),
    /// the screen has another size, or something else wrote on it
    Redraw,
}

/// what to do after a file was saved
#[derive(Clone, Copy, PartialEq)]
pub enum Then {
    Stay,
    Close,
    Quit,
    Run,
}

pub enum Ask {
    Open,
    SaveAs(Then),
    Line,
    /// from where the cursor was
    Find(Pos),
    Replace,
    ReplaceWith(String),
    /// how many there are left, and how many are done
    Each {
        what: String,
        with: String,
        left: usize,
        done: usize,
    },
    Unsaved(Then),
    /// it exists already, or something else has changed it
    Overwrite {
        path: String,
        why: &'static str,
        then: Then,
    },
}

pub struct Question {
    pub ask: Ask,
    pub answer: Vec<char>,
    pub cursor: usize,
    /// the answer is only a guess, the first letter replaces it
    pub guess: bool,
}

pub struct Editor {
    pub buffers: Vec<Buffer>,
    pub current: usize,
    pub columns: usize,
    pub rows: usize,
    /// and if it is bad news
    pub message: Option<(String, bool)>,
    pub question: Option<Question>,
    clipboard: String,
    /// the clipboard has whole lines, they go above the current one
    lines: bool,
    /// what was searched last
    find: String,
    /// everything until the end of the paste
    pasted: Option<String>,
    /// ctrl-space goes through these: where the word starts, all endings, which one it is
    endings: Option<(Pos, Vec<String>, usize)>,
}

const HELP: &str = "/share/help/edit";

impl Editor {
    pub fn new(columns: usize, rows: usize) -> Editor {
        Editor {
            buffers: vec![Buffer::new(None, Vec::new())],
            current: 0,
            columns,
            rows,
            message: None,
            question: None,
            clipboard: String::new(),
            lines: false,
            find: String::new(),
            pasted: None,
            endings: None,
        }
    }

    pub fn buffer(&mut self) -> &mut Buffer {
        &mut self.buffers[self.current]
    }

    /// how many lines of the text are visible
    pub fn height(&self) -> usize {
        self.rows.saturating_sub(2).max(1)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }

    fn complain(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true));
    }

    // ---- keys ----

    pub fn key(&mut self, key: Key, files: &mut dyn Files) -> Wish {
        match (key.code, &mut self.pasted) {
            (Code::Size(columns, rows), _) => {
                (self.columns, self.rows) = (columns as usize, rows as usize);
                return Wish::Redraw;
            }
            (Code::PasteStart, _) => {
                self.pasted = Some(String::new());
                return Wish::Nothing;
            }
            // escape is only for the case that the end got lost on the way
            (Code::PasteEnd, _) | (Code::Escape, Some(_)) => {
                let text = self.pasted.take().unwrap_or_default();
                self.insert(&text);
                return Wish::Nothing;
            }
            (Code::Enter, Some(text)) => text.push('\n'),
            (Code::Tab, Some(text)) => text.push('\t'),
            (_, Some(text)) => text.extend(key.char()),
            _ => {}
        }
        if self.pasted.is_some() {
            return Wish::Nothing;
        }
        self.message = None;
        let endings = self.endings.take();
        if self.question.is_some() {
            return self.answer(key, files);
        }
        self.buffers.iter_mut().for_each(|b| b.unwanted = false);
        match (key.code, key.ctrl, key.alt) {
            (Code::Char('q'), true, false) => return self.quit(),
            (Code::Char('w'), true, false) => return self.close(),
            (Code::Char('s'), true, false) => return self.save(Then::Stay, files),
            (Code::Char('s'), false, true) => self.ask_name(Then::Stay),
            (Code::Char('o'), true, false) => self.ask(Ask::Open, ""),
            (Code::Char('n'), true, false) => {
                self.buffers.push(Buffer::new(None, Vec::new()));
                self.current = self.buffers.len() - 1;
            }
            (Code::F(6) | Code::PageDown, true, _) | (Code::F(6), ..) if !key.shift => {
                self.current = (self.current + 1) % self.buffers.len();
            }
            (Code::F(6), ..) | (Code::PageUp, true, _) => {
                self.current = (self.current + self.buffers.len() - 1) % self.buffers.len();
            }
            (Code::Char('f'), true, false) => {
                let from = self.buffer().selection().map_or(self.buffer().cursor, |(from, _)| from);
                let guess = self.guess();
                self.ask(Ask::Find(from), &guess);
                if !guess.is_empty() {
                    self.look_for(from);
                }
            }
            (Code::F(3), ..) => self.find_next(!key.shift),
            (Code::Char('r'), true, false) => {
                let guess = self.guess();
                self.ask(Ask::Replace, &guess);
            }
            (Code::Char('g'), true, false) => self.ask(Ask::Line, ""),
            (Code::Char('l'), true, false) => return Wish::Redraw,
            (Code::Char(' '), true, false) => self.complete_word(endings),
            (Code::Char('c' | 'x'), true, false) => self.copy(key.code == Code::Char('x')),
            (Code::Char('v'), true, false) => self.paste(),
            (Code::Char('a'), true, false) => {
                let end = self.buffer().text.end();
                self.buffer().select(Pos::default(), end);
            }
            (Code::F(1), ..) => self.help(files),
            (Code::F(5), ..) => return self.run(files),
            _ => self.edit(key),
        }
        Wish::Nothing
    }

    /// keys that move the cursor or change the text
    fn edit(&mut self, key: Key) {
        let height = self.height();
        let page = height.saturating_sub(1).max(1) as isize;
        let count = self.buffers.len();
        let b = &mut self.buffers[self.current];
        let Key { code, ctrl, alt, shift } = key;
        let changes = match code {
            Code::Enter | Code::Tab | Code::Backspace | Code::Delete => true,
            Code::Char(c) => !ctrl && !alt || ctrl && "zydk_".contains(c),
            Code::Up | Code::Down => alt,
            _ => false,
        };
        if changes && b.read_only {
            return self.say("this can't be changed");
        }
        match code {
            Code::Up | Code::Down if alt => b.move_lines(code == Code::Down),
            Code::Up | Code::Down if ctrl => b.scroll(if code == Code::Up { -1 } else { 1 }, height),
            Code::Up => b.go_lines(-1, shift),
            Code::Down => b.go_lines(1, shift),
            Code::PageUp | Code::PageDown => {
                let by = if code == Code::PageUp { -page } else { page };
                b.top = b.top.saturating_add_signed(by);
                b.go_lines(by, shift);
            }
            Code::Left | Code::Right => b.go_sideways(code == Code::Right, ctrl || alt, shift),
            Code::Home if ctrl => b.go(Pos::default(), shift),
            Code::End if ctrl => b.go(b.text.end(), shift),
            Code::Home => b.go_home(shift),
            Code::End => b.go_end(shift),
            Code::Enter => b.new_line(),
            Code::Tab if shift => b.untab(),
            Code::Tab => b.tab(),
            Code::Backspace => b.erase(false, ctrl || alt),
            Code::Delete => b.erase(true, ctrl || alt),
            Code::Char('z') if ctrl => {
                if !b.undo() {
                    self.say("nothing left to undo");
                }
            }
            Code::Char('y') if ctrl => {
                if !b.redo() {
                    self.say("nothing left to redo");
                }
            }
            Code::Char('d') if ctrl => b.duplicate(),
            Code::Char('k') if ctrl => b.delete_lines(),
            Code::Char('_') if ctrl => b.comment(), // that is ctrl-/
            Code::Char(c) if !ctrl && !alt => b.type_letter(c),
            Code::Escape if b.title == "help" && count > 1 => {
                self.remove();
            }
            Code::Escape => b.mark = None,
            _ => {}
        }
    }

    /// text that is not typed by hand
    fn insert(&mut self, text: &str) {
        if let Some(question) = &mut self.question {
            let line = text.lines().next().unwrap_or("");
            line.chars().for_each(|c| question.key(Key::new(Code::Char(c))));
            self.answer_changed();
        } else if self.buffer().read_only {
            self.say("this can't be changed");
        } else {
            self.buffer().put(Kind::Other, text);
        }
    }

    // ---- the clipboard ----

    fn copy(&mut self, cut: bool) {
        let b = &mut self.buffers[self.current];
        if cut && b.read_only {
            return self.say("this can't be changed");
        }
        let selected = b.selected();
        let lines = selected.is_none();
        let text = selected.unwrap_or_else(|| b.whole_lines());
        match (cut, lines) {
            (true, true) => b.delete_lines(),
            (true, false) => b.put(Kind::Other, ""),
            (false, true) => self.say("copied the line"),
            _ => {}
        }
        (self.clipboard, self.lines) = (text, lines);
    }

    fn paste(&mut self) {
        let text = self.clipboard.clone();
        if self.lines && self.question.is_none() && self.buffer().selection().is_none() {
            self.buffer().paste_lines(&text);
        } else {
            self.insert(&text);
        }
    }

    /// words that start like the one before the cursor
    fn complete_word(&mut self, before: Option<(Pos, Vec<String>, usize)>) {
        let b = &self.buffers[self.current];
        let (start, options, at) = match before {
            Some((start, options, at)) => {
                let next = (at + 1) % options.len();
                (start, options, next)
            }
            None => {
                let start = b.word_before();
                let typed = b.text.part(start, b.cursor);
                if typed.is_empty() || b.read_only {
                    return;
                }
                let others = (0..self.buffers.len()).filter(|i| *i != self.current);
                let mut words = b.words();
                words.extend(b.language.words().into_iter().map(String::from));
                words.extend(others.flat_map(|i| self.buffers[i].words()));
                let mut options: Vec<String> = Vec::new();
                for word in words {
                    if word.len() > typed.len() && word.starts_with(&typed) && !options.contains(&word) {
                        options.push(word);
                    }
                    if options.len() == 100 {
                        break; // nobody goes through more of them
                    }
                }
                if options.is_empty() {
                    return self.say(format!("no word starts with {typed}"));
                }
                options.push(typed); // and then back to the start
                (start, options, 0)
            }
        };
        let b = self.buffer();
        b.mark = Some(start);
        b.put(Kind::Other, &options[at]);
        self.endings = Some((start, options, at));
    }

    // ---- files ----

    pub fn open(&mut self, path: &str, files: &mut dyn Files) {
        let full = files.full_path(path);
        if let Some(i) = self.buffers.iter().position(|b| b.path.as_ref() == Some(&full)) {
            self.current = i;
            return;
        }
        let (bytes, news) = match files.read(&full) {
            Ok(Some(bytes)) => (bytes, None),
            Ok(None) => (Vec::new(), Some("this is a new file")),
            Err(e) => return self.complain(format!("{path}: {e}")),
        };
        let mut buffer = Buffer::new(Some(full.clone()), bytes);
        buffer.stamp = files.stamp(&full);
        if buffer.read_only {
            self.say("this isn't text, so it can't be changed here");
        } else if let Some(news) = news {
            self.say(news);
        }
        self.add(buffer);
    }

    /// lines count from 1 here
    pub fn go_to(&mut self, line: usize, column: usize) {
        let b = self.buffer();
        b.go(b.text.clamp(pos(line.max(1) - 1, column.max(1) - 1)), false);
    }

    /// text without a file, like from a pipe
    pub fn show(&mut self, bytes: Vec<u8>) {
        self.add(Buffer::new(None, bytes));
    }

    fn add(&mut self, buffer: Buffer) {
        if self.buffer().untouched() {
            *self.buffer() = buffer;
        } else {
            self.buffers.push(buffer);
            self.current = self.buffers.len() - 1;
        }
    }

    fn help(&mut self, files: &mut dyn Files) {
        if let Some(i) = self.buffers.iter().position(|b| b.title == "help") {
            self.current = i;
            return self.remove();
        }
        match files.read(HELP) {
            Ok(Some(bytes)) => {
                let mut help = Buffer::new(None, bytes);
                (help.title, help.read_only) = ("help", true);
                self.buffers.push(help);
                self.current = self.buffers.len() - 1;
                self.say("F1 or esc goes back to your text");
            }
            _ => self.complain(format!("{HELP} is missing")),
        }
    }

    fn remove(&mut self) {
        self.buffers.remove(self.current);
        self.current = self.current.saturating_sub(1);
    }

    fn close(&mut self) -> Wish {
        if self.buffer().unsaved() {
            self.ask(Ask::Unsaved(Then::Close), "");
            return Wish::Nothing;
        }
        self.remove();
        // the help alone is no reason to stay
        if self.buffers.iter().all(|b| b.title == "help") {
            Wish::Quit
        } else {
            Wish::Nothing
        }
    }

    fn quit(&mut self) -> Wish {
        match self.buffers.iter().position(|b| b.unsaved()) {
            None => Wish::Quit,
            Some(i) => {
                self.current = i;
                self.ask(Ask::Unsaved(Then::Quit), "");
                Wish::Nothing
            }
        }
    }

    fn ask_name(&mut self, then: Then) {
        let path = self.buffer().path.clone().unwrap_or_default();
        self.ask(Ask::SaveAs(then), &path);
    }

    fn save(&mut self, then: Then, files: &mut dyn Files) -> Wish {
        match self.buffer().path.clone() {
            Some(path) => self.save_to(path, then, false, files),
            None => {
                self.ask_name(then);
                Wish::Nothing
            }
        }
    }

    fn save_to(&mut self, path: String, then: Then, sure: bool, files: &mut dyn Files) -> Wish {
        let there = files.stamp(&path);
        let b = &mut self.buffers[self.current];
        if b.read_only {
            self.complain("this can't be saved, some of it would get lost");
            return Wish::Nothing;
        }
        let same = b.path.as_ref() == Some(&path);
        if !sure && there.is_some() && !(same && there == b.stamp) {
            let changed = same && b.stamp.is_some();
            let why = if changed { "was changed by something else" } else { "exists already" };
            self.ask(Ask::Overwrite { path, why, then }, "");
            return Wish::Nothing;
        }
        let content = b.content();
        if let Err(e) = files.write(&path, content.as_bytes()) {
            self.complain(format!("not saved: {e}"));
            return Wish::Nothing;
        }
        b.stamp = files.stamp(&path);
        b.text.set_saved();
        b.rename(path);
        let count = content.lines().count();
        self.say(format!("saved {count} line{}", if count == 1 { "" } else { "s" }));
        if then == Then::Stay {
            self.check("saved, but ");
        }
        self.go_on(then, files)
    }

    fn go_on(&mut self, then: Then, files: &mut dyn Files) -> Wish {
        match then {
            Then::Stay => Wish::Nothing,
            Then::Close => self.close(),
            Then::Quit => self.quit(),
            Then::Run => self.run(files),
        }
    }

    // ---- running programs ----

    /// does crisp understand it?
    fn check(&mut self, before: &str) -> bool {
        let b = self.buffer();
        if b.language != Language::Crisp {
            return true;
        }
        let result = crisp::parse(b.content().as_bytes(), &mut Default::default());
        let Err(e) = result else { return true };
        // "line 5: expected this, got that"
        let line = e.strip_prefix("line ").and_then(|e| e.split(':').next()?.parse().ok()).unwrap_or(1);
        self.mistake(line, &format!("{before}{e}"));
        false
    }

    /// lines count from 1 here
    fn mistake(&mut self, line: usize, message: &str) {
        let b = self.buffer();
        let at = b.text.clamp(pos(line.max(1) - 1, 0));
        b.problem = Some(at.line);
        if b.cursor.line != at.line {
            b.go(at, false);
            b.go_home(false);
        }
        self.complain(message);
    }

    fn run(&mut self, files: &mut dyn Files) -> Wish {
        let b = self.buffer();
        match b.path.clone() {
            Some(_) if b.language == Language::Plain => self.say("only .crisp and .sh files can run"),
            Some(path) if !b.text.modified() => {
                if self.check("") {
                    return Wish::Run(path);
                }
            }
            _ if b.read_only => {}
            _ => return self.save(Then::Run, files),
        }
        Wish::Nothing
    }

    /// the program is over. knows in which line it failed, if it did
    pub fn ran(&mut self, mistake: Option<(usize, String)>) {
        self.message = None;
        if let Some((line, message)) = mistake {
            self.mistake(line, &message);
        }
    }

    // ---- searching ----

    /// what somebody may want to look for
    fn guess(&mut self) -> String {
        let selected = self.buffer().selected().filter(|s| !s.contains('\n'));
        selected.unwrap_or_else(|| self.find.clone())
    }

    /// shows the first one from here on
    fn look_for(&mut self, from: Pos) {
        let search = Search::new(&self.find);
        let b = self.buffer();
        match search.next(&b.text, from) {
            Some(at) => b.select(at, pos(at.line, at.column + search.len())),
            None => b.go(from, false),
        }
    }

    fn find_next(&mut self, forward: bool) {
        if self.find.is_empty() {
            return self.say("nothing to look for, ctrl-f asks for it");
        }
        let search = Search::new(&self.find);
        let b = self.buffer();
        let (from, to) = b.selection().unwrap_or((b.cursor, b.cursor));
        let at = if forward { search.next(&b.text, to) } else { search.previous(&b.text, from) };
        match at {
            Some(at) => b.select(at, pos(at.line, at.column + search.len())),
            None => {
                let message = format!("no {} in here", self.find);
                self.say(message);
            }
        }
    }

    /// what should be marked in the text
    pub fn searched(&self) -> Option<Search> {
        match &self.question.as_ref()?.ask {
            Ask::Find(_) => Some(Search::new(&self.find)),
            Ask::Each { what, .. } => Some(Search::new(what)),
            _ => None,
        }
    }

    /// goes to the next place where something can be replaced
    fn next_place(&mut self, what: String, with: String, left: usize, done: usize) {
        let search = Search::new(&what);
        let b = self.buffer();
        let from = b.cursor;
        match search.next(&b.text, from).filter(|_| left > 0) {
            Some(at) => {
                b.select(at, pos(at.line, at.column + search.len()));
                self.ask(Ask::Each { what, with, left, done }, "");
            }
            None => {
                b.mark = None;
                self.say(format!("replaced {done} place{}", if done == 1 { "" } else { "s" }));
            }
        }
    }

    // ---- questions ----

    fn ask(&mut self, ask: Ask, guess: &str) {
        let answer: Vec<char> = guess.chars().collect();
        // a path is a good start, everything else is probably something new
        let guess = !answer.is_empty() && !matches!(ask, Ask::SaveAs(_));
        self.message = None;
        self.question = Some(Question { ask, cursor: answer.len(), answer, guess });
    }

    /// something in the answer is different now
    fn answer_changed(&mut self) {
        let Some(question) = &self.question else { return };
        if let Ask::Find(from) = question.ask {
            self.find = question.text();
            self.look_for(from);
        }
    }

    fn answer(&mut self, key: Key, files: &mut dyn Files) -> Wish {
        let Some(mut question) = self.question.take() else { return Wish::Nothing };
        let back = key.code == Code::Escape || matches!(key.ctrl(), Some('c' | 'g' | 'q'));
        let letter = key.char().map(|c| c.to_ascii_lowercase());
        match question.ask {
            Ask::Unsaved(then) => {
                match letter {
                    _ if back => {}
                    Some('y') => return self.save(then, files),
                    Some('n') => {
                        self.buffer().unwanted = true;
                        return self.go_on(then, files);
                    }
                    _ => self.question = Some(question),
                }
                return Wish::Nothing;
            }
            Ask::Overwrite { path, why, then } => {
                match letter {
                    _ if back => {}
                    Some('n') => {}
                    Some('y') => return self.save_to(path, then, true, files),
                    _ => self.ask(Ask::Overwrite { path, why, then }, ""),
                }
                return Wish::Nothing;
            }
            Ask::Each { what, with, left, done } => {
                match letter {
                    _ if back => self.next_place(what, with, 0, done),
                    Some('y') => {
                        self.buffer().put(Kind::Other, &with);
                        self.next_place(what, with, left - 1, done + 1);
                    }
                    Some('n') => self.next_place(what, with, left - 1, done),
                    Some('a') => {
                        self.replace_all(&what, &with, left);
                        self.next_place(what, with, 0, done + left);
                    }
                    _ => self.ask(Ask::Each { what, with, left, done }, ""),
                }
                return Wish::Nothing;
            }
            _ => {}
        }
        let finding = matches!(question.ask, Ask::Find(_));
        match key.code {
            _ if back => {
                if let (Ask::Find(from), false) = (&question.ask, key.code == Code::Escape) {
                    self.buffer().go(*from, false); // forget about it
                }
                return Wish::Nothing;
            }
            Code::Enter if !finding => {
                let answer = question.text();
                return self.answered(question.ask, answer, files);
            }
            Code::Enter | Code::Down | Code::F(3) if finding && !key.shift => self.find_next(true),
            Code::Char('f') if finding && key.ctrl => self.find_next(true),
            Code::Enter | Code::Up | Code::F(3) if finding => self.find_next(false),
            Code::Char('r') if finding && key.ctrl => {
                let find = self.find.clone();
                return self.answered(Ask::Replace, find, files);
            }
            Code::Char('v') if key.ctrl => {
                self.question = Some(question);
                self.paste();
                return Wish::Nothing;
            }
            Code::Tab if matches!(question.ask, Ask::Open | Ask::SaveAs(_)) => {
                let options = files.complete(&question.text());
                self.complete_path(&mut question, &options);
            }
            _ => {
                let before = question.answer.clone();
                question.key(key);
                if question.answer != before {
                    self.question = Some(question);
                    self.answer_changed();
                    return Wish::Nothing;
                }
            }
        }
        self.question = Some(question);
        Wish::Nothing
    }

    fn answered(&mut self, ask: Ask, answer: String, files: &mut dyn Files) -> Wish {
        match ask {
            _ if answer.is_empty() && !matches!(ask, Ask::ReplaceWith(_)) => {}
            Ask::Open => self.open(&answer, files),
            Ask::SaveAs(then) => {
                let path = files.full_path(&answer);
                return self.save_to(path, then, false, files);
            }
            Ask::Line => {
                // 12 or 12:5
                let mut numbers = answer.split(':').map(|n| n.trim().parse::<usize>());
                match (numbers.next(), numbers.next().unwrap_or(Ok(1))) {
                    (Some(Ok(line)), Ok(column)) => self.go_to(line, column),
                    _ => self.complain(format!("{answer} is not a line")),
                }
            }
            Ask::Replace => {
                self.find = answer.clone();
                self.ask(Ask::ReplaceWith(answer), "");
            }
            Ask::ReplaceWith(what) => {
                let b = self.buffer();
                if b.read_only {
                    self.say("this can't be changed");
                    return Wish::Nothing;
                }
                // starts with the one that is selected
                let start = b.selection().map_or(b.cursor, |(from, _)| from);
                b.go(start, false);
                match Search::new(&what).count(&b.text, start).0 {
                    0 => self.say(format!("no {what} in here")),
                    left => self.next_place(what, answer, left, 0),
                }
            }
            _ => {}
        }
        Wish::Nothing
    }

    fn replace_all(&mut self, what: &str, with: &str, count: usize) {
        let search = Search::new(what);
        self.buffer().change(Kind::Other, |b| {
            let (mut from, _) = b.selection().unwrap_or((b.cursor, b.cursor));
            for _ in 0..count {
                let Some(at) = search.next(&b.text, from) else { break };
                from = b.text.replace(at, pos(at.line, at.column + search.len()), with);
            }
            b.cursor = from;
            b.mark = None;
        });
    }

    fn complete_path(&mut self, question: &mut Question, options: &[String]) {
        let Some(first) = options.first() else { return self.say("no such file") };
        let mut common: Vec<char> = first.chars().collect();
        for option in options {
            let same = common.iter().zip(option.chars()).take_while(|(a, b)| **a == *b).count();
            common.truncate(same);
        }
        if common.len() > question.answer.len() {
            question.answer = common;
            question.cursor = question.answer.len();
        } else if options.len() > 1 {
            let names = options.iter().map(|o| o.trim_end_matches('/').rsplit('/').next().unwrap_or(o));
            let names: Vec<&str> = names.collect();
            self.say(names.join("  "));
        }
        question.guess = false;
    }
}

impl Question {
    /// a line that can be edited
    fn key(&mut self, key: Key) {
        let guess = core::mem::take(&mut self.guess);
        let len = self.answer.len();
        match (key.code, key.char()) {
            (_, Some(c)) => {
                if guess {
                    self.answer.clear();
                    self.cursor = 0;
                }
                self.answer.insert(self.cursor, c);
                self.cursor += 1;
            }
            (Code::Backspace, _) if guess || key.ctrl => {
                self.answer.drain(..self.cursor);
                self.cursor = 0;
            }
            (Code::Backspace, _) if self.cursor > 0 => {
                self.cursor -= 1;
                self.answer.remove(self.cursor);
            }
            (Code::Delete, _) if self.cursor < len => {
                self.answer.remove(self.cursor);
            }
            (Code::Left, _) => self.cursor = self.cursor.saturating_sub(1),
            (Code::Right, _) => self.cursor = (self.cursor + 1).min(len),
            (Code::Home, _) => self.cursor = 0,
            (Code::End, _) => self.cursor = len,
            (Code::Char('u'), _) if key.ctrl => {
                self.answer.drain(..self.cursor);
                self.cursor = 0;
            }
            _ => {}
        }
    }

    fn text(&self) -> String {
        self.answer.iter().collect()
    }
}
