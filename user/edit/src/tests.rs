//! Keys go in like from a terminal, and what comes out has to look right in the
//! terminal of the kernel

use crate::syntax::{Class, Language, State};
use crate::text::{pos, Kind, Pos, Text};
use crate::{Editor, Files, Wish};
use rt::keys::{parse, Code, Key};
use rt::screen::Screen;
use std::collections::BTreeMap;
use std::format;
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;
use term::Term;

#[derive(Default)]
struct Disk {
    files: BTreeMap<String, (Vec<u8>, u64)>,
    clock: u64,
    full: bool,
}

impl Files for Disk {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        if path == "/home" {
            return Err("is a directory".into());
        }
        Ok(self.files.get(path).map(|f| f.0.clone()))
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        if self.full {
            return Err("no space left".into());
        }
        self.clock += 1;
        self.files.insert(path.into(), (data.into(), self.clock));
        Ok(())
    }
    fn stamp(&mut self, path: &str) -> Option<(u64, u64)> {
        self.files.get(path).map(|f| (f.1, f.0.len() as u64))
    }
    fn full_path(&mut self, path: &str) -> String {
        if path.starts_with('/') {
            path.into()
        } else {
            format!("/home/{path}")
        }
    }
    fn complete(&mut self, start: &str) -> Vec<String> {
        let names = self.files.keys().filter_map(|k| k.strip_prefix("/home/"));
        names.filter(|n| n.starts_with(start)).map(String::from).collect()
    }
}

struct Session {
    editor: Editor,
    disk: Disk,
    screen: Screen,
    term: Term,
    wish: Wish,
}

const UP: &str = "\x1b[A";
const DOWN: &str = "\x1b[B";
const RIGHT: &str = "\x1b[C";
const LEFT: &str = "\x1b[D";
const HOME: &str = "\x1b[H";
const END: &str = "\x1b[F";
const DELETE: &str = "\x1b[3~";
const SHIFT_DOWN: &str = "\x1b[1;2B";
const SHIFT_RIGHT: &str = "\x1b[1;2C";
const SHIFT_END: &str = "\x1b[1;2F";
const TOP: &str = "\x1b[1;5H";
const BOTTOM: &str = "\x1b[1;5F";
const WORD_RIGHT: &str = "\x1b[1;5C";
const ALT_UP: &str = "\x1b[1;3A";
const ALT_DOWN: &str = "\x1b[1;3B";
const SAVE: &str = "\x13";
const UNDO: &str = "\x1a";
const REDO: &str = "\x19";
const CUT: &str = "\x18";
const COPY: &str = "\x03";
const PASTE: &str = "\x16";
const ALL: &str = "\x01";
const FIND: &str = "\x06";
const REPLACE: &str = "\x12";
const LINE: &str = "\x07";
const QUIT: &str = "\x11";
const CLOSE: &str = "\x17";
const OPEN: &str = "\x0f";
const COMMENT: &str = "\x1f";
const COMPLETE: &str = "\0";
const HELP: &str = "\x1bOP";
const RUN: &str = "\x1b[15~";
const ESCAPE: &str = "\x1b\x1b"; // the second one starts the next key, or is another escape

impl Session {
    fn with_size(columns: usize, rows: usize, name: &str, content: &str) -> Session {
        let mut disk = Disk::default();
        if !content.is_empty() {
            disk.write(&format!("/home/{name}"), content.as_bytes()).unwrap();
        }
        let mut editor = Editor::new(columns, rows);
        editor.open(name, &mut disk);
        let (screen, term) = (Screen::new(columns, rows), Term::new(columns, rows));
        let mut session = Session { editor, disk, screen, term, wish: Wish::Nothing };
        session.draw();
        session
    }

    fn new(name: &str, content: &str) -> Session {
        Session::with_size(80, 12, name, content)
    }

    fn keys(&mut self, input: &str) -> &mut Session {
        let mut bytes = input.as_bytes();
        while !bytes.is_empty() {
            let (key, len) = parse(bytes).unwrap_or((Key::new(Code::Escape), 1));
            bytes = &bytes[len..];
            self.wish = self.editor.key(key, &mut self.disk);
            if self.editor.buffers.is_empty() {
                return self; // the last one was closed
            }
            self.draw();
        }
        self
    }

