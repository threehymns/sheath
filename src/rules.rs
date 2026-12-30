use crate::app::Layout;
use kdl::{KdlDocument, KdlNode};
use rune_kit::SortDir;
use std::collections::HashMap;
use std::path::Path;

mod pattern;
mod prop;

pub(crate) use pattern::{CompiledGlob, CompiledPathGlob, expand_home_in, normalized_path};
pub use pattern::{glob, path_match, quote};
pub use prop::{Prop, PropId, Props};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Entry,
}

impl Kind {
    pub fn node(self) -> &'static str {
        match self {
            Kind::Folder => "folder-rule",
            Kind::Entry => "entry-rule",
        }
    }

    pub fn from_node(name: &str) -> Option<Kind> {
        match name {
            "folder-rule" => Some(Kind::Folder),
            "entry-rule" => Some(Kind::Entry),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "Folder",
            Kind::Entry => "Entry",
        }
    }

    /// The word a sentence uses about the kind.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Entry => "entry",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
}

impl EntryKind {
    fn as_str(self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Folder => "folder",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Kind,
    Size,
    Modified,
}

impl SortKey {
    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Kind => "kind",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
        }
    }

    pub fn from_column(value: &str) -> Option<SortKey> {
        match value {
            "name" => Some(SortKey::Name),
            "kind" => Some(SortKey::Kind),
            "size" => Some(SortKey::Size),
            "modified" => Some(SortKey::Modified),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Matcher {
    pub path: Option<String>,
    pub name: Option<String>,
    pub kind: Option<EntryKind>,
    pub extension: Option<String>,
    pub min_items: Option<usize>,
    pub max_items: Option<usize>,
    // The patterns above, compiled once at parse. A cache, not part of a matcher's identity:
    // equality and the debug form see only the pattern text, and a matcher built or edited
    // without compiling re-derives its form from the text it currently carries.
    pub(crate) path_glob: Option<CompiledPathGlob>,
    pub(crate) name_glob: Option<CompiledGlob>,
    pub(crate) extension_glob: Option<CompiledGlob>,
}

impl std::fmt::Debug for Matcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matcher")
            .field("path", &self.path)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("extension", &self.extension)
            .field("min_items", &self.min_items)
            .field("max_items", &self.max_items)
            .finish()
    }
}

impl PartialEq for Matcher {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.name == other.name
            && self.kind == other.kind
            && self.extension == other.extension
            && self.min_items == other.min_items
            && self.max_items == other.max_items
    }
}

impl Eq for Matcher {}

pub struct EntryRef<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub is_dir: bool,
}

impl EntryRef<'_> {
    fn extension(&self) -> &str {
        // A leading dot names a hidden file, not an extension: `.bashrc` has none, matching
        // `Path::extension` and the kind column. `..foo` still ends in `.foo`.
        self.name
            .rsplit_once('.')
            .filter(|(stem, _)| !stem.is_empty())
            .map(|(_, extension)| extension)
            .unwrap_or("")
    }
}

impl Matcher {
    fn matches_folder(&self, path: &str, count: usize) -> bool {
        self.path
            .as_ref()
            .is_none_or(|pattern| self.path_matches(pattern, path))
            && self.min_items.is_none_or(|min| count >= min)
            && self.max_items.is_none_or(|max| count <= max)
    }

    fn matches_entry(&self, entry: &EntryRef<'_>) -> bool {
        self.path
            .as_ref()
            .is_none_or(|pattern| self.path_matches(pattern, entry.path))
            && self
                .name
                .as_ref()
                .is_none_or(|pattern| self.name_matches(pattern, entry.name))
            && self
                .extension
                .as_ref()
                .is_none_or(|pattern| self.extension_matches(pattern, entry.extension()))
            && self
                .kind
                .is_none_or(|kind| (kind == EntryKind::Folder) == entry.is_dir)
    }

    // The compiled form of the pattern as parsed, unless the text has since been edited (or
    // the matcher was built without compiling), in which case compile the current text.
    fn path_matches(&self, pattern: &str, path: &str) -> bool {
        match &self.path_glob {
            Some(compiled) if compiled.source() == pattern => compiled.matches(path),
            _ => path_match(pattern, path),
        }
    }

