use term::{Cell, Color, Shape, Term, BOLD, REVERSE};

fn screen(t: &Term) -> Vec<String> {
    let (_, rows) = t.size();
    let line = |y| t.row(y).iter().map(|c: &Cell| c.ch).collect::<String>().trim_end().to_string();
    let mut all: Vec<String> = (0..rows).map(line).collect();
    while all.last().is_some_and(|l| l.is_empty()) {
        all.pop();
    }
    all
}

/// 10 x 4 screen after writing this
fn after(text: &str) -> Term {
    let mut t = Term::new(10, 4);
    t.write(text.as_bytes());
    t
}

#[track_caller]
fn shows(text: &str, want: &[&str]) -> Term {
    let t = after(text);
    assert_eq!(screen(&t), want, "{text:?}");
    t
}

#[test]
fn text_and_control_characters() {
    shows("ab\r\ncd", &["ab", "cd"]);
    shows("ab\ncd", &["ab", "  cd"]);
    shows("abc\rX", &["Xbc"]);
    shows("abc\x08\x08X", &["aXc"]);
    shows("a\tb", &["a       b"]);
    shows("1\r\n2\r\n3\r\n4\r\n5", &["2", "3", "4", "5"]);
    shows("a\x07\x00b\x7f", &["ab"]);
}

#[test]
fn the_last_column_waits_with_the_line_break() {
    let t = shows("0123456789", &["0123456789"]);
    assert_eq!(t.cursor(), (9, 0));
    shows("0123456789X", &["0123456789", "X"]);
    shows("0123456789\r\nX", &["0123456789", "X"]);
    shows("0123456789\x1b[KX", &["012345678", "X"]);
    shows("\x1b[?7l0123456789XY", &["012345678Y"]);
}

#[test]
fn utf8() {
    shows("äöü→√", &["äöü→√"]);
    shows("e\u{301}!", &["e!"]);
    let mut t = Term::new(10, 4);
    for part in ["→".as_bytes(), b"\xE2\x86", b"a", b"\xFF", b"\xC0\x80", b"\xED\xA0\x80", b"\xE2\x1b[1mb"]
    {
        t.write(part);
    }
    assert_eq!(screen(&t), ["→\u{FFFD}a\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}b"]);
    assert_eq!(t.row(0)[8].style, BOLD);
}

#[test]
fn moving_the_cursor() {
    shows("\x1b[2;3HX\x1b[HY", &["Y", "  X"]);
    shows("\x1b[3;3H\x1b[AX\x1b[BX\x1b[4DX\x1b[2CX", &["", "  X", "X  X"]);
    let t = after("\x1b[99;99H");
    assert_eq!(t.cursor(), (9, 3));
    shows("abc\x1b[GX\x1b[3dY\x1b[EZ\x1b[2FW", &["Xbc", "W", " Y", "Z"]);
    shows("ab\x1b7\x1b[31mcd\x1b8X", &["abXd"]);
    shows("ab\x1b[scd\x1b[uX", &["abXd"]);
    shows("a\x1bMb", &[" b", "a"]);
}

#[test]
fn erasing() {
    let full = "0123456789\r\n0123456789\r\n0123456789\x1b[2;5H";
    shows(&format!("{full}\x1b[K"), &["0123456789", "0123", "0123456789"]);
    shows(&format!("{full}\x1b[1K"), &["0123456789", "     56789", "0123456789"]);
    shows(&format!("{full}\x1b[2K"), &["0123456789", "", "0123456789"]);
    shows(&format!("{full}\x1b[J"), &["0123456789", "0123"]);
    shows(&format!("{full}\x1b[1J"), &["", "     56789", "0123456789"]);
    shows(&format!("{full}\x1b[2J"), &[]);
    shows(&format!("{full}\x1b[2X"), &["0123456789", "0123  6789", "0123456789"]);
    shows(&format!("{full}\x1b[2P"), &["0123456789", "01236789", "0123456789"]);
    shows(&format!("{full}\x1b[2@"), &["0123456789", "0123  4567", "0123456789"]);
    let t = after("\x1b[44m\x1b[K");
    assert_eq!(t.row(0)[5].bg, Color::index(4));
}

#[test]
fn scrolling_parts_of_the_screen() {
    let full = "a\r\nb\r\nc\r\nd";
    shows(&format!("{full}\x1b[2;3r\x1b[3;1H\nX"), &["a", "c", "X", "d"]);
    shows(&format!("{full}\x1b[2;3r\x1b[2;1H\x1bMX"), &["a", "X", "b", "d"]);
    shows(&format!("{full}\x1b[2;1H\x1b[L"), &["a", "", "b", "c"]);
    shows(&format!("{full}\x1b[2;1H\x1b[M"), &["a", "c", "d"]);
    shows(&format!("{full}\x1b[2S"), &["c", "d"]);
    shows(&format!("{full}\x1b[99T"), &[]);
    // the line below the region stays when the cursor is there
    shows("\x1b[1;2r\x1b[4;1Hx\ny", &["", "", "", "xy"]);
}