    fn draw(&mut self) {
        let size = (self.editor.columns, self.editor.rows);
        if self.screen.size() != size {
            (self.screen, self.term) = (Screen::new(size.0, size.1), Term::new(size.0, size.1));
        }
        let cursor = self.editor.draw(&mut self.screen);
        let mut out = String::new();
        self.screen.show(cursor, &mut out);
        self.term.write(out.as_bytes());
        assert_eq!(cursor, Some(self.term.cursor()));
        for y in 0..self.screen.size().1 {
            for x in 0..self.screen.size().0 {
                assert_eq!(self.screen.cell(x, y).ch, self.term.row(y)[x].ch, "at {x} {y}");
            }
        }
    }

    /// the text, with | for the cursor and ^ for the other end of the selection
    fn text(&mut self) -> String {
        let b = self.editor.buffer();
        let selection = b.selection();
        let mut out = String::new();
        for (line, letters) in b.text.lines().iter().enumerate() {
            if line > 0 {
                out.push('\n');
            }
            for column in 0..=letters.len() {
                let here = pos(line, column);
                if here == b.cursor {
                    out.push('|');
                } else if selection.is_some_and(|(from, to)| here == from || here == to) {
                    out.push('^');
                }
                out.extend(letters.get(column));
            }
        }
        out
    }

    fn row(&self, y: usize) -> String {
        self.term.row(y).iter().map(|c| c.ch).collect::<String>().trim_end().to_string()
    }

    fn last_row(&self) -> String {
        self.row(self.term.size().1 - 1).trim().to_string()
    }

    fn file(&self, name: &str) -> String {
        String::from_utf8(self.disk.files[&format!("/home/{name}")].0.clone()).unwrap()
    }
}

/// opens this text, types these keys, and gives the text with the cursor
fn after(name: &str, content: &str, keys: &str) -> String {
    Session::new(name, content).keys(keys).text()
}

#[test]
fn typing_a_program() {
    let mut s = Session::new("add.crisp", "");
    assert_eq!(s.last_row(), "this is a new file");
    s.keys("fn add(a, b) {\rlet list = [\ra,\rb\r];\rreturn a + b;\r}\rprint(add(1, 2));");
    let want = "fn add(a, b) {\n  let list = [\n    a,\n    b\n  ];\n  return a + b;\n}\nprint(add(1, 2));|";
    assert_eq!(s.text(), want);
    s.keys(SAVE);
    assert_eq!(s.last_row(), "saved 8 lines");
    assert_eq!(s.file("add.crisp"), want.replace('|', "\n"));
    assert_eq!(s.row(1), "  2    let list = [");
    assert!(s.row(10).starts_with(" add.crisp "), "{}", s.row(10));
    assert!(s.row(10).ends_with(" 8:18   crisp"), "{}", s.row(10));
}

#[test]
fn line_breaks() {
    assert_eq!(after("a.crisp", "if x {}", &format!("{END}{LEFT}\r")), "if x {\n  |\n}");
    assert_eq!(after("a.crisp", "    a = b;", &format!("{END}{LEFT}{LEFT}\r")), "    a = \n    |b;");
    // no spaces are left behind in empty lines
    assert_eq!(after("a.txt", "    a", &format!("{END}\r\rb")), "    a\n\n    b|");
    assert_eq!(after("a.txt", "one two", &format!("{WORD_RIGHT}{DELETE}\r")), "one\n|two");
}

#[test]
fn erasing() {
    assert_eq!(after("a", "one two", &format!("{END}\x7f\x7f")), "one t|");
    assert_eq!(after("a", "one two", &format!("{END}\x08\x08")), "|");
    assert_eq!(after("a", "ab\ncd", &format!("{DOWN}\x7f")), "ab|cd");
    assert_eq!(after("a", "ab\ncd", &format!("{END}{DELETE}")), "ab|cd");
    // indentation goes away in steps
    assert_eq!(after("a.crisp", "    x\n  y", &format!("{HOME}\x7f")), "  |x\n  y");
    assert_eq!(after("a.crisp", "    x\n  y", &format!("{HOME}\x7f\x7f\x7f")), "|x\n  y");
    assert_eq!(after("a", "one two", &format!("{SHIFT_RIGHT}{SHIFT_RIGHT}\x7f")), "|e two");
}

