// the line editor and the key parser, watched through the terminal of the kernel

use rt::keys::{parse, Code, Key};
use rt::line::{Completion, End, Line};
use term::Term;

const PROMPT: &str = "\x1b[1m/home\x1b[0m> ";

fn keys(mut bytes: &[u8]) -> Vec<Key> {
    let mut keys = vec![];
    while !bytes.is_empty() {
        let (key, len) = parse(bytes).unwrap_or((Key::new(Code::Escape), 1));
        keys.push(key);
        bytes = &bytes[len..];
    }
    keys
}

fn screen(term: &Term) -> String {
    let row = |y| term.row(y).iter().map(|c| c.ch).collect::<String>().trim_end().to_string();
    let rows: Vec<String> = (0..term.size().1).map(row).collect();
    rows.join("\n").trim_end().to_string()
}

fn files(before: &str) -> Completion {
    let start = before.rfind(' ').map_or(0, |i| i + 1);
    let names = ["cat", "clear", "crisp", "docs/", "döner"];
    let options = names.iter().filter(|n| n.starts_with(&before[start..]));
    Completion {
        start: before[..start].chars().count(),
        options: options.map(|n| (n.to_string(), n.to_string())).collect(),
    }
}

/// types this, gives (what is on the screen, where the cursor is, how it ended)
fn typed(columns: usize, history: &[&str], input: &str) -> (String, (usize, usize), Option<End>) {
    let history: Vec<String> = history.iter().map(|s| s.to_string()).collect();
    let mut term = Term::new(columns, 12);
    let mut out = String::new();
    let mut line = Line::new(PROMPT, columns, &history, &mut out);
    let mut end = None;
    for key in keys(input.as_bytes()) {
        end = line.key(key, &mut files, &mut out);
        if end.is_some() {
            break;
        }
    }
    term.write(out.as_bytes());
    (screen(&term), term.cursor(), end)
}

fn line(history: &[&str], input: &str) -> String {
    match typed(40, history, &format!("{input}\r")).2 {
        Some(End::Line(line)) => line,
        end => panic!("{input:?} gave {end:?}"),
    }
}

const UP: &str = "\x1b[A";
const DOWN: &str = "\x1b[B";
const RIGHT: &str = "\x1b[C";
const LEFT: &str = "\x1b[D";

#[test]
fn keys_of_a_terminal() {
    let key = |s: &str| keys(s.as_bytes()).into_iter().next().unwrap();
    let held = |code, ctrl, alt, shift| Key { code, ctrl, alt, shift };
    assert_eq!(key("a"), Key::new(Code::Char('a')));
    assert_eq!(key("ü"), Key::new(Code::Char('ü')));
    assert_eq!(key("😀"), Key::new(Code::Char('😀')));
    assert_eq!(key("\x01"), held(Code::Char('a'), true, false, false));
    assert_eq!(key("\x1bx"), held(Code::Char('x'), false, true, false));
    assert_eq!(key("\x1b"), Key::new(Code::Escape));
    assert_eq!(key("\x1b[A"), Key::new(Code::Up));
    assert_eq!(key("\x1bOP"), Key::new(Code::F(1)));
    assert_eq!(key("\x1b[15~"), Key::new(Code::F(5)));
    assert_eq!(key("\x1b[24~"), Key::new(Code::F(12)));
    assert_eq!(key("\x1b[1;2D"), held(Code::Left, false, false, true));
    assert_eq!(key("\x1b[1;5C"), held(Code::Right, true, false, false));
    assert_eq!(key("\x1b[3;5~"), held(Code::Delete, true, false, false));
    assert_eq!(key("\x1b[Z"), held(Code::Tab, false, false, true));
    assert_eq!(key("\x1b[8;40;128t"), Key::new(Code::Size(128, 40)));
    // it can come at any time, even after the escape key or half of another one
    for start in ["\x1b", "\x1b[", "\x1b[1;"] {
        let bytes = [start, "\x1b[8;40;128t"].concat();
        let (_, len) = parse(bytes.as_bytes()).unwrap();
        assert_eq!(&bytes[len..], "\x1b[8;40;128t");
    }
    assert_eq!(key("\x1b[200~"), Key::new(Code::PasteStart));
    // a mouse. only the left button counts, and only when it goes down
    assert_eq!(key("\x1b[<0;239;80M"), Key::new(Code::Click(238, 79)));
    assert_eq!(key("\x1b[<0;0;0M"), Key::new(Code::Click(0, 0)));
    for other in ["\x1b[<0;5;5m", "\x1b[<2;5;5M", "\x1b[<64;5;5M", "\x1b[<65;5;5M", "\x1b[<35;5;5M"] {
        assert_eq!(keys(other.as_bytes()), [Key::new(Code::Unknown)], "{other:?}");
    }
    // not complete yet
    for part in ["\x1b", "\x1b[", "\x1b[1;", "\x1bO", "\x1b[<", "\x1b[<0;5;5"] {
        assert_eq!(parse(part.as_bytes()), None, "{part:?}");
    }
    assert_eq!(parse(&"ü".as_bytes()[..1]), None);
    // broken bytes don't get stuck
    assert_eq!(keys(b"\xFFa\xC3a").iter().filter(|k| k.code == Code::Char('a')).count(), 2);
}

