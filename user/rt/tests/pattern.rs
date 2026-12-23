use rt::pattern::Pattern;

fn find(pattern: &str, text: &str) -> Option<String> {
    let text: Vec<char> = text.chars().collect();
    let found = Pattern::new(pattern, false).unwrap().find(&text, 0);
    found.map(|(a, b)| text[a..b].iter().collect())
}

#[test]
fn searching() {
    for (pattern, text, found) in [
        ("lo", "hello", Some("lo")),
        ("x", "hello", None),
        ("", "hello", Some("")),
        ("l+", "hello", Some("ll")),
        ("h.*l", "hello", Some("hell")),
        ("^el", "hello", None),
        ("^he", "hello", Some("he")),
        ("lo$", "hello", Some("lo")),
        ("he$", "hello", None),
        ("^$", "", Some("")),
        ("colou?r", "my color", Some("color")),
        ("[0-9]+", "abc 123", Some("123")),
        ("[^a-z ]+", "abc 123", Some("123")),
        ("\\d\\d", "a1b22", Some("22")),
        ("\\w+\\s\\w+", "  two words!", Some("two words")),
        ("a\\.b", "axb a.b", Some("a.b")),
        ("[]]", "a]", Some("]")),
        ("[a-]+", "x-a-", Some("-a-")),
        ("a*ab", "aaab", Some("aaab")),
        ("ü+", "süüß", Some("üü")),
        ("*a", "x*a", Some("*a")),
        ("$1", "costs $1", Some("$1")),
    ] {
        assert_eq!(find(pattern, text).as_deref(), found, "{pattern:?} in {text:?}");
    }
    assert!(Pattern::new("[ab", false).is_err());
    assert!(Pattern::new("a\\", false).is_err());
}

#[test]
fn ignoring_case() {
    let text: Vec<char> = "Hello WORLD Ü".chars().collect();
    let find = |p: &str| Pattern::new(p, true).unwrap().find(&text, 0);
    assert_eq!(find("world"), Some((6, 11)));
    assert_eq!(find("[a-e]"), Some((1, 2)));
    assert_eq!(find("[W-Z]+"), Some((6, 7)));
    assert_eq!(find("ü"), Some((12, 13)));
}