#[test]
fn moving() {
    let text = "first line\n\tx\nthe last line";
    assert_eq!(after("a", text, &format!("{END}{DOWN}")), "first line\n\tx|\nthe last line");
    // up and down remember where they came from
    assert_eq!(after("a", text, &format!("{END}{DOWN}{DOWN}")), "first line\n\tx\nthe last l|ine");
    assert_eq!(after("a", text, DOWN), "first line\n|\tx\nthe last line");
    assert_eq!(after("a", text, &format!("{DOWN}{HOME}")), "first line\n\t|x\nthe last line");
    assert_eq!(after("a", text, &format!("{DOWN}{HOME}{HOME}")), "first line\n|\tx\nthe last line");
    assert_eq!(after("a", text, &format!("{BOTTOM}{UP}{UP}{UP}")), "|first line\n\tx\nthe last line");
    assert_eq!(
        after("a", text, &format!("{WORD_RIGHT}{WORD_RIGHT}{WORD_RIGHT}")),
        "first line\n|\tx\nthe last line"
    );
    assert_eq!(after("a", text, &format!("{LINE}3\r")), "first line\n\tx\n|the last line");
    assert_eq!(after("a", text, &format!("{LINE}3:5\r")), "first line\n\tx\nthe |last line");
    assert_eq!(after("a", text, &format!("{LINE}99\r")), "first line\n\tx\n|the last line");
}

#[test]
fn undoing() {
    let mut s = Session::new("a", "");
    s.keys("one two\rthree");
    assert_eq!(s.keys(UNDO).text(), "one two\n|");
    assert_eq!(s.keys(UNDO).text(), "one two|");
    assert_eq!(s.keys(UNDO).text(), "one |");
    assert_eq!(s.keys(REDO).text(), "one two|");
    assert_eq!(s.keys(REDO).keys(REDO).text(), "one two\nthree|");
    assert_eq!(s.keys(REDO).last_row(), "nothing left to redo");
    s.keys(&format!("{UNDO}{UNDO}4{REDO}"));
    assert_eq!(s.text(), "one two4|");
    // saved means saved, no matter how you get there
    s.keys(SAVE);
    assert!(!s.editor.buffer().text.modified());
    s.keys("5");
    assert!(s.editor.buffer().text.modified());
    s.keys(UNDO);
    assert!(!s.editor.buffer().text.modified());
    s.keys(UNDO);
    assert!(s.editor.buffer().text.modified());
    s.keys("6");
    s.keys(&UNDO.repeat(9));
    assert_eq!(s.text(), "|");
    assert!(s.editor.buffer().text.modified());
}

#[test]
fn clipboard() {
    let select_word = SHIFT_RIGHT.repeat(3);
    assert_eq!(after("a", "one two", &format!("{select_word}{CUT}{END}{PASTE}")), " twoone|");
    assert_eq!(after("a", "one two", &format!("{select_word}{COPY}{END}{PASTE}{PASTE}")), "one twooneone|");
    assert_eq!(after("a", "one two", &format!("{ALL}x")), "x|");
    // without a selection it is about whole lines
    assert_eq!(after("a", "1\n2\n3", &format!("{CUT}{DOWN}{PASTE}")), "2\n1\n|3");
    assert_eq!(after("a", "1\n2\n3", &format!("{BOTTOM}{CUT}{TOP}{PASTE}")), "3\n|1\n2");
    assert_eq!(after("a", "ab", &format!("{RIGHT}\x1b[200~x\r  y\r}}\x1b[201~")), "ax\n  y\n}|b");
}

#[test]
fn whole_lines() {
    let two = SHIFT_DOWN.repeat(2);
    assert_eq!(after("a", "1\n2\n3", ALT_DOWN), "2\n|1\n3");
    assert_eq!(after("a", "1\n2\n3", &format!("{DOWN}{two}{ALT_UP}")), "^2\n3|\n1");
    assert_eq!(after("a", "1\n2\n3", ALT_UP), "|1\n2\n3");
    assert_eq!(after("a", "1\n2\n3", &format!("{two}{ALT_DOWN}")), "3\n^1\n2|");
    assert_eq!(after("a", "1\n2\n3", "\x04"), "1\n|1\n2\n3");
    assert_eq!(after("a", "123", &format!("{RIGHT}{SHIFT_RIGHT}\x04")), "12^2|3");
    assert_eq!(after("a", "1\n2\n3", &format!("{DOWN}\x0b")), "1\n|3");
    assert_eq!(after("a", "1\n2", &format!("{DOWN}\x0b\x0b\x0b")), "|");
}