#[test]
fn editing() {
    assert_eq!(line(&[], "hello"), "hello");
    assert_eq!(line(&[], "helo\x7f\x7fllo"), "hello");
    assert_eq!(line(&[], &format!("held{LEFT}{LEFT}l{RIGHT}{RIGHT}{RIGHT}!")), "helld!");
    assert_eq!(line(&[], "world\x01hello \x05!"), "hello world!");
    assert_eq!(line(&[], &format!("abc{LEFT}\x1b[3~")), "ab");
    assert_eq!(line(&[], "one two three\x17\x17four"), "one four");
    assert_eq!(line(&[], "one two\x1b[1;5D\x0b\x01\x19 "), "two one ");
    assert_eq!(line(&[], "nothing\x15"), "");
    assert_eq!(typed(40, &[], "\x04").2, Some(End::Eof));
    assert_eq!(typed(40, &[], "abc\x03").2, Some(End::Interrupted));
}

#[test]
fn history() {
    let old = ["ls", "cat a", "cat b", "cat b", "pwd"];
    assert_eq!(line(&old, UP), "pwd");
    assert_eq!(line(&old, &format!("{UP}{UP}{UP}")), "cat a");
    assert_eq!(line(&old, &format!("{UP}{UP}{UP}{UP}{UP}{UP}{DOWN}")), "cat a");
    assert_eq!(line(&old, &format!("new{UP}{DOWN}er")), "newer");
    // only what starts the same way
    assert_eq!(line(&old, &format!("l{UP}{UP}")), "ls");
    assert_eq!(line(&old, &format!("cat{UP}{UP}{DOWN}{DOWN} c")), "cat c");
}

#[test]
fn completion() {
    assert_eq!(line(&[], "ca\tx"), "cat x");
    assert_eq!(line(&[], "cat do\tx"), "cat docs/x");
    assert_eq!(line(&[], "c\tr\t"), "crisp ");
    assert_eq!(line(&[], "nope\t"), "nope");
    // the word in the middle of the line
    assert_eq!(line(&[], &format!("ca x{LEFT}{LEFT}\t")), "cat  x");
    let (text, cursor, _) = typed(40, &[], "c\t");
    assert_eq!(text, "/home> c\ncat    clear  crisp\n/home> c");
    assert_eq!(cursor, (8, 2));
}

#[test]
fn long_lines_wrap() {
    // the prompt has 7 letters, so 13 more fill a row of 20
    let (text, cursor, _) = typed(20, &[], "abcdefghijklm");
    assert_eq!((text.as_str(), cursor), ("/home> abcdefghijklm", (0, 1)));
    let (text, cursor, _) = typed(20, &[], "abcdefghijklmnop");
    assert_eq!((text.as_str(), cursor), ("/home> abcdefghijklm\nnop", (3, 1)));
    // to the start, insert something, everything moves on
    let (text, cursor, _) = typed(20, &[], "abcdefghijklmnop\x01>>");
    assert_eq!((text.as_str(), cursor), ("/home> >>abcdefghijk\nlmnop", (9, 0)));
    // back to a single row, nothing is left over
    let (text, cursor, _) = typed(20, &[], "abcdefghijklmnop\x7f\x7f\x7f\x7f");
    assert_eq!((text.as_str(), cursor), ("/home> abcdefghijkl", (19, 0)));
    // enter in the middle leaves all of it on the screen
    let (text, cursor, _) = typed(20, &[], "abcdefghijklmnopqrstuvwxyz0123456789\x01\r");
    assert_eq!(text, "/home> abcdefghijklm\nnopqrstuvwxyz0123456\n789");
    assert_eq!(cursor, (0, 3));
}