    fn name_matches(&self, pattern: &str, name: &str) -> bool {
        Self::glob_matches(&self.name_glob, pattern, name)
    }

    fn extension_matches(&self, pattern: &str, extension: &str) -> bool {
        Self::glob_matches(&self.extension_glob, pattern, extension)
    }

    fn glob_matches(compiled: &Option<CompiledGlob>, pattern: &str, text: &str) -> bool {
        match compiled {
            Some(compiled) if compiled.source() == pattern => compiled.matches(text.as_bytes()),
            _ => glob(pattern, text),
        }
    }

    fn compile(&mut self) {
        self.path_glob = self.path.as_deref().map(CompiledPathGlob::compile);
        self.name_glob = self.name.as_deref().map(CompiledGlob::compile);
        self.extension_glob = self.extension.as_deref().map(CompiledGlob::compile);
    }

    fn each_field(&self, mut visit: impl FnMut(&'static str, &str)) {
        if let Some(path) = &self.path {
            visit("path", path);
        }
        if let Some(name) = &self.name {
            visit("name", name);
        }
        if let Some(kind) = self.kind {
            visit("kind", kind.as_str());
        }
        if let Some(extension) = &self.extension {
            visit("extension", extension);
        }
        if let Some(min) = self.min_items {
            let min = min.to_string();
            visit("min-items", &min);
        }
        if let Some(max) = self.max_items {
            let max = max.to_string();
            visit("max-items", &max);
        }
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        self.each_field(|key, value| parts.push(format!("{key}={value}")));
        parts.join(" ")
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub name: Option<String>,
    pub kind: Kind,
    pub matches: Vec<Matcher>,
    pub excludes: Vec<Matcher>,
    pub props: Props,
}

impl Rule {
    fn applies_to_folder(&self, path: &str, count: usize) -> bool {
        if self.kind != Kind::Folder {
            return false;
        }
        let matched =
            self.matches.is_empty() || self.matches.iter().any(|m| m.matches_folder(path, count));
        matched && !self.excludes.iter().any(|m| m.matches_folder(path, count))
    }

    fn applies_to_entry(&self, entry: &EntryRef<'_>) -> bool {
        if self.kind != Kind::Entry {
            return false;
        }
        let matched =
            self.matches.is_empty() || self.matches.iter().any(|m| m.matches_entry(entry));
        matched && !self.excludes.iter().any(|m| m.matches_entry(entry))
    }

    pub fn summary(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        let first = self
            .matches
            .first()
            .map(Matcher::summary)
            .unwrap_or_default();
        if first.is_empty() {
            "everything".to_owned()
        } else {
            first
        }
    }

    pub fn kind_label(&self) -> &'static str {
        self.kind.label()
    }

    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        for matcher in &self.matches {
            parts.push(format!("match {}", matcher.summary()));
        }
        for matcher in &self.excludes {
            parts.push(format!("exclude {}", matcher.summary()));
        }
        parts.extend(
            PropId::ALL
                .iter()
                .filter_map(|prop| prop.kdl_line(&self.props)),
        );
        if parts.is_empty() {
            "everything".to_owned()
        } else {
            parts.join("  ")
        }
    }

    // The node as the parser reads it back. The editor writes this over the rule's old node.
    pub fn to_kdl(&self) -> String {
        let mut text = match &self.name {
            Some(name) => format!("{} {} {{\n", self.kind.node(), quote(name)),
            None => format!("{} {{\n", self.kind.node()),
        };
        for matcher in &self.matches {
            text.push_str(&directive("match", matcher));
        }
        for matcher in &self.excludes {
            text.push_str(&directive("exclude", matcher));
        }
        for prop in PropId::ALL {
            if let Some(line) = prop.kdl_line(&self.props) {
                text.push_str("    ");
                text.push_str(&line);
                text.push('\n');
            }
        }
        text.push_str("}\n");
        text
    }
}

fn directive(name: &str, matcher: &Matcher) -> String {
    let mut parts = vec![name.to_owned()];
    matcher.each_field(|key, value| {
        let value = match key {
            "path" | "name" | "extension" => quote(value),
            "kind" => format!("\"{value}\""),
            _ => value.to_owned(),
        };
        parts.push(format!("{key}={value}"));
    });
    format!("    {}\n", parts.join(" "))
}

