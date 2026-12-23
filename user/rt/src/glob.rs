//! Wildcards: * is anything, ? one letter, [a-z] one of these, [!a-z] none of
//! these, and \ in front takes away the special meaning

use crate::fs;
use alloc::string::String;
use alloc::vec::Vec;

pub fn matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // where the last * was, and how much of the name it has eaten
    let mut star = None;
    while n < name.len() {
        if pattern.get(p) == Some(&'*') {
            star = Some((p, n));
            p += 1;
            continue;
        }
        if let Some(next) = one(&pattern, p, name[n]) {
            p = next;
            n += 1;
            continue;
        }
        let Some((at, eaten)) = star else { return false };
        star = Some((at, eaten + 1));
        p = at + 1;
        n = eaten + 1;
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// does this letter fit? gives the place in the pattern behind it
fn one(pattern: &[char], p: usize, c: char) -> Option<usize> {
    match *pattern.get(p)? {
        '?' => Some(p + 1),
        '\\' if p + 1 < pattern.len() => (pattern[p + 1] == c).then_some(p + 2),
        '[' => {
            let Some(len) = pattern[p + 1..].iter().skip(1).position(|c| *c == ']') else {
                return (c == '[').then_some(p + 1); // never closed, so it's only a letter
            };
            let mut set = &pattern[p + 1..p + 2 + len];
            let not = set.len() > 1 && set[0] == '!';
            if not {
                set = &set[1..];
            }
            let mut found = false;
            while let [first, rest @ ..] = set {
                (found, set) = match rest {
                    ['-', last, rest @ ..] => (found || (*first..=*last).contains(&c), rest),
                    _ => (found || *first == c, rest),
                };
            }
            (found != not).then_some(p + 3 + len)
        }
        x => (x == c).then_some(p + 1),
    }
}

pub fn special(pattern: &str) -> bool {
    let mut escaped = false;
    pattern.chars().any(|c| {
        let special = !escaped && matches!(c, '*' | '?' | '[');
        escaped = !escaped && c == '\\';
        special
    })
}

pub fn unescape(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
    }
    out
}

/// all files that fit, like /home/*/a?.txt
pub fn files(pattern: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    found.push(if pattern.starts_with('/') { "/".into() } else { String::new() });
    let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        for dir in &found {
            if !special(part) {
                let path = fs::join(dir, &unescape(part));
                if fs::stat(&path).is_ok() {
                    next.push(path);
                }
                continue;
            }
            for entry in fs::list(if dir.is_empty() { "." } else { dir }).unwrap_or_default() {
                // files that start with a dot want to stay unseen
                let hidden = entry.name.starts_with('.') && !part.starts_with('.');
                if !hidden && matches(part, &entry.name) && (last || entry.kind == abi::kind::DIR) {
                    next.push(fs::join(dir, &entry.name));
                }
            }
        }
        found = next;
    }
    found
}