#[test]
fn indenting() {
    let two = SHIFT_DOWN.repeat(2);
    assert_eq!(after("a.crisp", "", "\tx\ty"), "  x y|");
    assert_eq!(after("a.txt", "", "a\tb"), "a   b|");
    assert_eq!(after("a.txt", "x\n\ty\n", "\tb"), "\tb|x\n\ty\n");
    assert_eq!(after("a.crisp", "a\n\nb\nc", &format!("{two}{SHIFT_DOWN}\t")), "^  a\n\n  b\n|c");
    assert_eq!(after("a.crisp", "    a\n  b\nc", &format!("{ALL}\x1b[Z")), "^  a\nb\nc|");
    let comment = format!("{ALL}{COMMENT}");
    assert_eq!(after("a.crisp", "  a\n\n    b", &comment), "^  // a\n\n  //   b|");
    assert_eq!(after("a.crisp", "  // a\n\n  //b", &comment), "^  a\n\n  b|");
    assert_eq!(after("a.sh", "ls", &format!("{RIGHT}{COMMENT}")), "# l|s");
}

#[test]
fn searching() {
    let text = "One two\nthree one\nfour ONE";
    let mut s = Session::new("a", text);
    s.keys(&format!("{FIND}one"));
    assert_eq!(s.text(), "^One| two\nthree one\nfour ONE");
    assert_eq!(s.last_row(), format!("find: one{}1 of 3", " ".repeat(63)));
    assert_eq!(s.keys("\r").text(), "One two\nthree ^one|\nfour ONE");
    assert!(s.last_row().ends_with("2 of 3"));
    assert_eq!(s.keys("\r\r").text(), "^One| two\nthree one\nfour ONE");
    assert_eq!(s.keys(UP).text(), "One two\nthree one\nfour ^ONE|");
    // large letters only find themselves
    assert_eq!(s.keys("\x08ON").text(), "One two\nthree one\nfour ^ON|E");
    assert!(s.last_row().ends_with("1 of 1"));
    s.keys("x");
    assert!(s.last_row().ends_with("not found"));
    s.keys(&format!("\x7f{ESCAPE}"));
    assert_eq!(s.text(), "One two\nthree one\nfour ON|E");
    // the last one is remembered
    s.keys(&format!("{FIND}e\x03"));
    assert_eq!(s.text(), "One two\nthree one\nfour ON|E");
    assert_eq!(s.keys("\x1bOR\x1bOR").text(), "On^e| two\nthree one\nfour ONE");
    assert_eq!(s.keys("\x1b[1;2R").text(), "One two\nthree one\nfour ON^E|");
}

#[test]
fn replacing() {
    let text = "a b a\nb a b";
    assert_eq!(after("a", text, &format!("{REPLACE}a\rcc\rynn")), "cc b a\nb a| b");
    assert_eq!(after("a", text, &format!("{REPLACE}a\raa\ra")), "aa b aa\nb aa| b");
    let mut s = Session::new("a", text);
    s.keys(&format!("{RIGHT}{REPLACE}a\r\r"));
    assert_eq!(s.last_row(), "remove this one?  y yes  n no  a all of them  esc stop");
    // from the cursor to the end, and then what is above
    assert_eq!(s.keys("y").text(), "a b \nb ^a| b");
    assert_eq!(s.keys("a").text(), "| b \nb  b");
    assert_eq!(s.last_row(), "replaced 3 places");
    assert_eq!(s.keys(UNDO).text(), "a b \nb a| b");
    s.keys(&format!("{REPLACE}nope\rx\r"));
    assert_eq!(s.last_row(), "no nope in here");
}

