use crate::app::{App, SettingsTab};
use crate::config;
use crate::rules::{EntryRef, Kind, Matcher, Prop, Props, Rule, SortKey};
use kdl::KdlNode;
use std::path::Path;

use super::{rule_insertion, rule_positions, rule_row_key};

impl App {
    /// The rules are read only while a picker runs, and while the file cannot be parsed: a
    /// picker changes nothing in the config file, and a broken file has nothing to change.
    pub fn rules_read_only(&self) -> bool {
        self.pick.is_some() || self.rule_error.is_some()
    }

    pub fn short_path(path: &Path) -> String {
        let home = crate::app::home_dir();
        let home = home.as_ref().map(|home| {
            home.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_owned()
        });
        Self::short_path_with_home(path, home.as_deref())
    }

    /// `short_path` against a home folder the caller resolved once (trailing separators
    /// trimmed), so a batch of paths stats the home folder once, not once per path.
    pub fn short_path_with_home(path: &Path, home: Option<&str>) -> String {
        let text = path.to_string_lossy();
        let Some(home) = home else {
            return text.into_owned();
        };
        match text.strip_prefix(home) {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
            _ => text.into_owned(),
        }
    }

    pub fn save_layout_rule(&mut self) {
        let rule = Rule {
            name: None,
            kind: Kind::Folder,
            matches: vec![Matcher {
                path: Some(App::short_path(&self.cwd)),
                ..Matcher::default()
            }],
            excludes: Vec::new(),
            props: Props {
                layout: Prop::Set(self.layout),
                sort: Prop::Set(SortKey::from_column(&self.sort.0).unwrap_or(SortKey::Name)),
                direction: Prop::Set(self.sort.1),
                show_hidden: Prop::Set(self.show_hidden),
                hidden: Prop::Unset,
            },
        };
        self.append_rule(&rule);
    }

    pub fn pin_entry(&mut self, hidden: bool) {
        let Some(id) = self.listing.focused().map(str::to_owned) else {
            return;
        };
        let Some(entry) = self.listing.find(&id) else {
            return;
        };
        let rule = Rule {
            name: None,
            kind: Kind::Entry,
            matches: vec![Matcher {
                path: Some(App::short_path(&entry.path)),
                ..Matcher::default()
            }],
            excludes: Vec::new(),
            props: Props {
                hidden: Prop::Set(hidden),
                ..Props::default()
            },
        };
        self.append_rule(&rule);
    }

    pub(super) fn append_rule(&mut self, rule: &Rule) -> bool {
        // A picker changes nothing in the config file, the rules included: pinning a row or
        // adding a rule from its settings leaves the file as it was.
        if self.rules_read_only() {
            return false;
        }
        let kind = rule.kind;
        // A rule with the same kind, matches and excludes is the same rule's next word (Save
        // Layout for this folder, pinning this entry the other way): replace it in place
        // rather than stacking a duplicate the later one would have to outvote.
        let existing = self.rules.rules.iter().rposition(|other| {
            other.kind == kind && other.matches == rule.matches && other.excludes == rule.excludes
        });
        let index = existing.unwrap_or_else(|| {
            self.rules
                .rules
                .iter()
                .rposition(|other| other.kind == kind)
                .map_or(self.rules.rules.len(), |at| at + 1)
        });
        // Keep the name a replaced rule already carries; only its word changes.
        let mut named;
        let rule = match existing {
            Some(at) if self.rules.rules[at].name.is_some() => {
                named = rule.clone();
                named.name.clone_from(&self.rules.rules[at].name);
                &named
            }
            _ => rule,
        };
        let text = rule.to_kdl();
        let written = match text.parse::<KdlNode>() {
            Ok(node) => self.store.edit(config::CONFIG, |doc| {
                let replaced = existing
                    .and_then(|index| rule_positions(doc).get(index).copied())
                    .map(|at| {
                        let leading = doc.nodes()[at]
                            .format()
                            .map(|format| format.leading.clone())
                            .unwrap_or_default();
                        let replacement = format!("{leading}{text}")
                            .parse::<KdlNode>()
                            .unwrap_or_else(|_| node.clone());
                        doc.nodes_mut()[at] = replacement;
                    });
                if replaced.is_none() {
                    let at = rule_insertion(doc, kind);
                    // Break the line first: a last node with no terminator or trailing newline
                    // would run into the new rule and stop parsing.
                    if at > 0
                        && let Some(format) = doc
                            .nodes_mut()
                            .get_mut(at - 1)
                            .and_then(KdlNode::format_mut)
                        && !format.terminator.contains('\n')
                        && !format.trailing.contains('\n')
                    {
                        format.trailing.push('\n');
                    }
                    doc.nodes_mut().insert(at, node.clone());
                }
            }),
            Err(err) => Err(format!("Couldn’t write the rule: {err}")),
        };
        self.after_rule_change();
        if written.is_ok() && self.settings == Some(SettingsTab::Rules) {
            self.rule_reveal = (index < self.rules.rules.len()).then(|| (rule_row_key(index), 1));
            self.rule_query = None;
        }
        written.is_ok()
    }

