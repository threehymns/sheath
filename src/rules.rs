use crate::app::Layout;
use kdl::{KdlDocument, KdlNode};
use rune_kit::SortDir;
use std::path::Path;

mod pattern;
mod prop;

pub(crate) use pattern::{CompiledGlob, CompiledPathGlob};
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
    // Indices into `rules` of the entry rules whose `hidden` word is not unset, in file
    // order: the only rules `hidden` reads, so a row pass never runs the matchers of an
    // entry rule that decides nothing.
    hidden_entries: Vec<usize>,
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
        let hidden_entries = rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.kind == Kind::Entry && rule.props.hidden != Prop::Unset)
            .map(|(index, _)| index)
            .collect();
        Ok(Rules {
            rules,
            hidden_entries,
        })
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

    /// Whether any rule is about entries, plus whether any entry matcher reads a row's path,
    /// in one scan: a filter over thousands of rows asks once per pass instead of once per
    /// row, and a rule set with no path pattern never turns a row's path into a string at
    /// all.
    pub fn entry_flags(&self) -> (bool, bool) {
        let mut has_entries = false;
        let mut needs_path = false;
        for rule in &self.rules {
            if rule.kind != Kind::Entry {
                continue;
            }
            has_entries = true;
            needs_path |= rule
                .matches
                .iter()
                .chain(&rule.excludes)
                .any(|matcher| matcher.path.is_some());
            if needs_path {
                return (true, true);
            }
        }
        (has_entries, needs_path)
    }

    pub fn hidden(&self, entry: &EntryRef<'_>) -> Option<bool> {
        // The last deciding rule wins, so walk the deciding entry rules backwards and
        // take the first that applies: its word is the answer outright (`inherit`
        // clears to nothing), and every earlier rule is already outvoted.
        for &index in self.hidden_entries.iter().rev() {
            let rule = &self.rules[index];
            if !rule.applies_to_entry(entry) {
                continue;
            }
            match rule.props.hidden {
                Prop::Set(hidden) => return Some(hidden),
                Prop::Inherit => return None,
                Prop::Unset => {}
            }
        }
        None
    }

    /// FNV-1a over the deciding entry rules `hidden` reads: their matchers, in order,
    /// and the hidden word each sets. A listing keys its cached parked-row count by
    /// this stamp, so a rule reload that changes a deciding rule misses the cache,
    /// while one that leaves them alone keeps it.
    pub(crate) fn hidden_fingerprint(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |bytes: &[u8]| {
            for &byte in bytes {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for &index in &self.hidden_entries {
            let rule = &self.rules[index];
            mix(&(rule.matches.len() as u64).to_le_bytes());
            for matcher in rule.matches.iter().chain(&rule.excludes) {
                for pattern in [&matcher.path, &matcher.name, &matcher.extension] {
                    match pattern {
                        Some(pattern) => {
                            mix(&[1]);
                            mix(pattern.as_bytes());
                        }
                        None => mix(&[0]),
                    }
                }
                let kind = match matcher.kind {
                    Some(EntryKind::File) => 1,
                    Some(EntryKind::Folder) => 2,
                    None => 0,
                };
                mix(&[kind]);
                for count in [matcher.min_items, matcher.max_items] {
                    match count {
                        Some(count) => {
                            mix(&[1]);
                            mix(&count.to_le_bytes());
                        }
                        None => mix(&[0]),
                    }
                }
            }
            match rule.props.hidden {
                Prop::Set(hidden) => {
                    mix(&[1]);
                    mix(&[u8::from(hidden)]);
                }
                Prop::Inherit => mix(&[2]),
                Prop::Unset => mix(&[0]),
            }
            mix(&[0xff]);
        }
        hash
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