#[test]
fn files_stay_as_they_are() {
    for content in ["a\nb\n", "a\nb", "a\n\n", "\ta \r\nb\r\n", "a\r\nb\n", "ä日😀\u{301}\n", "x"] {
        let mut s = Session::new("a", content);
        s.keys(&format!("x\x7f{SAVE}"));
        assert_eq!(s.file("a"), content);
    }
    let mut s = Session::new("a", "a\r\nb\r\n");
    assert_eq!(s.keys(&format!("{END}\rx{SAVE}")).file("a"), "a\r\nx\r\nb\r\n");
    let mut s = Session::new("a", "");
    assert_eq!(s.keys(&format!("hello{SAVE}")).file("a"), "hello\n");
    assert_eq!(s.keys(&format!("\r{SAVE}")).file("a"), "hello\n");
    assert_eq!(s.last_row(), "saved 1 line");
    assert_eq!(s.keys(&format!("\r{SAVE}")).file("a"), "hello\n\n");
    assert_eq!(s.keys(&format!("{ALL}\x7f{SAVE}")).file("a"), "");

    // not text, so leave it alone
    let mut s = Session::new("a", "");
    s.disk.files.insert("/home/b".into(), (vec![0x7F, b'E', 0xFF, 0], 1));
    s.keys(&format!("{OPEN}b\r"));
    assert_eq!(s.last_row(), "this isn't text, so it can't be changed here");
    let before = s.text();
    s.keys("x");
    assert_eq!(s.last_row(), "this can't be changed");
    s.keys(&format!("\r{DELETE}{CUT}{PASTE}\x04\x0b\t{REPLACE}E\rx\ra"));
    assert_eq!(s.text(), before);
    s.keys(SAVE);
    assert_eq!(s.last_row(), "this can't be saved, some of it would get lost");
}

#[test]
fn saving() {
    let mut s = Session::new("notes", "old\n");
    s.disk.files.insert("/home/other".into(), (b"other\n".to_vec(), 1));
    s.disk.full = true;
    s.keys(&format!("x{SAVE}"));
    assert_eq!(s.last_row(), "not saved: no space left");
    s.disk.full = false;
    // somebody else was faster
    s.disk.write("/home/notes", b"new\n").unwrap();
    s.keys(SAVE);
    assert_eq!(s.last_row(), "notes was changed by something else. overwrite it?  y yes  n no");
    assert_eq!(s.keys("n").file("notes"), "new\n");
    assert_eq!(s.keys(&format!("{SAVE}y")).file("notes"), "xold\n");
    // under another name
    s.keys("\x1bs");
    assert_eq!(s.last_row(), "save as: /home/notes");
    s.keys("\x15oth\t\r");
    assert_eq!(s.last_row(), "other exists already. overwrite it?  y yes  n no");
    s.keys("y");
    assert_eq!((s.file("notes"), s.file("other")), ("xold\n".into(), "xold\n".into()));
    assert!(s.row(10).starts_with(" other "));
}

#[test]
fn several_files() {
    let mut s = Session::new("a", "1\n");
    s.disk.files.insert("/home/bcd.crisp".into(), (b"2\n".to_vec(), 1));
    s.keys(&format!("{OPEN}b\t\r"));
    assert_eq!(s.text(), "|2\n");
    assert!(s.row(10).contains("file 2 of 2"));
    s.keys(&format!("{COPY}\x1b[17~{PASTE}"));
    assert_eq!(s.text(), "2\n|1\n");
    s.keys(&format!("{OPEN}/home/bcd.crisp\rx{OPEN}/home\r"));
    assert_eq!(s.last_row(), "/home: is a directory");
    assert_eq!(s.text(), "x|2\n");
    // both are different now
    s.keys(QUIT);
    assert_eq!(s.last_row(), "save a?  y yes  n no  esc back to the text");
    s.keys("?y");
    assert_eq!(s.file("a"), "2\n1\n");
    assert_eq!(s.last_row(), "save bcd.crisp?  y yes  n no  esc back to the text");
    s.keys("\x03");
    assert_eq!((s.text(), &s.wish), ("x|2\n".into(), &Wish::Nothing));
    s.keys(&format!("{QUIT}n"));
    assert_eq!((s.file("bcd.crisp"), &s.wish), ("2\n".into(), &Wish::Quit));

    // a no is forgotten when it all gets called off
    let mut s = Session::new("a", "1\n");
    s.keys(&format!("x\x0ey{QUIT}n"));
    assert_eq!(s.last_row(), "save new file?  y yes  n no  esc back to the text");
    s.keys(&format!("\x03{QUIT}"));
    assert_eq!(s.last_row(), "save a?  y yes  n no  esc back to the text");
    assert_eq!((s.keys("NN").file("a"), &s.wish), ("1\n".into(), &Wish::Quit));

    let mut s = Session::new("a", "1\n");
    s.keys(&format!("x{CLOSE}y"));
    assert_eq!((s.file("a"), &s.wish), ("x1\n".into(), &Wish::Quit));
    // a file without a name asks for one first
    let mut s = Session::new("a", "1\n");
    s.keys(&format!("\x0ehello{QUIT}ynew\r"));
    assert_eq!((s.file("new"), &s.wish), ("hello\n".into(), &Wish::Quit));
}