#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub rules: Vec<Rule>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub layout: Option<Layout>,
    pub sort: Option<SortKey>,
    pub direction: Option<SortDir>,
    pub show_hidden: Option<bool>,
}

impl Resolved {
    pub fn or(self, fallback: Resolved) -> Resolved {
        Resolved {
            layout: self.layout.or(fallback.layout),
            sort: self.sort.or(fallback.sort),
            direction: self.direction.or(fallback.direction),
            show_hidden: self.show_hidden.or(fallback.show_hidden),
        }
    }
}

fn merge<T: Copy>(slot: &mut Option<T>, prop: Prop<T>) {
    match prop {
        Prop::Set(value) => *slot = Some(value),
        Prop::Inherit => *slot = None,
        Prop::Unset => {}
    }
}

/// The entry-rule work for one listing pass: rules that can be narrowed by an exact path,
/// exact name, exact extension, or `*.ext` name suffix go into their buckets; every other
/// active entry rule is scanned in original order as fallback. Built per pass and never
/// cached on `Rules`, so in-place rule edits cannot leave it stale.
#[derive(Default)]
pub(crate) struct EntryPlan {
    paths: HashMap<String, Vec<usize>>,
    names: HashMap<String, Vec<usize>>,
    extensions: HashMap<String, Vec<usize>>,
    // `*.ext` name patterns are keyed apart from exact extensions: `.env` has no extension,
    // so an `extension="env"` matcher must not see it, while `name="*.env"` matches it.
    suffixes: HashMap<String, Vec<usize>>,
    fallback: Vec<usize>,
    has_entries: bool,
    needs_path: bool,
}

impl EntryPlan {
    pub(crate) fn has_entries(&self) -> bool {
        self.has_entries
    }

    pub(crate) fn needs_path(&self) -> bool {
        self.needs_path
    }

    pub(crate) fn hidden(&self, rules: &Rules, entry: &EntryRef<'_>) -> Option<bool> {
        if !self.has_entries {
            return None;
        }
        let path_key = (!self.paths.is_empty()).then(|| normalized_path(entry.path));
        let path_list = path_key
            .as_deref()
            .and_then(|key| self.paths.get(key))
            .map_or(&[][..], Vec::as_slice);
        let name_list = self.names.get(entry.name).map_or(&[][..], Vec::as_slice);
        let extension = entry.extension();
        let extension_list = if self.extensions.is_empty() {
            &[][..]
        } else {
            self.extensions
                .get(extension)
                .map_or(&[][..], Vec::as_slice)
        };
        // A `*.ext` name pattern looks up the entry's extension, and also the whole name
        // after a leading dot: the dotfile `.env` has no extension, yet `*.env` matches it.
        let suffix_lists: [&[usize]; 2] = if self.suffixes.is_empty() {
            [&[], &[]]
        } else {
            [
                self.suffixes.get(extension).map_or(&[][..], Vec::as_slice),
                entry
                    .name
                    .strip_prefix('.')
                    .and_then(|name| self.suffixes.get(name))
                    .map_or(&[][..], Vec::as_slice),
            ]
        };
        let lists = [
            path_list,
            name_list,
            extension_list,
            suffix_lists[0],
            suffix_lists[1],
            &self.fallback[..],
        ];
        let mut at = [0usize; 6];
        let mut hidden = None;
        // Candidate lists are disjoint or may share a rule index, and every list is in rule
        // order. Repeatedly pick the smallest next index, consume it from every list, and run
        // the full rule check once, preserving original rule order without allocating.
        loop {
            let mut index = usize::MAX;
            for (position, list) in lists.iter().enumerate() {
                if at[position] < list.len() {
                    index = index.min(list[at[position]]);
                }
            }
            if index == usize::MAX {
                break;
            }
            for (position, list) in lists.iter().enumerate() {
                while at[position] < list.len() && list[at[position]] == index {
                    at[position] += 1;
                }
            }
            let rule = &rules.rules[index];
            if rule.applies_to_entry(entry) {
                merge(&mut hidden, rule.props.hidden);
            }
        }
        hidden
    }
}

