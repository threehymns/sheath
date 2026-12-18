//! The patterns a rule's matchers name: glob text, whole paths with `~`, and how the config
//! writes a string back out.
//!
//! A matcher pattern is compiled once, at parse, into tokens ([`CompiledGlob`]), so matching
//! a row never re-reads the pattern. Matching itself is a dynamic-programming pass over the
//! token and text positions — `O(tokens × text)` worst case, with no backtracking — where the
//! old matcher recursed on every way a `*` could split the text and re-scanned the text for a
//! separator at every split point, so a multi-star pattern against a long non-matching name
//! (or path) cost combinatorial time on the thread applying the rules.
//!
//! A path pattern is prepared as well as compiled: `~` is expanded once, at parse time,
//! against the cached home, so matching a row stats nothing and (for a path with no `\`)
//! allocates no folded copy of the row's path either.

use std::borrow::Cow;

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
/// A trailing `/**` over a literal base needs no second glob at all: it is one
/// separator-aware prefix test, held here as the base text instead of a compiled glob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledPathGlob {
    source: String,
    glob: CompiledGlob,
    base: Option<CompiledGlob>,
    literal_base: Option<String>,
}

impl CompiledPathGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        // `~` expands against the cached home, so the home stat happens here, at parse
        // time, never per row. The `\` fold copies only when a `\` is actually present.
        let expanded = expand_home(pattern);
        let folded: Cow<'_, str> = if expanded.contains('\\') {
            Cow::Owned(expanded.replace('\\', "/"))
        } else {
            expanded
        };
        let (base, literal_base) = match folded.strip_suffix("/**") {
            Some(base) if literal_base(base) => (None, Some(base.to_owned())),
            Some(base) => (Some(CompiledGlob::compile(base)), None),
            None => (None, None),
        };
        Self {
            source: pattern.to_owned(),
            glob: CompiledGlob::compile(&folded),
            base,
            literal_base,
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        if let Some(base) = &self.literal_base {
            let trimmed = path.trim_end_matches(['/', '\\']);
            let target = if trimmed.is_empty() { "/" } else { trimmed };
            return literal_tree_matches(base, target);
        }
        // Folding the row's path copies only when it contains a `\`; the common path is
        // matched as written, trailing separators aside.
        let folded: Cow<'_, str> = if path.contains('\\') {
            Cow::Owned(path.replace('\\', "/"))
        } else {
            Cow::Borrowed(path)
        };
        let trimmed = folded.trim_end_matches('/');
        let target = if trimmed.is_empty() { "/" } else { trimmed };
        let hits = self.glob.matches(target.as_bytes());
        let base_hits = self
            .base
            .as_ref()
            .is_some_and(|base| base.matches(target.as_bytes()));
        hits || base_hits
    }
}

/// A tree base with no glob in it reads as one prefix test: the base itself, or anything
/// below it. A trailing separator or an empty base keeps the two globs, whose edge cases
/// (a doubled slash, a bare `/**`) the prefix test does not reproduce.
fn literal_base(base: &str) -> bool {
    !base.is_empty() && !base.ends_with(['/', '\\']) && !base.contains(['*', '?'])
}

fn literal_tree_matches(base: &str, target: &str) -> bool {
    let (base, target) = (base.as_bytes(), target.as_bytes());
    target.len() >= base.len()
        && base
            .iter()
            .zip(target)
            .all(|(&b, &t)| b == t || (is_separator(b) && is_separator(t)))
        && (target.len() == base.len() || is_separator(target[base.len()]))
}

pub fn path_match(pattern: &str, path: &str) -> bool {
    CompiledPathGlob::compile(pattern).matches(path)
}

/// `~` expands against the cached home (recomputed only when `HOME` changes), so a pattern
/// stat of the home folder happens at parse time, never per row. Without a leading `~` the
/// pattern is borrowed as written.
pub fn expand_home(pattern: &str) -> Cow<'_, str> {
    let Some(rest) = pattern.strip_prefix('~') else {
        return Cow::Borrowed(pattern);
    };
    let Some(home) = crate::app::paths::cached_home_path() else {
        return Cow::Borrowed(pattern);
    };
    Cow::Owned(format!(
        "{}{rest}",
        home.to_string_lossy().trim_end_matches(['/', '\\'])
    ))
}
