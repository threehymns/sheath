//! The patterns a rule's matchers name: glob text, whole paths with `~`, and how the config
//! writes a string back out.
//!
//! A matcher pattern is compiled once, at parse, into tokens ([`CompiledGlob`]), so matching
//! a row never re-reads the pattern. Matching itself is a dynamic-programming pass over the
//! token and text positions — `O(tokens × text)` worst case, with no backtracking — where the
//! old matcher recursed on every way a `*` could split the text and re-scanned the text for a
//! separator at every split point, so a multi-star pattern against a long non-matching name
//! (or path) cost combinatorial time on the thread applying the rules.

use std::path::{Path, PathBuf};

pub fn quote(text: &str) -> String {
    kdl::KdlValue::String(text.to_owned()).to_string()
}

/// One home-folder lookup shared across a rule parse. It resolves only when a tilde pattern
/// needs it, so a config with no `~` patterns pays no filesystem stat.
pub(crate) struct HomeLookup {
    resolved: Option<Option<PathBuf>>,
}

impl HomeLookup {
    pub(crate) fn new() -> Self {
        Self { resolved: None }
    }

    pub(crate) fn resolve(&mut self) -> Option<&Path> {
        self.resolved
            .get_or_insert_with(crate::app::home_dir)
            .as_deref()
    }
}

pub fn glob(pattern: &str, text: &str) -> bool {
    CompiledGlob::compile(pattern).matches(text.as_bytes())
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

/// One piece of a compiled pattern. A `**` standing as a whole component is a `GlobStar`;
/// any other run of `*` is a plain `Star`, as gitignore reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Literal(u8),
    Separator(u8),
    Any,
    Star,
    GlobStar,
}

fn tokens(pattern: &[u8]) -> Vec<Token> {
    let mut tokens = Vec::with_capacity(pattern.len());
    let mut at = 0;
    while at < pattern.len() {
        match pattern[at] {
            b'*' => {
                let run = pattern[at..]
                    .iter()
                    .take_while(|&&byte| byte == b'*')
                    .count();
                // A whole component starts at the pattern's start or right after a separator
                // byte. That is exactly where the matching below is ever at a boundary: the
                // start, and just after a separator token has matched. A run of stars is one
                // run, so the byte before a run is never itself a `*`.
                let whole = run == 2
                    && (at == 0 || is_separator(pattern[at - 1]))
                    && (at + run == pattern.len() || is_separator(pattern[at + run]));
                tokens.push(if whole { Token::GlobStar } else { Token::Star });
                at += run;
            }
            b'?' => {
                tokens.push(Token::Any);
                at += 1;
            }
            separator if is_separator(separator) => {
                tokens.push(Token::Separator(separator));
                at += 1;
            }
            literal => {
                tokens.push(Token::Literal(literal));
                at += 1;
            }
        }
    }
    tokens
}

/// A glob compiled once: the pattern it came from, and its tokens. The source is kept so a
/// matcher whose pattern text was edited after compiling can tell its compiled form is stale
/// and recompile instead of matching the old pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledGlob {
    source: String,
    tokens: Vec<Token>,
    /// Exact bytes before the first wildcard, which every match starts with.
    prefix: Vec<u8>,
    /// Exact bytes after the last wildcard, which every match ends with, except that a
    /// whole-component `**` before `/` may skip that `/` with it (`**/a` matches `a`).
    suffix: Vec<u8>,
    wildcard: bool,
    /// Exactly one `*` and nothing else wildcarded: matching is the prefix and suffix
    /// with a separator-free run between them.
    single_star: bool,
}