#[test]
fn help() {
    let mut s = Session::new("a", "1\n");
    s.keys(HELP);
    assert_eq!(s.last_row(), "/share/help/edit is missing");
    s.disk.write("/share/help/edit", b"edit: write texts\n").unwrap();
    assert_eq!(s.keys(HELP).last_row(), "F1 or esc goes back to your text");
    assert_eq!(s.keys("x").text(), "|edit: write texts\n");
    assert_eq!(s.keys(HELP).text(), "|1\n");
    assert_eq!(s.keys(&format!("{HELP}\x03\x1b")).text(), "|1\n");
    s.keys(&format!("{HELP}\x1b[17~"));
    assert_eq!((s.text(), &s.wish), ("|1\n".into(), &Wish::Nothing));
    assert_eq!(s.keys(CLOSE).wish, Wish::Quit);
}

#[test]
fn a_paste_without_end() {
    let mut s = Session::new("a", "1\n");
    s.keys("\x1b[200~ab\rc\x13");
    assert_eq!(s.text(), "|1\n");
    assert_eq!(s.keys("\x1b").text(), "ab\nc|1\n");
    assert_eq!(s.keys("d").text(), "ab\ncd|1\n");
}

#[test]
fn running() {
    let mut s = Session::new("a.crisp", "let x = 1;\nprint(x;\n");
    s.keys(RUN);
    assert_eq!((s.last_row(), &s.wish), ("line 2: expected ) after arguments, got ;".into(), &Wish::Nothing));
    assert_eq!(s.text(), "let x = 1;\n|print(x;\n");
    s.keys(SAVE);
    assert_eq!(s.last_row(), "saved, but line 2: expected ) after arguments, got ;");
    s.keys(&format!("{END}{LEFT}){RUN}"));
    assert_eq!(s.file("a.crisp"), "let x = 1;\nprint(x);\n");
    assert_eq!(s.wish, Wish::Run("/home/a.crisp".into()));
    s.editor.ran(Some((1, "undefined variable: y".into())));
    s.draw();
    assert_eq!((s.text(), s.last_row()), ("|let x = 1;\nprint(x);\n".into(), "undefined variable: y".into()));
    let mut s = Session::new("a.txt", "hello");
    assert_eq!(s.keys(RUN).last_row(), "only .crisp and .sh files can run");
}

#[test]
fn completing_words() {
    let text = "let number = 1;\nlet nummer = 2;\n";
    let mut s = Session::new("a.crisp", text);
    s.keys(&format!("{DOWN}{DOWN}n{COMPLETE}"));
    assert_eq!(s.text(), "let number = 1;\nlet nummer = 2;\nnummer|");
    s.keys(COMPLETE);
    assert!(s.text().contains("\nnumber|"));
    s.keys(COMPLETE);
    assert!(s.text().contains("\nnil|"));
    s.keys(&format!("{COMPLETE}{COMPLETE}"));
    assert!(s.text().contains("\nn|"));
    s.keys(&format!("xyz{COMPLETE}"));
    assert_eq!(s.last_row(), "no word starts with nxyz");
}

