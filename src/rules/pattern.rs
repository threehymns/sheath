//! The patterns a rule's matchers name: glob text, whole paths with `~`, and how the config
//! writes a string back out.
//!
//! A matcher pattern is compiled once, at parse, into tokens ([`CompiledGlob`]), so matching
//! a row never re-reads the pattern. Matching itself is a dynamic-programming pass over the
//! token and text positions — `O(tokens × text)` worst case, with no backtracking — where the
//! old matcher recursed on every way a `*` could split the text and re-scanned the text for a
//! separator at every split point, so a multi-star pattern against a long non-matching name
//! (or path) cost combinatorial time on the thread applying the rules.

use std::path::Path;

pub fn quote(text: &str) -> String {
    kdl::KdlValue::String(text.to_owned()).to_string()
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
}

impl CompiledGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        Self {
            source: pattern.to_owned(),
            tokens: tokens(pattern.as_bytes()),
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn matches(&self, text: &[u8]) -> bool {
        let len = text.len();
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
        let home = crate::app::home_dir();
        Self::compile_with_home(pattern, home.as_deref())
    }

    /// Compile against an already-resolved home folder, so a document with many `~/`
    /// matchers pays the home lookup once, not per pattern.
    pub(crate) fn compile_with_home(pattern: &str, home: Option<&Path>) -> Self {
        let expanded = expand_home(pattern, home).replace('\\', "/");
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

pub fn expand_home(pattern: &str, home: Option<&Path>) -> String {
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
