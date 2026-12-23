use crate::*;

/// written down again in a form that is easy to compare
fn show(line: &str) -> String {
    let word = |w: &Word| {
        let piece = |p: &Piece| match p {
            Piece::Plain(t) => t.clone(),
            Piece::Quoted(t) => format!("'{t}'"),
            Piece::Value(c) => format!("${c}"),
        };
        w.iter().map(piece).collect::<String>()
    };
    let command = |c: &Command| {
        let mut parts: Vec<String> = c.words.iter().map(word).collect();
        for r in &c.redirects {
            let sign = match r.to {
                To::Read => "<".into(),
                To::Write => ">".into(),
                To::Append => ">>".into(),
                To::Same(fd) => format!(">&{fd}"),
            };
            parts.push(format!("{}{sign}{}", r.fd, word(&r.file)));
        }
        parts.join(",")
    };
    match parse(line) {
        Err(e) => format!("error: {e}"),
        Ok(steps) => {
            let step = |s: &Step| {
                let when = match s.when {
                    When::Always => "",
                    When::Success => "yes:",
                    When::Failure => "no:",
                };
                let commands: Vec<String> = s.commands.iter().map(command).collect();
                format!("{when}{}{}", commands.join(" | "), if s.background { " &" } else { "" })
            };
            steps.iter().map(step).collect::<Vec<_>>().join(" ; ")
        }
    }
}

#[test]
fn commands() {
    assert_eq!(show(""), "");
    assert_eq!(show("  ls   -l  /bin "), "ls,-l,/bin");
    assert_eq!(show("a;b ; c;"), "a ; b ; c");
    assert_eq!(show("a | b|c"), "a | b | c");
    assert_eq!(show("a && b || c | d; e"), "a ; yes:b ; no:c | d ; e");
    assert_eq!(show("a & b&"), "a & ; b &");
    assert_eq!(show("a # b ; c"), "a");
    assert_eq!(show("# only a comment"), "");
    assert_eq!(show("a#b"), "a#b");
}

#[test]
fn quotes() {
    assert_eq!(show(r#"echo "a  b" 'c "d"' e\ f"#), r#"echo,'a  b','c "d"',e' 'f"#);
    assert_eq!(show(r#"echo a"b;c"d"#), "echo,a'b;c'd");
    assert_eq!(show(r#"echo "" x"#), "echo,'',x");
    assert_eq!(show(r#"echo "\"\\\n\$""#), r#"echo,'"\\n$'"#);
    assert_eq!(show("echo $1 \"$?!\" $x '$1'"), "echo,$1,''$?'!',$x,'$1'");
}

#[test]
fn redirects() {
    assert_eq!(show("a > b"), "a,1>b");
    assert_eq!(show("a>b<c"), "a,1>b,0<c");
    assert_eq!(show("a >> 'b c' 2>&1 d"), "a,d,1>>'b c',2>&1");
    assert_eq!(show("a 2> b"), "a,2>b");
    assert_eq!(show("a2>b"), "a2,1>b");
    assert_eq!(show("> empty"), "1>empty");
}

#[test]
fn mistakes() {
    for line in
        ["| a", "a |", "a &&", "; a", "a > ", "a >", "echo 'a", "echo \"a", "a \\", "a | | b", "a >&x"]
    {
        assert!(show(line).starts_with("error"), "{line}: {}", show(line));
    }
}

#[test]
fn patterns() {
    let value = |c| format!("<{c}*>");
    let of = |line: &str| pattern(&parse(line).unwrap()[0].commands[0].words[0], &value);
    assert_eq!(of("*.txt"), "*.txt");
    assert_eq!(of("'*'.txt"), r"\*.txt");
    assert_eq!(of("a$1b"), r"a<1\*>b");
    assert_eq!(of("~"), "/home");
    assert_eq!(of("~/x"), "/home/x");
    assert_eq!(of("'~'/x"), "~/x");
    assert_eq!(of("a~"), "a~");
}

#[test]
fn last_word() {
    let last = |line: &str| {
        let u = unfinished(line);
        (u.start, u.text, u.command)
    };
    assert_eq!(last(""), (0, "".into(), true));
    assert_eq!(last("ca"), (0, "ca".into(), true));
    assert_eq!(last("cat "), (4, "".into(), false));
    assert_eq!(last("cat a b"), (6, "b".into(), false));
    assert_eq!(last("cat a | gr"), (8, "gr".into(), true));
    assert_eq!(last("cat a > b"), (8, "b".into(), false));
    assert_eq!(last("> b ca"), (4, "ca".into(), true));
    assert_eq!(last("cat a\\ b"), (4, "a b".into(), false));
    assert_eq!(last("cat 'a b"), (4, "a b".into(), false));
    assert_eq!(last("cat ü x"), (6, "x".into(), false));
}

#[test]
fn quoting_goes_both_ways() {
    for name in ["plain", "with space", "it's", "a;b|c&d", "$1", "*?[x]", "\"", "\\", "#x", "ünï"] {
        let line = format!("x {}", quoted(name));
        let word = &parse(&line).unwrap()[0].commands[0].words[1];
        assert_eq!(rt::glob::unescape(&pattern(word, &|_| String::new())), name);
        assert_eq!(unfinished(&line).text, name);
    }
}

#[test]
fn wildcards() {
    use rt::glob::matches;
    for (pattern, yes, no) in [
        ("*", &["", "a", "abc"][..], &[][..]),
        ("*.txt", &["a.txt", ".txt", "a.txt.txt"], &["a.txts", "txt"]),
        ("a*b*c", &["abc", "aXbXc", "abbcc"], &["ab", "acb"]),
        ("?", &["a", "ü"], &["", "ab"]),
        ("[a-c]x", &["ax", "cx"], &["dx", "x", "-x"]),
        ("[!a-c]x", &["dx"], &["ax", "x"]),
        ("[]x]", &["]", "x"], &["a"]),
        ("[a", &["[a"], &["a"]),
        (r"\*", &["*"], &["a", ""]),
        ("a**b", &["ab", "axb"], &["a"]),
    ] {
        yes.iter().for_each(|name| assert!(matches(pattern, name), "{pattern} {name}"));
        no.iter().for_each(|name| assert!(!matches(pattern, name), "{pattern} {name}"));
    }
}