#[test]
fn colors() {
    let paint = |language: Language, line: &str, start| {
        let mut classes = vec![];
        let end = language.paint(&line.chars().collect::<Vec<_>>(), start, &mut classes);
        let letter = |c| match c {
            Class::Plain => ' ',
            Class::Keyword => 'k',
            Class::Constant => 'c',
            Class::Builtin => 'b',
            Class::Name => 'n',
            Class::Text => 't',
            Class::Comment => '/',
        };
        (classes.into_iter().map(letter).collect::<String>(), end)
    };
    let normal = State::Normal;
    let crisp = |line, start| paint(Language::Crisp, line, start);
    assert_eq!(
        crisp(r#"let a1 = -1.5e3; // it's"#, normal),
        ("kkk       ccccc  //////".replace("  //////", "  ///////"), normal)
    );
    assert_eq!(
        crisp(r#"fn add(a) { print("x\"y" + str(nil)); }"#, normal).0,
        "kk nnn      bbbbb tttttt   bbb ccc     "
    );
    assert_eq!(crisp(r#"x = "one"#, normal), ("    tttt".into(), State::Text('"')));
    assert_eq!(crisp(r#"two" + 1"#, State::Text('"')), ("tttt   c".into(), normal));
    let shell = |line| paint(Language::Shell, line, normal);
    assert_eq!(shell("cat 'a b' $1 | sort -n > \"$2\" # yes").0, "bbb ttttt cc k bbbb    k tttt /////");
    assert_eq!(shell("echo a#b; ls").0, "bbbb    k bb");
    // a string that goes over many lines, and ends somewhere else after a change
    let mut s = Session::new("a.crisp", "a = \"\nlet\nlet\";\nlet");
    let color = |s: &Session, y: usize| s.term.row(y)[5].fg;
    let (text, keyword) = (color(&s, 1), color(&s, 3));
    assert_ne!(text, keyword);
    s.keys(&format!("{END}x\""));
    assert_eq!((color(&s, 1), color(&s, 2)), (keyword, keyword));
    assert_eq!(color(&s, 3), text);
}

#[test]
fn pairs_of_brackets() {
    let mut s = Session::new("a.crisp", "fn f(a) {\n  print(\")\", [1, (2)]);\n}");
    let marked = |s: &Session| {
        let mut found = vec![];
        for y in 0..3 {
            let row = s.term.row(y);
            found.extend((0..80).filter(|x| row[*x].style & term::UNDERLINE != 0).map(|x| (x - 5, y)));
        }
        found
    };
    s.keys(&RIGHT.repeat(4));
    assert_eq!(marked(&s), [(4, 0), (6, 0)]);
    s.keys(END);
    assert_eq!(marked(&s), [(8, 0), (0, 2)]);
    s.keys(DOWN);
    assert_eq!(marked(&s), []); // nothing at that place
    s.keys(&format!("{END}{LEFT}"));
    assert_eq!(marked(&s), [(7, 1), (21, 1)]);
}

#[test]
fn wide_and_long() {
    let long: String = (0..30).map(|i| format!("{i:03} ")).collect();
    let mut s = Session::with_size(40, 10, "a", &format!("{long}\n\tx\n"));
    assert_eq!(s.row(0), "  1  000 001 002 003 004 005 006 007 00›");
    s.keys(END);
    assert_eq!(s.row(0), "  1  ‹ 024 025 026 027 028 029");
    s.keys(HOME);
    assert_eq!(s.row(0), "  1  000 001 002 003 004 005 006 007 00›");
    assert_eq!(s.keys(DOWN).row(1), "  2      x");
    s.keys("\x1b[8;5;60t");
    assert_eq!((s.row(1), &s.wish), ("  2      x".into(), &Wish::Redraw));
    assert!(s.row(3).ends_with("text"));

    let lines: String = (1..=100).map(|i| format!("line {i}\n")).collect();
    let mut s = Session::with_size(40, 12, "a", &lines);
    s.keys("\x1b[6~");
    assert_eq!((s.row(0), s.editor.buffer().cursor.line), ("  7  line 7".into(), 9));
    s.keys("\x1b[5~");
    assert_eq!((s.row(0), s.editor.buffer().cursor.line), ("  1  line 1".into(), 0));
    s.keys(BOTTOM);
    assert_eq!((s.row(0), s.row(9)), (" 92  line 92".into(), "101".into()));
    s.keys("\x1b[1;5A\x1b[1;5A");
    assert_eq!((s.row(0), s.editor.buffer().cursor.line), (" 90  line 90".into(), 95));
    s.keys(&format!("{LINE}50\r"));
    assert_eq!(s.row(5), " 50  line 50");
}

/// small and always the same numbers, see xorshift
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

#[test]
fn any_change_can_be_undone() {
    let mut random = Random(88172645463325252);
    let content = |text: &Text| text.part(Pos::default(), text.end());
    for _ in 0..200 {
        let mut text = Text::new("one\ntwo\n\nthree");
        let mut states = vec![content(&text)];
        for _ in 0..random.below(30) {
            text.begin(Kind::Other, Pos::default());
            let before = content(&text);
            let mut want = before.clone();
            for _ in 0..1 + random.below(3) {
                // the same change to a plain string
                let all: Vec<char> = want.chars().collect();
                let from = random.below(all.len() + 1);
                let to = from + random.below((all.len() - from).min(8) + 1);
                let new = ["", "x", "yes\n", "\n\n", "a\nb"][random.below(5)];
                let place = |at: usize| {
                    let before: String = all[..at].iter().collect();
                    pos(before.matches('\n').count(), before.rsplit('\n').next().unwrap().chars().count())
                };
                let end = text.replace(place(from), place(to), new);
                want = all[..from].iter().collect::<String>() + new + &all[to..].iter().collect::<String>();
                assert_eq!(content(&text), want);
                assert_eq!(text.part(place(from), end), new);
            }
            text.end_step(Kind::Other, Pos::default());
            if want != before {
                states.push(want);
            }
        }
        // a step can end up where it began
        while text.undo().is_some() {}
        assert_eq!(content(&text), states[0]);
        while text.redo().is_some() {}
        assert_eq!(content(&text), *states.last().unwrap());
    }
}

#[test]
fn random_keys() {
    let keys = [
        "a",
        "b",
        " ",
        "{",
        "}",
        "(",
        "\"",
        "/",
        "\r",
        "\t",
        "\x7f",
        "\x08",
        "ä",
        "\n",
        UP,
        DOWN,
        LEFT,
        RIGHT,
        HOME,
        END,
        DELETE,
        SHIFT_DOWN,
        SHIFT_RIGHT,
        SHIFT_END,
        "\x1b[1;2A",
        "\x1b[1;2D",
        TOP,
        BOTTOM,
        WORD_RIGHT,
        "\x1b[1;5D",
        ALT_UP,
        ALT_DOWN,
        "\x1b[5~",
        "\x1b[6~",
        "\x1b[1;5A",
        "\x1b[1;5B",
        UNDO,
        UNDO,
        REDO,
        CUT,
        COPY,
        PASTE,
        ALL,
        COMMENT,
        COMPLETE,
        "\x04",
        "\x0b",
        "\x1b[Z",
        "\x06a\r\x03",
        "\x06b\r\x1b",
        "\x12a\rbb\ryna",
        "\x12b\r\ra",
        "\x07\x33\r",
        "\x1b[17~",
        "\x0e",
        "\x1b[200~x\ry\x1b[201~",
        "\x1b[8;5;20t",
        "\x1b[8;12;60t",
        "\x1b[8;3;10t",
    ];
    let mut random = Random(1234567890123);
    let start = "fn f(a) {\n  let b = \"text\";\n\n\treturn [a, b];\n}\n// the end\n";
    // more of them: EDIT_KEYS=5000
    let rounds = std::env::var("EDIT_KEYS").map_or(120, |n| n.parse().unwrap());
    for _ in 0..rounds {
        let mut s = Session::with_size(50, 9, "a.crisp", start);
        let mut pressed = vec![];
        for _ in 0..150 {
            let key = keys[random.below(keys.len())];
            pressed.push(key);
            s.keys(key);
            let b = s.editor.buffer();
            assert_eq!(b.text.clamp(b.cursor), b.cursor, "after {pressed:?}");
            assert!(b.mark.is_none_or(|mark| b.text.clamp(mark) == mark), "after {pressed:?}");
        }
        for b in &mut s.editor.buffers {
            while b.undo() {}
            assert!(!b.text.modified());
            assert_eq!(b.content(), if b.path.is_some() { start } else { "" }, "after {pressed:?}");
            while b.redo() {}
        }
    }
}