impl CompiledGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        let tokens = tokens(pattern.as_bytes());
        let wildcards = tokens
            .iter()
            .filter(|token| matches!(token, Token::Any | Token::Star | Token::GlobStar))
            .count();
        let wildcard = wildcards > 0;
        let single_star = wildcards == 1 && tokens.iter().any(|token| matches!(token, Token::Star));
        let prefix: Vec<u8> = tokens
            .iter()
            .map_while(|token| match token {
                Token::Literal(byte) | Token::Separator(byte) => Some(*byte),
                _ => None,
            })
            .collect();
        let suffix = if wildcard {
            suffix_bytes(&tokens)
        } else {
            Vec::new()
        };
        Self {
            source: pattern.to_owned(),
            tokens,
            prefix,
            suffix,
            wildcard,
            single_star,
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn matches(&self, text: &[u8]) -> bool {
        if !self.wildcard {
            return text == self.prefix.as_slice();
        }
        // A match must hold the literal bytes before the first wildcard at the start and
        // the literal bytes after the last wildcard at the end, with room for both. This
        // rejects most non-matching rows in constant time without building the DP tables;
        // a trailing `*.log` against a `.txt` folder, say.
        if text.len() < self.prefix.len() + self.suffix.len()
            || !text.starts_with(&self.prefix)
            || !text.ends_with(&self.suffix)
        {
            return false;
        }
        let len = text.len();
        if self.single_star {
            let middle = &text[self.prefix.len()..len - self.suffix.len()];
            return !middle.iter().any(|&byte| is_separator(byte));
        }
        // Three rows of the suffix table, token by token from the last: `next` is the row for
        // the tokens after the current one, `after` the row after those (only a `GlobStar`
        // reads it, for the tokens past its separator), and `current` is filled in for the
        // token being computed. A cell is true when the remaining tokens match the remaining
        // text from that position.
        let mut next = vec![false; len + 1];
        next[len] = true;
        let mut after = vec![false; len + 1];
        let mut current = vec![false; len + 1];
        for (index, token) in self.tokens.iter().enumerate().rev() {
            match token {
                Token::Literal(byte) | Token::Separator(byte) => {
                    for at in 0..len {
                        current[at] = text[at] == *byte && next[at + 1];
                    }
                    current[len] = false;
                }
                Token::Any => {
                    for at in 0..len {
                        current[at] = !is_separator(text[at]) && next[at + 1];
                    }
                    current[len] = false;
                }
                Token::Star => {
                    for at in (0..=len).rev() {
                        current[at] =
                            next[at] || (at < len && !is_separator(text[at]) && current[at + 1]);
                    }
                }
                Token::GlobStar => match self.tokens.get(index + 1) {
                    // A trailing `**` consumes the rest of the text, separators included.
                    None => current.fill(true),
                    // `**` before a separator: the rest may start at any later separator (the
                    // `**` crossing segments to reach it), and a `/` may instead be skipped
                    // together with the `**`, matching the rest right here with no segment
                    // crossed at all. A `\` gets no such skip: only `/` is skipped.
                    Some(Token::Separator(separator)) => {
                        let separator = *separator;
                        let mut crossed = false;
                        for at in (0..=len).rev() {
                            crossed |= at < len && text[at] == separator && after[at + 1];
                            current[at] = crossed || (separator == b'/' && after[at]);
                        }
                    }
                    // Unreachable by construction — a whole-component `**` is only compiled
                    // before a separator or the pattern's end — but a crossing star is the
                    // sound reading if it ever happens.
                    Some(_) => {
                        for at in (0..=len).rev() {
                            current[at] = next[at] || (at < len && current[at + 1]);
                        }
                    }
                },
            }
            std::mem::swap(&mut next, &mut after);
            std::mem::swap(&mut next, &mut current);
        }
        next[0]
    }
}

/// The literal bytes after a glob's last wildcard. A whole-component `**` followed by `/`
/// may skip that separator, so the leading `/` of the suffix is dropped for that pair.
fn suffix_bytes(tokens: &[Token]) -> Vec<u8> {
    let mut suffix = Vec::new();
    for index in (0..tokens.len()).rev() {
        match tokens[index] {
            Token::Literal(byte) | Token::Separator(byte) => suffix.push(byte),
            Token::GlobStar => {
                if matches!(tokens.get(index + 1), Some(Token::Separator(b'/'))) {
                    suffix.pop();
                }
                break;
            }
            Token::Any | Token::Star => break,
        }
    }
    suffix.reverse();
    suffix
}