#[derive(PartialEq, Eq)]
enum EntryKey {
    Path(String),
    Name(String),
    Extension(String),
    Suffix(String),
}

fn exact_name(pattern: &str) -> Option<&str> {
    (!pattern.bytes().any(|byte| byte == b'*' || byte == b'?')).then_some(pattern)
}

fn exact_extension(pattern: &str) -> Option<&str> {
    (!pattern.bytes().any(|byte| byte == b'*' || byte == b'?')).then_some(pattern)
}

/// The extension of a simple `*.ext` name pattern. More unusual suffix globs stay in the
/// linear fallback rather than risking a wrong bucket. Its own bucket keeps the dotfile case:
/// `*.env` matches `.env`, which `extension="env"` must not match.
fn name_suffix_extension(pattern: &str) -> Option<&str> {
    let extension = pattern.strip_prefix("*.")?;
    if extension.is_empty()
        || extension
            .bytes()
            .any(|byte| matches!(byte, b'*' | b'?' | b'.' | b'/' | b'\\'))
    {
        return None;
    }
    Some(extension)
}

/// One necessary-condition bucket key for a matcher. Any keyed field is enough because the
/// full matcher still runs; pick the most selective available field to keep candidate lists
/// short. A matcher with none of these keys puts its whole rule into the fallback list.
fn matcher_key(matcher: &Matcher) -> Option<EntryKey> {
    if let Some(path) = matcher.path.as_deref()
        && let Some(key) = pattern::exact_literal_path(path)
    {
        return Some(EntryKey::Path(key));
    }
    if let Some(name) = matcher.name.as_deref() {
        if let Some(key) = exact_name(name) {
            return Some(EntryKey::Name(key.to_owned()));
        }
        if let Some(extension) = matcher.extension.as_deref()
            && let Some(key) = exact_extension(extension)
        {
            return Some(EntryKey::Extension(key.to_owned()));
        }
        if let Some(extension) = name_suffix_extension(name) {
            return Some(EntryKey::Suffix(extension.to_owned()));
        }
        return None;
    }
    if let Some(extension) = matcher.extension.as_deref()
        && let Some(key) = exact_extension(extension)
    {
        return Some(EntryKey::Extension(key.to_owned()));
    }
    None
}

impl Rules {
    pub fn parse(doc: &KdlDocument) -> Result<Rules, String> {
        let mut rules = Vec::new();
        for node in doc.nodes() {
            let name = node.name().value();
            match Kind::from_node(name) {
                Some(kind) => rules.push(parse_rule(node, kind)?),
                // The config schema admits exactly `settings`, `folder-rule` and
                // `entry-rule` at the top level; anything else (a typo'd
                // `foldr-rule` above all) is an error, never a silently skipped node.
                None if name == "settings" => {}
                None => {
                    return Err(format!(
                        "unknown top-level node `{name}`; the config holds `settings`, \
                         `folder-rule` and `entry-rule` nodes"
                    ));
                }
            }
        }
        Ok(Rules { rules })
    }

    pub fn resolve(&self, path: &Path, count: usize) -> Resolved {
        let path = path.to_string_lossy();
        let mut resolved = Resolved::default();
        for rule in &self.rules {
            if !rule.applies_to_folder(&path, count) {
                continue;
            }
            merge(&mut resolved.layout, rule.props.layout);
            merge(&mut resolved.sort, rule.props.sort);
            merge(&mut resolved.direction, rule.props.direction);
            merge(&mut resolved.show_hidden, rule.props.show_hidden);
        }
        resolved
    }

    /// The last folder rule that applies: `resolve` lets the last `Set` win property by
    /// property, so the last match is the rule deciding what is on screen, and the one a
    /// reveal should open.
    pub fn last_folder(&self, path: &Path, count: usize) -> Option<usize> {
        let path = path.to_string_lossy();
        self.rules
            .iter()
            .rposition(|rule| rule.applies_to_folder(&path, count))
    }

    /// The last entry rule that applies, for the same reason as `last_folder`.
    pub fn last_entry(&self, entry: &EntryRef<'_>) -> Option<usize> {
        self.rules
            .iter()
            .rposition(|rule| rule.applies_to_entry(entry))
    }

