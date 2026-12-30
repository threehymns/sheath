use crate::app::{App, SettingsTab};
use crate::config;
use crate::rules::{EntryRef, Kind, Rule, expand_home_in, normalized_path};
use kdl::KdlNode;
use std::path::Path;

use super::{rule_insertion, rule_key, rule_positions};

impl App {
    /// The rules are read only while a picker runs, and while the file cannot be parsed: a
    /// picker changes nothing in the config file, and a broken file has nothing to change.
    pub fn rules_read_only(&self) -> bool {
        self.pick.is_some() || self.rule_error.is_some()
    }

    pub fn short_path(path: &Path) -> String {
        let home = crate::app::home_dir();
        let home = home
            .as_ref()
            .map(|home| home.to_string_lossy().into_owned());
        Self::short_path_with_home(path, home.as_deref())
    }

    /// `short_path` against a home folder the caller resolved once (trailing separators
    /// trimmed), so a batch of paths stats the home folder once, not once per path. The match
    /// is by whole path components, so a folder whose name merely starts with the home's (or
    /// that carries the other platform's separator) is not shortened, a root home shortens
    /// every path below it, and the shortened spelling always uses the platform separator.
    /// `strip_prefix` compares components, so a home written with repeated separators
    /// (`/tmp//reader`) also strips a path spelled without them (`/tmp/reader/notes.md`); the
    /// shortcut is used only when `~` expands back to the path as the rules compare them,
    /// and the absolute spelling is kept otherwise so rules still match the path.
    pub fn short_path_with_home(path: &Path, home: Option<&str>) -> String {
        let Some(home) = home.filter(|home| !home.is_empty()) else {
            return path.to_string_lossy().into_owned();
        };
        let text = path.to_string_lossy();
        let Ok(rest) = path.strip_prefix(Path::new(home)) else {
            return text.into_owned();
        };
        let shortened = if rest.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~{}{}", std::path::MAIN_SEPARATOR, rest.to_string_lossy())
        };
        let expanded = expand_home_in(&shortened, Some(Path::new(home)));
        if normalized_path(&expanded) == normalized_path(&text) {
            shortened
        } else {
            text.into_owned()
        }
    }

    pub fn save_layout_rule(&mut self) {
        let rule = self.new_rule(Kind::Folder);
        self.append_rule(&rule);
    }

    pub fn pin_entry(&mut self, hidden: bool) {
        let Some(rule) = self.focused_entry_rule(hidden) else {
            return;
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
        let node = match text.parse::<KdlNode>() {
            Ok(node) => node,
            Err(err) => {
                let error = format!("Couldn’t write the rule: {err}");
                self.store.write_error = Some(error.clone());
                if let Some(edit) = self.rule_edit.as_mut() {
                    edit.error = Some(error);
                }
                return false;
            }
        };
        let written = self.store.edit(config::CONFIG, |doc| {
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
        });
        self.after_rule_change();
        if written.is_ok() && self.settings == Some(SettingsTab::Rules) {
            self.reveal_rule(index);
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
        // Deleting the rule being edited closes its form; deleting another rule keeps a dirty
        // draft open and moves its index when the removed rule was above it.
        if self
            .rule_edit
            .as_ref()
            .is_some_and(|edit| !edit.new && edit.index == index)
        {
            self.close_rule_edit();
        }
        let _ = self.store.edit(config::CONFIG, |doc| {
            if let Some(&at) = rule_positions(doc).get(index) {
                doc.nodes_mut().remove(at);
            }
        });
        self.after_rule_change();
        if let Some(edit) = self.rule_edit.as_mut()
            && !edit.new
            && edit.index > index
        {
            edit.index -= 1;
        }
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
            self.reveal_rule(index);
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
        self.show_rule(focus, "No rule matches this folder.");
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
        self.show_rule(focus, "No rule matches the selected entry.");
    }

    fn reveal_rule(&mut self, index: usize) {
        self.rule_reveal = rule_key(&self.rules.rules, index).map(|key| (key, 1));
        self.rule_query = None;
    }

    fn show_rule(&mut self, focus: Option<usize>, missing: &str) {
        match focus {
            Some(index) => self.reveal_rule(index),
            None => {
                self.rule_reveal = None;
                self.rule_query = Some(missing.to_owned());
            }
        }
        self.settings = Some(SettingsTab::Rules);
    }
}

#[cfg(test)]
mod tests {
    use super::App;
    use std::path::Path;

    #[test]
    fn a_home_shortcut_matches_whole_path_components() {
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            App::short_path_with_home(Path::new("/home/reader/notes.md"), Some("/home/reader")),
            format!("~{sep}notes.md")
        );
        assert_eq!(
            App::short_path_with_home(Path::new("/home/reader/"), Some("/home/reader/")),
            "~",
            "the home folder itself is the whole shortcut"
        );
        assert_eq!(
            App::short_path_with_home(Path::new("/home/reader2/notes.md"), Some("/home/reader")),
            "/home/reader2/notes.md",
            "a sibling whose name starts with the home's is not below it"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_unix_backslash_is_not_a_home_boundary_and_a_root_home_shortens() {
        assert_eq!(
            App::short_path_with_home(Path::new("/home/reader\\notes.md"), Some("/home/reader")),
            "/home/reader\\notes.md",
            "a backslash is part of the name on Unix"
        );
        assert_eq!(
            App::short_path_with_home(Path::new("/etc/hosts"), Some("/")),
            "~/etc/hosts",
            "a root home shortens the paths below it"
        );
    }

    #[test]
    fn a_component_normalized_home_does_not_shorten_a_differently_spelled_path() {
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            App::short_path_with_home(Path::new("/tmp//reader/notes.md"), Some("/tmp//reader")),
            format!("~{sep}notes.md"),
            "a path spelled like the home keeps the shortcut"
        );
        assert_eq!(
            App::short_path_with_home(Path::new("/tmp/reader/notes.md"), Some("/tmp//reader")),
            "/tmp/reader/notes.md",
            "a path whose components match a repeated-separator home stays absolute"
        );
        assert_eq!(
            App::short_path_with_home(Path::new("/tmp/reader/"), Some("/tmp//reader")),
            "/tmp/reader/",
            "even a home folder spelled without the repeated separator is not shortened"
        );
    }
}
