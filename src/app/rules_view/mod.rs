mod draft;
mod edit;
mod prop;
mod rules;

use crate::app::App;
use crate::rules::{EntryKind, Kind, Matcher, Rule};
use kdl::KdlDocument;

pub use draft::RuleEdit;
pub use prop::{RuleMenu, RuleProp};

pub const RULE_ROW_HEIGHT: f32 = 48.0;

// Points a rule press must travel before it counts as a drag rather than a click.
const DRAG_SLOP: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct RuleDrag {
    from: Option<(Kind, usize)>,
    to: usize,
    travel: f32,
    pitch: f32,
    scroll_from: f32,
}

impl RuleDrag {
    pub fn travelled(dy: f32) -> bool {
        dy.abs() >= DRAG_SLOP
    }

    /// Starts a press with the settings page scrolled to `scroll`, the base later page
    /// scrolling is measured from.
    pub fn press(&mut self, scroll: f32) {
        *self = Self {
            scroll_from: scroll,
            ..Self::default()
        };
    }

    /// The pointer's travel over the settings content: its travel in the window plus how far
    /// the page scrolled down since the press. A row dragged to the edge keeps its place under
    /// the pointer as Rune scrolls the page, and passes the rows that slide beneath it.
    pub fn travel(&self, dy: f32, scroll: f32) -> f32 {
        dy + (scroll - self.scroll_from)
    }

    pub fn dragging(&self) -> Option<(Kind, usize)> {
        self.from
    }

    pub fn moves(&self) -> bool {
        self.from.is_some_and(|(_, from)| from != self.to)
    }

    /// Starts the drag once the pointer itself, not page scrolling, has passed the slop,
    /// then places the preview and drop slot from its `travel` over the content.
    pub fn follow(
        &mut self,
        kind: Kind,
        index: usize,
        count: usize,
        dy: f32,
        travel: f32,
        pitch: f32,
    ) {
        if self.from.is_none() {
            if !Self::travelled(dy) {
                return;
            }
            self.from = Some((kind, index));
            self.pitch = pitch.max(1.0);
        }
        self.travel = travel;
        let to = index as f32 + (travel / self.pitch).round();
        self.to = to.clamp(0.0, count.saturating_sub(1) as f32) as usize;
    }

    pub fn end(&mut self, cancelled: bool) -> Option<(usize, usize)> {
        let (_, from) = self.from.take()?;
        self.travel = 0.0;
        (!cancelled && from != self.to).then_some((from, self.to))
    }

    pub fn shift(&self, kind: Kind, index: usize) -> f32 {
        let Some((from_kind, from)) = self.from else {
            return 0.0;
        };
        if from_kind != kind {
            return 0.0;
        }
        if index == from {
            self.travel
        } else if from < index && index <= self.to {
            -self.pitch
        } else if self.to <= index && index < from {
            self.pitch
        } else {
            0.0
        }
    }
}

impl App {
    pub(super) fn after_rule_change(&mut self) {
        self.reload_rules();
        self.visit = Default::default();
        self.reload();
    }
}

pub fn rule_key(rules: &[Rule], index: usize) -> Option<String> {
    let rule = rules.get(index)?;
    let summary = rule.summary();
    let occurrence = rules[..index]
        .iter()
        .filter(|other| same_summary(other, &summary))
        .count();
    Some(format!("rule-{summary}-{occurrence}"))
}

/// Whether `rule`'s summary equals `summary`, without allocating a summary for every prior
/// rule: `rule_key` runs for every row on every frame, so scanning prior rules must not build
/// a string per rule.
fn same_summary(rule: &Rule, summary: &str) -> bool {
    if let Some(name) = &rule.name {
        return name == summary;
    }
    match rule.matches.first() {
        Some(matcher) => matcher_summary_eq(matcher, summary),
        None => summary == "everything",
    }
}

fn matcher_summary_eq(matcher: &Matcher, summary: &str) -> bool {
    fn part<'a>(rest: &'a str, first: &mut bool, prefix: &str, value: &str) -> Option<&'a str> {
        let rest = if *first {
            rest
        } else {
            rest.strip_prefix(' ')?
        };
        let rest = rest.strip_prefix(prefix)?;
        let rest = rest.strip_prefix(value)?;
        *first = false;
        Some(rest)
    }
    fn number<'a>(rest: &'a str, first: &mut bool, prefix: &str, value: usize) -> Option<&'a str> {
        let rest = if *first {
            rest
        } else {
            rest.strip_prefix(' ')?
        };
        let rest = rest.strip_prefix(prefix)?;
        let mut digits = [0u8; 20];
        let mut n = value;
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let rest = rest.strip_prefix(std::str::from_utf8(&digits[at..]).ok()?)?;
        *first = false;
        Some(rest)
    }
    let mut rest = summary;
    let mut first = true;
    if let Some(path) = matcher.path.as_deref() {
        let Some(after) = part(rest, &mut first, "path=", path) else {
            return false;
        };
        rest = after;
    }
    if let Some(name) = matcher.name.as_deref() {
        let Some(after) = part(rest, &mut first, "name=", name) else {
            return false;
        };
        rest = after;
    }
    if let Some(kind) = matcher.kind {
        let kind = match kind {
            EntryKind::File => "file",
            EntryKind::Folder => "folder",
        };
        let Some(after) = part(rest, &mut first, "kind=", kind) else {
            return false;
        };
        rest = after;
    }
    if let Some(extension) = matcher.extension.as_deref() {
        let Some(after) = part(rest, &mut first, "extension=", extension) else {
            return false;
        };
        rest = after;
    }
    if let Some(min) = matcher.min_items {
        let Some(after) = number(rest, &mut first, "min-items=", min) else {
            return false;
        };
        rest = after;
    }
    if let Some(max) = matcher.max_items {
        let Some(after) = number(rest, &mut first, "max-items=", max) else {
            return false;
        };
        rest = after;
    }
    if first {
        return summary == "everything";
    }
    rest.is_empty()
}