    /// Build the per-pass entry-rule plan. Rules whose hidden property is unset cannot change
    /// `hidden`, so they are left out. A rule whose positive matchers all have a narrow key
    /// goes into the matching buckets; every other active entry rule is scanned in order as
    /// fallback. Excludes and other fields are still checked by the full rule after lookup.
    pub(crate) fn entry_plan(&self) -> EntryPlan {
        let mut plan = EntryPlan::default();
        for (index, rule) in self.rules.iter().enumerate() {
            if rule.kind != Kind::Entry || rule.props.hidden == Prop::Unset {
                continue;
            }
            plan.has_entries = true;
            plan.needs_path |= rule
                .matches
                .iter()
                .chain(&rule.excludes)
                .any(|matcher| matcher.path.is_some());
            let keys: Option<Vec<EntryKey>> = if rule.matches.is_empty() {
                None
            } else {
                rule.matches.iter().map(matcher_key).collect()
            };
            match keys {
                Some(keys) => {
                    for key in keys {
                        let indices = match key {
                            EntryKey::Path(key) => plan.paths.entry(key).or_default(),
                            EntryKey::Name(key) => plan.names.entry(key).or_default(),
                            EntryKey::Extension(key) => plan.extensions.entry(key).or_default(),
                            EntryKey::Suffix(key) => plan.suffixes.entry(key).or_default(),
                        };
                        if indices.last() != Some(&index) {
                            indices.push(index);
                        }
                    }
                }
                None => plan.fallback.push(index),
            }
        }
        plan
    }

    /// The linear reference: kept as the oracle the per-pass plan is checked against in
    /// tests.
    #[cfg(test)]
    pub fn hidden(&self, entry: &EntryRef<'_>) -> Option<bool> {
        let mut hidden = None;
        for rule in &self.rules {
            if rule.applies_to_entry(entry) {
                merge(&mut hidden, rule.props.hidden);
            }
        }
        hidden
    }
}

fn parse_rule(node: &KdlNode, kind: Kind) -> Result<Rule, String> {
    let mut name = None;
    let mut positional = false;
    for entry in node.entries() {
        if entry.name().is_some() {
            continue;
        }
        if positional {
            return Err(format!("{} takes one name, not several", kind.node()));
        }
        positional = true;
        let text = entry
            .value()
            .as_string()
            .ok_or_else(|| format!("{}'s name must be a string", kind.node()))?;
        name = Some(text.to_owned());
    }
    let mut rule = Rule {
        name,
        kind,
        matches: Vec::new(),
        excludes: Vec::new(),
        props: Props::default(),
    };
    let Some(children) = node.children() else {
        return Ok(rule);
    };
    for child in children.nodes() {
        match child.name().value() {
            "match" => rule.matches.push(parse_matcher(child, kind)?),
            "exclude" => rule.excludes.push(parse_matcher(child, kind)?),
            other => {
                let Some(prop) = PropId::from_name(other) else {
                    let names = PropId::ALL
                        .iter()
                        .map(|prop| prop.name())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(format!("unknown property `{other}`; rules support {names}"));
                };
                if prop.kind() != kind {
                    return Err(format!(
                        "`{other}` is only for {} rules",
                        prop.kind().noun()
                    ));
                }
                let Some(entry) = child.get(0) else {
                    return Err(format!("`{other}` needs a value"));
                };
                if child.entries().len() > 1 {
                    return Err(format!("`{other}` takes one value, not several"));
                }
                let value = if let Some(text) = entry.as_string() {
                    text.to_owned()
                } else if let Some(flag) = entry.as_bool() {
                    flag.to_string()
                } else {
                    return Err(format!("`{other}` needs a value"));
                };
                if !prop.set(&mut rule.props, &value) {
                    return Err(format!("`{other}` does not accept `{value}`"));
                }
            }
        }
    }
    Ok(rule)
}

