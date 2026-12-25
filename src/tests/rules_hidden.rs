use crate::rules::{EntryKind, EntryRef, Kind, Matcher, Prop, Props, Rule, Rules, quote};

fn entry<'a>(path: &'a str, name: &'a str, is_dir: bool) -> EntryRef<'a> {
    EntryRef { path, name, is_dir }
}

fn path_matcher(path: &str) -> Matcher {
    Matcher {
        path: Some(path.to_owned()),
        ..Matcher::default()
    }
}

fn matcher(
    path: Option<&str>,
    name: Option<&str>,
    kind: Option<EntryKind>,
    extension: Option<&str>,
) -> Matcher {
    Matcher {
        path: path.map(str::to_owned),
        name: name.map(str::to_owned),
        kind,
        extension: extension.map(str::to_owned),
        ..Matcher::default()
    }
}

fn rule(kind: Kind, matches: Vec<Matcher>, excludes: Vec<Matcher>, hidden: Prop<bool>) -> Rule {
    Rule {
        name: None,
        kind,
        matches,
        excludes,
        props: Props {
            hidden,
            ..Props::default()
        },
    }
}

fn parsed(text: &str) -> Rules {
    let doc: kdl::KdlDocument = text.parse().expect("the test's KDL parses");
    Rules::parse(&doc).expect("the test's rules parse")
}

fn assert_plan_agrees(rules: &Rules, entries: &[EntryRef<'_>]) {
    let plan = rules.entry_plan();
    for entry in entries {
        assert_eq!(
            plan.hidden(rules, entry),
            rules.hidden(entry),
            "plan disagrees for path {:?} name {:?} dir {}",
            entry.path,
            entry.name,
            entry.is_dir
        );
    }
}

#[test]
fn the_entry_plan_matches_the_linear_loop_on_literal_paths_and_normalization() {
    let mut config = String::new();
    for (index, (path, hidden)) in [
        ("/w/a", "true"),
        ("/w/b", "false"),
        ("/w/c/", "true"),
        ("/w\\d", "true"),
        ("/w/e", "true"),
        ("/w/f", "true"),
        ("/w/g", "true"),
        ("/w/a", "false"),
    ]
    .iter()
    .enumerate()
    {
        config.push_str(&format!(
            "entry-rule \"rule-{index}\" {{\n    match path={}\n    hidden #{hidden}\n}}\n",
            quote(path)
        ));
    }
    config.push_str(
        "entry-rule \"wild\" {\n    match path=\"/w/**\"\n    hidden #false\n}\n\
         entry-rule \"excluded\" {\n    match path=\"/w/g\"\n    exclude path=\"/w/g\"\n    hidden #true\n}\n\
         entry-rule \"multi\" {\n    match path=\"/w/e\"\n    match path=\"/w/f\"\n    hidden #true\n}\n",
    );
    let rules = parsed(&config);
    let entries = [
        entry("/w/a", "a", false),
        entry("/w/a/", "a", false),
        entry("/w\\a", "a", false),
        entry("/w/b", "b", false),
        entry("/w/c", "c", false),
        entry("/w/c/", "c", false),
        entry("/w/d", "d", false),
        entry("/w\\d", "d", false),
        entry("/w/e", "e", false),
        entry("/w/f", "f", false),
        entry("/w/g", "g", false),
        entry("/w/z", "z", false),
        entry("/", "", true),
        entry("", "", true),
    ];
    assert_plan_agrees(&rules, &entries);
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry("/w/a", "a", false)),
        Some(false),
        "later duplicate pinned rule wins"
    );
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry("/w/g", "g", false)),
        Some(false),
        "wildcard fallback still follows the excluded exact rule"
    );
}

#[test]
fn the_entry_plan_preserves_order_for_duplicates_inherit_and_unset_rules() {
    let rules = Rules {
        rules: vec![
            rule(
                Kind::Entry,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Set(true),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Set(false),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Inherit,
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Set(true),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Unset,
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/b")],
                Vec::new(),
                Prop::Set(true),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/b")],
                Vec::new(),
                Prop::Unset,
            ),
            rule(Kind::Entry, Vec::new(), Vec::new(), Prop::Set(false)),
            rule(
                Kind::Entry,
                vec![path_matcher("/w/b")],
                Vec::new(),
                Prop::Set(true),
            ),
            rule(
                Kind::Folder,
                vec![path_matcher("/w/a")],
                Vec::new(),
                Prop::Set(false),
            ),
        ],
    };
    assert_plan_agrees(
        &rules,
        &[
            entry("/w/a", "a", false),
            entry("/w/b", "b", false),
            entry("/w/c", "c", false),
        ],
    );
}