/// A path pattern compiled once: `~` expanded and `\` folded to `/` at compile time, plus the
/// pattern without a trailing `/**` when it has one, because a trailing `/**` also covers the
/// folder it hangs from (`/w/**` covers `/w` itself, where the glob alone asks for a `/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledPathGlob {
    source: String,
    glob: CompiledGlob,
    base: Option<CompiledGlob>,
}

impl CompiledPathGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        let expanded = expand_home(pattern).replace('\\', "/");
        Self::from_expanded(pattern, expanded)
    }

    pub(crate) fn compile_with_home(pattern: &str, home: Option<&Path>) -> Self {
        let expanded = expand_home_with(pattern, home).replace('\\', "/");
        Self::from_expanded(pattern, expanded)
    }

    fn from_expanded(pattern: &str, expanded: String) -> Self {
        let base = expanded.strip_suffix("/**").map(CompiledGlob::compile);
        Self {
            source: pattern.to_owned(),
            glob: CompiledGlob::compile(&expanded),
            base,
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        let path = path.replace('\\', "/");
        let path = path.trim_end_matches('/');
        let path = if path.is_empty() { "/" } else { path };
        let hits = self.glob.matches(path.as_bytes());
        let base_hits = self
            .base
            .as_ref()
            .is_some_and(|base| base.matches(path.as_bytes()));
        hits || base_hits
    }
}

pub fn path_match(pattern: &str, path: &str) -> bool {
    CompiledPathGlob::compile(pattern).matches(path)
}

pub fn expand_home(pattern: &str) -> String {
    if !pattern.starts_with('~') {
        return pattern.to_owned();
    }
    expand_home_with(pattern, crate::app::home_dir().as_deref())
}

pub(crate) fn expand_home_with(pattern: &str, home: Option<&Path>) -> String {
    let Some(rest) = pattern.strip_prefix('~') else {
        return pattern.to_owned();
    };
    let Some(home) = home else {
        return pattern.to_owned();
    };
    format!(
        "{}{rest}",
        home.to_string_lossy().trim_end_matches(['/', '\\'])
    )
}

#[cfg(test)]
mod tests {
    use super::{CompiledPathGlob, expand_home_with};
    use std::path::Path;

    #[test]
    fn explicit_home_expands_tilde_without_reading_the_environment() {
        let home = Path::new("/home/alice/");
        assert_eq!(expand_home_with("~/notes", Some(home)), "/home/alice/notes");
        assert_eq!(
            expand_home_with("~\\notes", Some(home)),
            "/home/alice\\notes"
        );
        assert_eq!(
            expand_home_with("/absolute/path", Some(home)),
            "/absolute/path",
            "a pattern without a tilde is untouched"
        );
        assert_eq!(
            expand_home_with("~/notes", None),
            "~/notes",
            "no home leaves the tilde pattern as written"
        );
    }

    #[test]
    fn a_path_compiled_with_an_explicit_home_matches_like_the_expanded_pattern() {
        let home = Path::new("/home/alice");
        let compiled = CompiledPathGlob::compile_with_home("~/work/**", Some(home));
        assert!(compiled.matches("/home/alice/work"));
        assert!(compiled.matches("/home/alice/work/projects/deep"));
        assert!(!compiled.matches("/home/alice/workshop"));
        assert!(!compiled.matches("/home/bob/work"));

        let folded = CompiledPathGlob::compile_with_home("~\\work\\**", Some(home));
        assert!(folded.matches("/home/alice/work\\"));
        assert!(folded.matches("/home/alice/work/a/b"));
    }

    #[test]
    fn a_path_compiled_without_a_home_keeps_the_tilde_literal() {
        let compiled = CompiledPathGlob::compile_with_home("~/work/**", None);
        assert!(compiled.matches("~/work"));
        assert!(compiled.matches("~/work/deep"));
        assert!(!compiled.matches("/home/alice/work"));
    }
}