fn parse_matcher(node: &KdlNode, kind: Kind) -> Result<Matcher, String> {
    let mut matcher = Matcher::default();
    for entry in node.entries() {
        let Some(key) = entry.name().map(|name| name.value()) else {
            if matcher.path.is_some() {
                return Err("a matcher takes one path, not several".to_owned());
            }
            let path = entry
                .value()
                .as_string()
                .ok_or_else(|| "a matcher's path must be a string".to_owned())?;
            matcher.path = Some(path.to_owned());
            continue;
        };
        let value = entry
            .value()
            .as_string()
            .map(str::to_owned)
            .or_else(|| entry.value().as_integer().map(|number| number.to_string()))
            .ok_or_else(|| format!("`{key}` needs a string or a number"))?;
        match key {
            "path" => {
                if matcher.path.is_some() {
                    return Err("a matcher takes one path, not several".to_owned());
                }
                matcher.path = Some(value);
            }
            "name" => matcher.name = Some(value),
            "kind" => {
                matcher.kind = Some(match value.as_str() {
                    "file" => EntryKind::File,
                    "folder" => EntryKind::Folder,
                    other => return Err(format!("`kind` does not accept `{other}`")),
                })
            }
            "extension" => matcher.extension = Some(value),
            "min-items" => matcher.min_items = Some(parse_count(key, &value)?),
            "max-items" => matcher.max_items = Some(parse_count(key, &value)?),
            other => return Err(format!("unknown matcher `{other}`")),
        }
    }
    if kind == Kind::Folder
        && (matcher.name.is_some() || matcher.kind.is_some() || matcher.extension.is_some())
    {
        return Err(
            "folder rules match path, min-items, and max-items; name, kind, and extension are \
             for entry rules"
                .to_owned(),
        );
    }
    if kind == Kind::Entry && (matcher.min_items.is_some() || matcher.max_items.is_some()) {
        return Err(
            "entry rules match path, name, kind, and extension; min-items and max-items are for \
             folder rules"
                .to_owned(),
        );
    }
    matcher.compile();
    Ok(matcher)
}

fn parse_count(key: &str, value: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("`{key}` needs a whole number, not `{value}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_rules(text: &str) -> Rules {
        let doc: KdlDocument = text.parse().expect("the test's KDL parses");
        Rules::parse(&doc).expect("the test's rules parse")
    }

    fn entry<'a>(path: &'a str, name: &'a str) -> EntryRef<'a> {
        EntryRef {
            path,
            name,
            is_dir: false,
        }
    }

    #[test]
    fn a_dotfile_has_no_extension_for_entry_rules() {
        let rules = parse_rules(
            "entry-rule \"shell\" {\n    match extension=\"bashrc\"\n    hidden #true\n}\n",
        );
        assert_eq!(rules.hidden(&entry("/w/.bashrc", ".bashrc")), None);
        assert_eq!(rules.hidden(&entry("/w/x.bashrc", "x.bashrc")), Some(true));
        let plan = rules.entry_plan();
        assert_eq!(
            plan.hidden(&rules, &entry("/w/.bashrc", ".bashrc")),
            None,
            "the extension bucket agrees a dotfile has no extension"
        );

        let inherited = parse_rules(
            "entry-rule \"conf\" {\n    match extension=\"conf\"\n    hidden #true\n}\n",
        );
        assert_eq!(
            inherited.hidden(&entry("/w/.config/app.conf", "app.conf")),
            Some(true)
        );
    }

    #[test]
    fn a_property_takes_one_value() {
        for text in [
            "folder-rule \"x\" {\n    match path=\"/w\"\n    layout grid list\n}\n",
            "entry-rule \"x\" {\n    match path=\"/w\"\n    hidden #true #false\n}\n",
        ] {
            let doc: KdlDocument = text.parse().unwrap();
            let error = Rules::parse(&doc).expect_err("a property takes one value");
            assert!(error.contains("takes one value"), "{error}");
        }
    }

    #[test]
    fn a_matcher_takes_one_path() {
        for text in [
            "entry-rule \"x\" {\n    match \"/a\" path=\"/b\"\n    hidden #true\n}\n",
            "entry-rule \"x\" {\n    match path=\"/a\" path=\"/b\"\n    hidden #true\n}\n",
        ] {
            let doc: KdlDocument = text.parse().unwrap();
            let error = Rules::parse(&doc).expect_err("a matcher takes one path");
            assert!(error.contains("one path"), "{error}");
        }
    }
}
