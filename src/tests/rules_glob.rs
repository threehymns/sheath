use crate::app::Layout;
use crate::rules::{EntryRef, Matcher, Rules, glob, path_match};

// The recursive matcher the compiled glob replaced, kept as the oracle its semantics are
// pinned against: a `**` standing as a whole component crosses any number of segments (and a
// following `/` may be skipped with it), any other run of `*` stays in one segment, and `?`
// is one non-separator byte.
fn reference(pattern: &[u8], text: &[u8], at_boundary: bool) -> bool {
    fn is_separator(byte: u8) -> bool {
        byte == b'/' || byte == b'\\'
    }
    let Some(&first) = pattern.first() else {
        return text.is_empty();
    };
    match first {
        b'*' => {
            let run = pattern.iter().take_while(|&&byte| byte == b'*').count();
            let rest = &pattern[run..];
            let whole = at_boundary && run == 2 && rest.first().is_none_or(|&b| is_separator(b));
            if whole {
                if rest.first() == Some(&b'/') && reference(&rest[1..], text, true) {
                    return true;
                }
                if rest.is_empty() {
                    return true;
                }
                return (0..=text.len()).any(|at| reference(rest, &text[at..], false));
            }
            if rest.is_empty() {
                return !text.iter().any(|&byte| is_separator(byte));
            }
            for at in 0..=text.len() {
                if text[..at].iter().any(|&byte| is_separator(byte)) {
                    break;
                }
                if reference(rest, &text[at..], false) {
                    return true;
                }
            }
            false
        }
        b'?' => {
            !text.is_empty()
                && !is_separator(text[0])
                && reference(&pattern[1..], &text[1..], false)
        }
        separator if is_separator(separator) => {
            text.first() == Some(&separator) && reference(&pattern[1..], &text[1..], true)
        }
        literal => {
            !text.is_empty() && text[0] == literal && reference(&pattern[1..], &text[1..], false)
        }
    }
}

fn words(alphabet: &[u8], max_len: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut frontier = vec![String::new()];
    for _ in 0..max_len {
        let mut next = Vec::new();
        for word in &frontier {
            for &byte in alphabet {
                let mut grown = word.clone();
                grown.push(byte as char);
                out.push(grown.clone());
                next.push(grown);
            }
        }
        frontier = next;
    }
    out
}

#[test]
fn the_compiled_glob_agrees_with_the_recursive_matcher_on_every_small_case() {
    let patterns = words(b"*?/\\ab", 5);
    let texts = words(b"ab/\\", 3);
    for pattern in &patterns {
        for text in &texts {
            assert_eq!(
                glob(pattern, text),
                reference(pattern.as_bytes(), text.as_bytes(), true),
                "pattern {pattern:?} text {text:?}"
            );
        }
    }
}

#[test]
fn a_double_star_and_its_slash_may_vanish_together_but_a_backslash_may_not() {
    assert!(glob("**/a", "a"), "no segment, and no slash to cross");
    assert!(glob("**/a", "/a"));
    assert!(glob("**/a", "b/a"));
    assert!(
        !glob("**/a", "ba"),
        "the slash is a real separator, not skipped mid-segment"
    );
    assert!(glob("**\\a", "b\\a"));
    assert!(
        !glob("**\\a", "a"),
        "only `/` is skipped with the `**`, never `\\`"
    );
    assert!(glob("**/", "x/"));
    assert!(
        !glob("**/", "x"),
        "a trailing slash is still owed its separator"
    );
    assert!(glob("**/", ""));
}

#[test]
fn only_a_whole_component_double_star_crosses_segments() {
    assert!(glob("**a", "xa"));
    assert!(
        !glob("**a", "x/a"),
        "two stars before a letter are a plain `*`"
    );
    assert!(glob("/w/a***", "/w/abc"));
    assert!(!glob("/w/a***", "/w/a/b"), "three stars are a plain `*`");
    assert!(!glob("x**", "x/a"));
    assert!(glob("/a/**/b", "/a/b"));
    assert!(glob("/a/**/b", "/a/x/y/b"));
    assert!(!glob("/a/**/b", "/a/x/y/c"));
    assert!(glob("**/**", "anything/at/all"));
    assert!(glob("**/**", ""));
    assert!(glob("a/**/b/**/c", "a/b/c"));
    assert!(glob("a/**/b/**/c", "a/x/b/y/c"));
    assert!(!glob("a/**/b/**/c", "a/x/c"));
}