pub(super) fn rule_positions(doc: &KdlDocument) -> Vec<usize> {
    doc.nodes()
        .iter()
        .enumerate()
        .filter(|(_, node)| Kind::from_node(node.name().value()).is_some())
        .map(|(at, _)| at)
        .collect()
}

pub(super) fn rule_insertion(doc: &KdlDocument, kind: Kind) -> usize {
    let head = kind.node();
    let positions = rule_positions(doc);
    let after = positions
        .iter()
        .rev()
        .find(|&&at| doc.nodes()[at].name().value() == head)
        .copied()
        .or(positions.last().copied());
    match after {
        Some(at) => at + 1,
        None => doc.nodes().len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Prop, Props};
    use std::fs;

    fn app_with_config(config: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.kdl"), config).unwrap();
        let mut app = App::open_with(
            dir.path().to_path_buf(),
            crate::settings::Settings::default(),
        );
        app.store = crate::config::Store::at(dir.path().to_path_buf());
        app.keybinds = crate::keybinds::Keybinds::defaults();
        app.recorders = crate::keybinds::Keybinds::recorders();
        app.inspector.set_open(app.config.inspector);
        app.views = crate::views::Views::at(dir.path().join("views.kdl"));
        app.reload_rules();
        app.reload();
        app.settle_scan();
        (dir, app)
    }

    fn rule(name: Option<&str>, path: Option<&str>) -> Rule {
        Rule {
            name: name.map(str::to_owned),
            kind: Kind::Folder,
            matches: path
                .map(|path| {
                    vec![Matcher {
                        path: Some(path.to_owned()),
                        ..Matcher::default()
                    }]
                })
                .unwrap_or_default(),
            excludes: Vec::new(),
            props: Props::default(),
        }
    }

    #[test]
    fn rule_key_counts_duplicate_summaries() {
        let rules = vec![
            rule(None, Some("/a")),
            rule(None, Some("/b")),
            rule(None, Some("/a")),
            rule(Some("named"), Some("/a")),
            rule(Some("named"), Some("/b")),
            rule(None, None),
            rule(None, None),
        ];
        let keys: Vec<String> = (0..rules.len())
            .map(|index| rule_key(&rules, index).unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "rule-path=/a-0",
                "rule-path=/b-0",
                "rule-path=/a-1",
                "rule-named-0",
                "rule-named-1",
                "rule-everything-0",
                "rule-everything-1",
            ]
        );
    }

    #[test]
    fn deleting_another_rule_keeps_a_dirty_draft_open() {
        let (_dir, mut app) = app_with_config(
            "folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n\
             folder-rule \"second\" {\n    match path=\"/b\"\n    layout list\n}\n",
        );
        app.open_rule_edit(1);
        app.rule_fields_mut()
            .get_mut("name")
            .expect("the name field")
            .text = "edited".to_owned();
        app.apply_rule_fields();
        assert!(app.rule_edit_dirty());

        app.delete_rule(0);
        let edit = app.rule_edit.as_ref().expect("the dirty draft stays open");
        assert_eq!(edit.index, 0, "its index follows the removed rule");
        assert_eq!(
            edit.fields.get("name").map(|field| field.text.as_str()),
            Some("edited")
        );
        assert!(app.rule_edit_dirty());
        assert_eq!(app.rules.rules.len(), 1);

        app.delete_rule(0);
        assert!(
            app.rule_edit.is_none(),
            "deleting the edited rule closes its form"
        );
    }

    #[test]
    fn a_rule_that_cannot_be_written_as_kdl_reports_the_failure() {
        let (dir, mut app) =
            app_with_config("folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n");
        app.open_rule_edit(0);
        app.rule_fields_mut()
            .get_mut("name")
            .expect("the name field")
            .text = "bad\u{0007}".to_owned();
        app.apply_rule_fields();
        app.save_rule_edit();

        assert!(app.rule_edit.is_some(), "the form stays open");
        assert!(
            app.store.write_error.is_some(),
            "the parse failure is reported"
        );
        assert!(
            app.rule_edit
                .as_ref()
                .and_then(|edit| edit.error.as_deref())
                .is_some(),
            "and shown in the form"
        );
        let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
        assert!(text.contains("\"first\""), "the file is untouched: {text}");
    }

    #[test]
    fn a_new_rule_with_a_bad_name_reports_the_failure() {
        let (dir, mut app) =
            app_with_config("folder-rule \"first\" {\n    match path=\"/a\"\n    layout grid\n}\n");
        let bad = Rule {
            name: Some("bad\u{0007}".to_owned()),
            kind: Kind::Folder,
            matches: Vec::new(),
            excludes: Vec::new(),
            props: Props {
                layout: Prop::Set(crate::app::Layout::List),
                ..Props::default()
            },
        };
        assert!(!app.append_rule(&bad));
        assert!(
            app.store.write_error.is_some(),
            "the parse failure is reported"
        );
        let text = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
        assert!(text.contains("\"first\""), "the file is untouched: {text}");
    }
}