#[test]
fn colors() {
    let t = after(
        "\x1b[1;31ma\x1b[38;5;200mb\x1b[48;2;1;2;3mc\x1b[0md\x1b[7me\x1b[27;93mf\x1b[38:2:9:8:7mg\x1b[mh",
    );
    let r = t.row(0);
    assert_eq!((r[0].fg, r[0].style), (Color::index(1), BOLD));
    assert_eq!(r[1].fg, Color::index(200));
    assert_eq!(r[2].bg, Color::rgb(1, 2, 3));
    assert_eq!(r[3], Cell { ch: 'd', ..Cell::BLANK });
    assert_eq!(r[4].style, REVERSE);
    assert_eq!((r[5].fg, r[5].style), (Color::index(11), 0));
    assert_eq!(r[6].fg, Color::rgb(9, 8, 7));
    assert_eq!(r[7], Cell { ch: 'h', ..Cell::BLANK });

    let theme = core::array::from_fn(|i| i as u32);
    for (color, want) in [
        (Color::DEFAULT, 0x777777),
        (Color::index(3), 3),
        (Color::index(16), 0),
        (Color::index(196), 0xFF0000),
        (Color::index(67), 0x5F87AF),
        (Color::index(232), 0x080808),
        (Color::index(255), 0xEEEEEE),
        (Color::rgb(1, 2, 3), 0x010203),
    ] {
        assert_eq!(color.resolve(&theme, 0x777777), want);
    }
}

#[test]
fn the_other_screen_and_history() {
    let mut t = shows("1\r\n2\r\n3\r\n4\r\n5\r\n6\x1b[?1049h\x1b[HX\n\n\n\n\n", &[]);
    assert_eq!(t.history().len(), 2);
    t.write(b"\x1b[?1049l!");
    assert_eq!(screen(&t), ["3", "4", "5", "6!"]);
    let old: Vec<char> = t.history().iter().map(|l| l[0].ch).collect();
    assert_eq!(old, ['1', '2']);
    t.write(b"\x1b[3J");
    assert!(t.history().is_empty());
}

#[test]
fn unknown_sequences_leave_no_trace() {
    shows("a\x1b]0;title\x07b\x1b]8;;x\x1b\\c\x1b(Bd\x1b[?2004he\x1b[>cf\x1b=g", &["abcdefg"]);
    let t = after("\x1b[5 q\x1b[?25l");
    assert_eq!((t.cursor_shape, t.cursor_visible), (Shape::Bar, false));
    let t = after("\x1b[5 q\x1b[?25l\x1b[31mx\x1bc");
    assert_eq!((t.cursor_shape, t.cursor_visible, t.cursor()), (Shape::Block, true, (0, 0)));
}

#[test]
fn resizing() {
    let mut t = after("one\r\ntwo\r\nthree\r\nfour");
    t.resize(4, 2);
    assert_eq!((screen(&t), t.cursor()), (vec!["thre".into(), "four".into()], (3, 1)));
    t.resize(8, 5);
    t.write(b"!");
    assert_eq!(screen(&t), ["thre", "fou!"]);
}

#[test]
fn what_no_longer_fits_goes_to_the_history() {
    let past = |t: &Term| -> Vec<String> {
        t.history().iter().map(|line| line.iter().map(|c| c.ch).collect()).collect()
    };
    let mut t = after("one\r\ntwo\r\nthree\r\nfour");
    t.resize(4, 2);
    assert_eq!(past(&t), ["one", "two"]);
    t.write(b"\r\n5");
    assert_eq!(past(&t), ["one", "two", "thre"]);

    // a full-screen program at its first line, and behind it a prompt in the last one
    let mut t = after("1\r\n2\r\n3\r\n> \x1b[?1049hX");
    t.write(b"\x1b[HY");
    t.resize(10, 2);
    assert_eq!((screen(&t), past(&t)), (vec!["Y".into()], vec!["1".into(), "2".into()]));
    t.write(b"\x1b[?1049l!");
    assert_eq!(screen(&t), ["3", "> !"]);

    // the other way round. what the program had in its first lines is not worth keeping
    let mut t = after("> \x1b[?1049h\x1b[Hgone\x1b[4;1HX");
    t.resize(10, 2);
    assert_eq!((screen(&t), past(&t)), (vec!["".into(), "X".into()], vec![]));
    t.write(b"\x1b[?1049l!");
    assert_eq!(screen(&t), ["> !"]);
}

#[test]
fn changes_are_reported_once() {
    let mut t = after("");
    assert_eq!(t.take_changes(), (0, 4));
    let (from, to) = t.take_changes();
    assert!(from >= to);
    t.write(b"\x1b[2;1Hx\x1b[3;1Hy");
    assert_eq!(t.take_changes(), (1, 3));
}

#[test]
fn garbage_does_not_panic() {
    let mut seed = 1u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let bits: Vec<&[u8]> = vec![
        b"\x1b[", b";", b"9", b"0", b"65535", b"?", b" q", b"H", b"J", b"K", b"L", b"M", b"P", b"@", b"X",
        b"S", b"T", b"m", b"r", b"h", b"l", b"1049", b"2", b"3", b"\x1b7", b"\x1b8", b"\x1bM", b"\x1bD",
        b"\n", b"\r", b"\t", b"abc", b"\xe2", b"\x86", b"A", b"B", b"C", b"D", b"38;5;", b"\x1bc", b"\x1b]",
        b"\x07",
    ];
    for _ in 0..200 {
        let mut t = Term::new(2 + next() % 20, 2 + next() % 8);
        for _ in 0..2000 {
            t.write(bits[next() % bits.len()]);
            if next() % 500 == 0 {
                t.resize(1 + next() % 30, 1 + next() % 10);
            }
            let ((x, y), (w, h)) = (t.cursor(), t.size());
            assert!(x < w && y < h);
        }
    }
}