    pub fn ask_delete_rule(&mut self, index: usize) {
        if self.rules_read_only() {
            return;
        }
        self.rule_delete_ask = Some(index);
    }

    pub fn cancel_delete_rule(&mut self) {
        self.rule_delete_ask = None;
    }

    pub fn delete_rule(&mut self, index: usize) {
        self.rule_delete_ask = None;
        if self.rules_read_only() {
            return;
        }
        self.close_rule_edit();
        let _ = self.store.edit(config::CONFIG, |doc| {
            if let Some(&at) = rule_positions(doc).get(index) {
                doc.nodes_mut().remove(at);
            }
        });
        self.after_rule_change();
    }

    pub fn move_rule(&mut self, from: usize, to: usize) {
        if self.rules_read_only() || from == to {
            return;
        }
        self.close_rule_edit();
        let _ = self.store.edit(config::CONFIG, |doc| {
            let positions = rule_positions(doc);
            if from >= positions.len() || to >= positions.len() {
                return;
            }
            let mut rules: Vec<KdlNode> = positions
                .iter()
                .map(|&at| doc.nodes()[at].clone())
                .collect();
            let moved = rules.remove(from);
            rules.insert(to, moved);
            for (at, node) in positions.into_iter().zip(rules) {
                doc.nodes_mut()[at] = node;
            }
        });
        self.after_rule_change();
    }

    pub fn open_rule_picker(&mut self) {
        self.rule_picker = Some(0);
    }

    pub fn close_rule_picker(&mut self) {
        self.rule_picker = None;
    }

    pub fn rule_picker_move(&mut self, delta: isize, tx: &mut rune::Tx) {
        let count = self.rules.rules.len();
        if count == 0 {
            return;
        }
        let at = self.rule_picker.unwrap_or(0) as isize;
        let next = (at + delta).clamp(0, count as isize - 1) as usize;
        self.rule_picker = Some(next);
        // The rows live in a scroll area, so a highlight past its edge is scrolled into
        // view, as the picker's sheets and the file list bring theirs.
        tx.scroll_into_view_in("rule-picker-scroll", format!("rule-picker-{next}"));
    }

    pub fn choose_rule(&mut self, index: usize) {
        self.rule_picker = None;
        if index < self.rules.rules.len() {
            self.rule_reveal = Some((rule_row_key(index), 1));
            self.rule_query = None;
            self.settings = Some(SettingsTab::Rules);
            // Read-only rules are no way around: the picker still reveals the rule, but opens
            // no form.
            if !self.rules_read_only() {
                self.open_rule_edit(index);
            }
        }
    }

    pub fn confirm_rule_picker(&mut self) {
        if let Some(index) = self.rule_picker {
            self.choose_rule(index);
        }
    }

    pub fn show_folder_rules(&mut self) {
        // A search parks the folder's rows while its matches are shown; a count rule still
        // measures the folder, as it does for the layout the rows are painted with.
        let count = self.listing.folder_len();
        let focus = self.rules.last_folder(&self.cwd, count);
        self.rule_reveal = focus
            .filter(|&index| index < self.rules.rules.len())
            .map(|index| (rule_row_key(index), 1));
        self.rule_query = focus
            .is_none()
            .then(|| "No rule matches this folder.".to_owned());
        self.settings = Some(SettingsTab::Rules);
    }

    pub fn show_entry_rules(&mut self) {
        let focus = self.listing.focused().and_then(|id| {
            let entry = self.listing.find(id)?;
            let path = entry.path.to_string_lossy();
            self.rules.last_entry(&EntryRef {
                path: &path,
                name: &entry.name,
                is_dir: entry.is_dir,
            })
        });
        self.rule_reveal = focus
            .filter(|&index| index < self.rules.rules.len())
            .map(|index| (rule_row_key(index), 1));
        self.rule_query = focus
            .is_none()
            .then(|| "No rule matches the selected entry.".to_owned());
        self.settings = Some(SettingsTab::Rules);
    }
}
