use crate::app::Layout;
use kdl::{KdlDocument, KdlNode};
use rune_kit::SortDir;
use std::collections::HashMap;
use std::path::Path;

mod pattern;
mod prop;

pub(crate) use pattern::{CompiledGlob, CompiledPathGlob, normalized_path};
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
        self.name
            .rsplit_once('.')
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

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(path) = &self.path {
            parts.push(format!("path={path}"));
        }
        if let Some(name) = &self.name {
            parts.push(format!("name={name}"));
        }
        if let Some(kind) = self.kind {
            parts.push(format!(
                "kind={}",
                match kind {
                    EntryKind::File => "file",
                    EntryKind::Folder => "folder",
                }
            ));
        }
        if let Some(extension) = &self.extension {
            parts.push(format!("extension={extension}"));
        }
        if let Some(min) = self.min_items {
            parts.push(format!("min-items={min}"));
        }
        if let Some(max) = self.max_items {
            parts.push(format!("max-items={max}"));
        }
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
    if let Some(path) = &matcher.path {
        parts.push(format!("path={}", quote(path)));
    }
    if let Some(value) = &matcher.name {
        parts.push(format!("name={}", quote(value)));
    }
    if let Some(kind) = matcher.kind {
        parts.push(format!(
            "kind=\"{}\"",
            match kind {
                EntryKind::File => "file",
                EntryKind::Folder => "folder",
            }
        ));
    }
    if let Some(extension) = &matcher.extension {
        parts.push(format!("extension={}", quote(extension)));
    }
    if let Some(min) = matcher.min_items {
        parts.push(format!("min-items={min}"));
    }
    if let Some(max) = matcher.max_items {
        parts.push(format!("max-items={max}"));
    }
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

/// The entry-rule work for one listing pass: exact literal path rules indexed by their
/// normalized path, and every other entry rule in its original order as fallback. Built
/// per pass and never cached on `Rules`, so in-place rule edits cannot leave it stale.
#[derive(Default)]
pub(crate) struct EntryPlan {
    exact: HashMap<String, Vec<usize>>,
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
        let exact = if self.exact.is_empty() {
            &[][..]
        } else {
            let key = normalized_path(entry.path);
            self.exact.get(key.as_ref()).map_or(&[][..], Vec::as_slice)
        };
        let mut hidden = None;
        let (mut exact_at, mut fallback_at) = (0, 0);
        // Exact candidates and fallback indices are disjoint and each list is in rule order,
        // so one merge walks both in the original order without allocating.
        while exact_at < exact.len() || fallback_at < self.fallback.len() {
            let index = if fallback_at >= self.fallback.len()
                || (exact_at < exact.len() && exact[exact_at] < self.fallback[fallback_at])
            {
                let index = exact[exact_at];
                exact_at += 1;
                index
            } else {
                let index = self.fallback[fallback_at];
                fallback_at += 1;
                index
            };
            let rule = &rules.rules[index];
            if rule.applies_to_entry(entry) {
                merge(&mut hidden, rule.props.hidden);
            }
        }
        hidden
    }
}

fn exact_matcher_key(matcher: &Matcher) -> Option<String> {
    if matcher.name.is_some()
        || matcher.kind.is_some()
        || matcher.extension.is_some()
        || matcher.min_items.is_some()
        || matcher.max_items.is_some()
    {
        return None;
    }
    pattern::exact_literal_path(matcher.path.as_deref()?)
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
    /// `hidden`, so they are left out; exact literal path rules go into the path index and
    /// every other active entry rule is scanned in order as fallback.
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
            let keys: Option<Vec<String>> = if rule.excludes.is_empty() && !rule.matches.is_empty()
            {
                rule.matches.iter().map(exact_matcher_key).collect()
            } else {
                None
            };
            match keys {
                Some(keys) => {
                    for key in keys {
                        let indices = plan.exact.entry(key).or_default();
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
    let name = node
        .get(0)
        .and_then(|entry| entry.as_string())
        .map(str::to_owned);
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
    if let Some(path) = node.get(0).and_then(|entry| entry.as_string()) {
        matcher.path = Some(path.to_owned());
    }
    for entry in node.entries() {
        let Some(key) = entry.name().map(|name| name.value()) else {
            continue;
        };
        let value = entry
            .value()
            .as_string()
            .map(str::to_owned)
            .or_else(|| entry.value().as_integer().map(|number| number.to_string()))
            .ok_or_else(|| format!("`{key}` needs a string or a number"))?;
        match key {
            "path" => matcher.path = Some(value),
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