#[test]
fn the_adversarial_multi_star_cases_answer_without_exploring_every_split() {
    assert!(!glob("*a*a*a*a*b", &"a".repeat(28)));
    assert!(glob("*a*a*a*a*b", "aaaab"));
    assert!(!glob("*a*a*a*a*b", "aaab"), "four literal a's are owed");
    assert!(glob("?", "a"));
    assert!(!glob("?", "/"));
    assert!(!glob("?", "\\"));
    assert!(glob("", ""));
    assert!(!glob("", "a"));
}

#[test]
fn path_patterns_keep_the_trailing_double_star_and_backslash_rules() {
    assert!(
        path_match("/w/**", "/w"),
        "a trailing `/**` covers its own folder"
    );
    assert!(path_match("/w/**", "/w/x/y"));
    assert!(!path_match("/w/**", "/workshop"));
    assert!(path_match("**/src/**/*.rs", "/src/a.rs"));
    assert!(path_match("**/src/**/*.rs", "/a/src/b/c.rs"));
    assert!(!path_match("**/src/**/*.rs", "/a/srcx/b.rs"));
    assert!(
        path_match("**/a", "b\\a"),
        "paths fold `\\` to `/` before matching"
    );
    assert!(path_match("a/**", "a/"));
}

#[test]
fn a_parsed_matcher_matches_its_compiled_form_and_a_edited_one_recompiles() {
    let doc: kdl::KdlDocument =
        "entry-rule \"logs\" {\n    match name=\"*.log\"\n    hidden #true\n}\n"
            .parse()
            .expect("the test's KDL parses");
    let mut rules = Rules::parse(&doc).expect("the test's rules parse");
    fn entry(name: &str) -> EntryRef<'_> {
        EntryRef {
            path: name,
            name,
            is_dir: false,
        }
    }
    assert_eq!(rules.hidden(&entry("a.log")), Some(true));
    assert_eq!(rules.hidden(&entry("a.txt")), None);

    // The compiled form is a cache of the pattern text: editing the text (as the rule editor
    // does to its draft) must not leave the matcher answering for the old pattern.
    rules.rules[0].matches[0].name = Some("*.txt".to_owned());
    assert_eq!(rules.hidden(&entry("a.txt")), Some(true));
    assert_eq!(rules.hidden(&entry("a.log")), None);
}

#[test]
fn a_tilde_path_rule_matches_the_home_folder() {
    let Some(home) = crate::app::home_dir() else {
        return;
    };
    let doc: kdl::KdlDocument =
        "folder-rule \"home tree\" {\n    match path=\"~/sheath-tilde-rule-test/**\"\n    layout grid\n}\n"
            .parse()
            .expect("the test's KDL parses");
    let rules = Rules::parse(&doc).expect("the test's rules parse");
    let folder = home.join("sheath-tilde-rule-test");
    assert_eq!(
        rules.resolve(&folder, 0).layout,
        Some(Layout::Grid),
        "the tilde rule covers its own folder"
    );
    assert_eq!(
        rules.resolve(&folder.join("nested"), 0).layout,
        Some(Layout::Grid),
        "and everything below it"
    );
    assert_eq!(
        rules.resolve(&home.join("sheath-other"), 0).layout,
        None,
        "a sibling folder is not covered"
    );
}

#[test]
fn a_matchers_equality_sees_its_patterns_not_its_compiled_forms() {
    let doc: kdl::KdlDocument =
        "entry-rule \"logs\" {\n    match name=\"*.log\"\n    hidden #true\n}\n"
            .parse()
            .expect("the test's KDL parses");
    let parsed = Rules::parse(&doc).expect("the test's rules parse");
    let built = Matcher {
        name: Some("*.log".to_owned()),
        ..Matcher::default()
    };
    assert_eq!(parsed.rules[0].matches[0], built);
}