#[test]
fn the_entry_plan_uses_the_compiled_home_path_for_tilde_literals() {
    let Some(home) = crate::app::home_dir() else {
        return;
    };
    let home = home
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_owned();
    let rules = Rules {
        rules: vec![
            rule(
                Kind::Entry,
                vec![path_matcher("~/proj")],
                Vec::new(),
                Prop::Set(true),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("~/other")],
                Vec::new(),
                Prop::Set(false),
            ),
            rule(
                Kind::Entry,
                vec![path_matcher("~/proj")],
                Vec::new(),
                Prop::Set(false),
            ),
        ],
    };
    let project = format!("{home}/proj");
    let other = format!("{home}/other");
    let elsewhere = format!("{home}/elsewhere");
    assert_plan_agrees(
        &rules,
        &[
            entry(&project, "proj", true),
            entry(&other, "other", true),
            entry(&elsewhere, "elsewhere", true),
            entry("/w/proj", "proj", true),
        ],
    );
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry(&project, "proj", true)),
        Some(false)
    );
}

#[test]
fn a_mutated_rule_is_seen_by_the_next_plan_not_a_cached_one() {
    let mut rules = Rules {
        rules: vec![rule(
            Kind::Entry,
            vec![path_matcher("/w/a")],
            Vec::new(),
            Prop::Set(true),
        )],
    };
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry("/w/a", "a", false)),
        Some(true)
    );
    rules.rules[0].matches[0] = path_matcher("/w/b");
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry("/w/a", "a", false)),
        None
    );
    assert_eq!(
        rules
            .entry_plan()
            .hidden(&rules, &entry("/w/b", "b", false)),
        Some(true)
    );
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() as usize) % items.len()]
    }
}

#[test]
fn the_entry_plan_agrees_with_the_linear_loop_on_random_rules() {
    let paths = [
        "/w/a", "/w/b", "/w/a/c", "/w\\a", "/w/a/", "/w/dir", "/root/x", "/w/a.log", "/w/x.txt",
    ];
    let wild_paths = ["/w/**", "**/a", "/root/*", "/w/a?", "/w/**/c"];
    let names = ["*.log", "a", "file?.txt", "*"];
    let extensions = ["log", "txt", "?"];
    let entries = [
        entry("/w/a", "a", false),
        entry("/w/a/", "a", false),
        entry("/w\\a", "a", false),
        entry("/w/b", "b", true),
        entry("/w/a/c", "c", false),
        entry("/w/dir", "dir", true),
        entry("/root/x", "x", false),
        entry("/w/a.log", "a.log", false),
        entry("/w/x.txt", "x.txt", false),
        entry("/", "", true),
        entry("", "", true),
    ];
    let mut rng = Lcg(0x1234_5678_9abc_def0);
    for _ in 0..80 {
        let mut rules = Vec::new();
        for _ in 0..40 {
            let kind = if rng.next() % 9 == 0 {
                Kind::Folder
            } else {
                Kind::Entry
            };
            let mut matches = Vec::new();
            let mut excludes = Vec::new();
            match rng.next() % 9 {
                0 => matches.push(path_matcher(rng.pick(&paths))),
                1 => {
                    matches.push(path_matcher(rng.pick(&paths)));
                    matches.push(path_matcher(rng.pick(&paths)));
                }
                2 => {
                    matches.push(path_matcher(rng.pick(&paths)));
                    matches.push(matcher(None, Some(rng.pick(&names)), None, None));
                }
                3 => matches.push(matcher(Some(rng.pick(&wild_paths)), None, None, None)),
                4 => matches.push(matcher(None, Some(rng.pick(&names)), None, None)),
                5 => matches.push(matcher(None, None, None, Some(rng.pick(&extensions)))),
                6 => matches.push(matcher(
                    None,
                    None,
                    Some(if rng.next() % 2 == 0 {
                        EntryKind::File
                    } else {
                        EntryKind::Folder
                    }),
                    None,
                )),
                7 => {
                    matches.push(path_matcher(rng.pick(&paths)));
                    excludes.push(path_matcher(rng.pick(&paths)));
                }
                _ => {}
            }
            if rng.next() % 4 == 0 {
                excludes.push(path_matcher(rng.pick(&paths)));
            }
            let hidden = match rng.next() % 5 {
                0 => Prop::Set(true),
                1 => Prop::Set(false),
                2 => Prop::Inherit,
                _ => Prop::Unset,
            };
            rules.push(rule(kind, matches, excludes, hidden));
        }
        let rules = Rules { rules };
        assert_plan_agrees(&rules, &entries);
    }
}
