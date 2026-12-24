// does the terminal really show what was drawn?

use rt::screen::{Color, Screen, Style, BOLD, DIM, REVERSE, UNDERLINE};
use term::Term;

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

fn compare(screen: &Screen, term: &Term) {
    let color = |color| match color {
        None => term::Color::DEFAULT,
        Some(Color::Number(n)) => term::Color::index(n),
        Some(Color::Mix(r, g, b)) => term::Color::rgb(r, g, b),
    };
    let (columns, rows) = screen.size();
    for y in 0..rows {
        for x in 0..columns {
            let (want, got) = (screen.cell(x, y), term.row(y)[x]);
            let flags = [
                (BOLD, term::BOLD),
                (DIM, term::DIM),
                (UNDERLINE, term::UNDERLINE),
                (REVERSE, term::REVERSE),
            ];
            let flags = flags.iter().filter(|f| want.style.flags & f.0 != 0).map(|f| f.1).sum();
            let same = want.ch == got.ch && color(want.style.bg) == got.bg && got.style == flags;
            assert!(same && (want.ch == ' ' || color(want.style.fg) == got.fg), "{x} {y}: {want:?} {got:?}");
        }
    }
}

const fn mixed(fg: [u8; 3], bg: [u8; 3]) -> Style {
    Style { fg: Some(Color::Mix(fg[0], fg[1], fg[2])), bg: Some(Color::Mix(bg[0], bg[1], bg[2])), flags: 0 }
}

const STYLES: [Style; 9] = [
    Style::PLAIN,
    Style::color(2),
    Style::color(13).with(BOLD),
    Style::color(200).on(17),
    Style::PLAIN.on(236),
    Style::PLAIN.with(REVERSE | UNDERLINE),
    mixed([255, 0, 9], [10, 99, 100]),
    mixed([255, 0, 9], [200, 109, 90]).with(BOLD),
    Style { bg: None, ..mixed([1, 2, 3], [0; 3]) },
];

#[test]
fn any_picture() {
    let mut random = Random(88172645463325252);
    for _ in 0..60 {
        let (columns, rows) = (2 + random.below(50), 2 + random.below(20));
        let (mut screen, mut term) = (Screen::new(columns, rows), Term::new(columns, rows));
        let mut lines: Vec<(String, usize)> = vec![];
        let mut top = 0;
        for _ in 0..40 {
            // a text that changes a bit, moves a bit, and sometimes a lot
            for _ in 0..random.below(4) {
                let at = random.below(lines.len() + 1);
                let len = random.below(columns * 5 / 4);
                let letters = ['a', 'b', ' ', ' ', 'ä', '日', '\u{301}', '\x07', '│'];
                let text = (0..len).map(|_| letters[random.below(letters.len())]).collect();
                lines.insert(at, (text, random.below(STYLES.len())));
            }
            if random.below(3) == 0 {
                top = (top + random.below(7)).saturating_sub(3);
            }
            screen.clear();
            for y in 0..rows - 1 {
                if let Some((text, style)) = lines.get(top + y) {
                    screen.text(0, y, text, STYLES[*style]);
                }
            }
            screen.text(0, rows - 1, &format!("line {top}"), STYLES[4]);
            if random.below(10) == 0 {
                screen.forget();
                term.write(b"\x1b[31mwhat is this\x1b[5;7H");
            }
            let mut out = String::new();
            let cursor = (random.below(columns), random.below(rows));
            screen.show(Some(cursor), &mut out);
            term.write(out.as_bytes());
            compare(&screen, &term);
            assert_eq!(term.cursor(), cursor);
        }
    }
}

#[test]
fn small_changes_are_cheap() {
    let mut screen = Screen::new(120, 40);
    let mut draw = |top: usize, extra: &str| {
        screen.clear();
        for y in 0..39 {
            screen.text(0, y, &format!("{} let number_{} = {};", top + y, top + y, 5), Style::color(4));
        }
        screen.text(40, 20, extra, Style::PLAIN);
        screen.text(0, 39, &format!("{top}"), Style::PLAIN.on(236));
        let mut out = String::new();
        screen.show(Some((40 + extra.len(), 20)), &mut out);
        out.len()
    };
    assert!(draw(100, "") > 1000);
    assert_eq!(draw(100, ""), 0);
    assert!(draw(100, "a") < 15);
    assert!(draw(100, "ab") < 15);
    draw(100, "");
    // one line up, twenty lines down
    assert!(draw(101, "") < 120, "{}", draw(101, ""));
    assert!(draw(81, "") < 1000);
}

#[test]
fn only_colors_that_change() {
    let mut screen = Screen::new(9, 1);
    let mut draw = |styles: &[Style]| {
        styles.iter().enumerate().for_each(|(x, style)| screen.set(x, 0, 'x', *style));
        let mut out = String::new();
        screen.show(None, &mut out);
        out.replace("\x1b[m\x1b[H\x1b[2J", "").replace("\x1b[?25l", "").replace("\x1b[", "<")
    };
    let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
    let styles = [
        mixed(red, blue),
        mixed(green, blue),
        mixed(green, red),
        mixed(green, red).with(BOLD),
        Style::color(3),
    ];
    let first = "<38;2;255;0;0;48;2;0;0;255mx<38;2;0;255;0mx<48;2;255;0;0mx";
    assert_eq!(draw(&styles[..3]), first);
    // what is off has to be off, and there is only one way to do that
    assert_eq!(draw(&[&styles[..], &styles[3..4]].concat()), "<1mx<;33mx<1;38;2;0;255;0;48;2;255;0;0mx");
}
