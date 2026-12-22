//! A filter's globs, compiled once: the tokens, the matcher, and the `glob_matches` helper.

/// One piece of a filter's glob: a literal character, `?`, `*`, or a bracket class.
#[derive(Clone, Debug)]
enum Token {
    Char(char),
    Any,
    Star,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl Token {
    fn matches(&self, character: char) -> bool {
        match self {
            Token::Char(wanted) => *wanted == character,
            Token::Any => true,
            Token::Star => false,
            Token::Class { negated, ranges } => {
                let inside = ranges
                    .iter()
                    .any(|(low, high)| (*low..=*high).contains(&character));
                inside != *negated
            }
        }
    }

    fn is_ascii(&self) -> bool {
        match self {
            Token::Char(character) => character.is_ascii(),
            Token::Any | Token::Star => true,
            Token::Class { ranges, .. } => ranges
                .iter()
                .all(|(low, high)| low.is_ascii() && high.is_ascii()),
        }
    }
}

/// A glob compiled once: its lowercased tokens, ready to match any number of names. Compiling
/// at parse keeps a view build from re-tokenising (and re-lowering the pattern and the name)
/// for every row and every glob.
#[derive(Clone, Debug)]
pub(crate) struct CompiledGlob {
    tokens: Vec<Token>,
    /// Every literal and class bound is ASCII, so an ASCII name can be matched byte-wise:
    /// ASCII lowercasing is one byte to one byte, which is the same sequence the fallback's
    /// `char::to_lowercase` produces for ASCII, so the two paths cannot disagree there.
    ascii: bool,
    /// The literal characters before the first wildcard, lowercased like the tokens.
    prefix: String,
    /// The literal characters after the last wildcard, lowercased like the tokens.
    suffix: String,
}

impl CompiledGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        let tokens = tokens(pattern);
        let ascii = tokens.iter().all(Token::is_ascii);
        let mut prefix = String::new();
        let mut start = 0;
        while let Some(Token::Char(character)) = tokens.get(start) {
            prefix.push(*character);
            start += 1;
        }
        let mut suffix: Vec<char> = Vec::new();
        let mut end = tokens.len();
        while end > start {
            match tokens[end - 1] {
                Token::Char(character) => {
                    suffix.push(character);
                    end -= 1;
                }
                _ => break,
            }
        }
        suffix.reverse();
        Self {
            tokens,
            ascii,
            prefix,
            suffix: suffix.into_iter().collect(),
        }
    }

    /// Whether an ASCII name can match at all, by its ends alone. The common `*.ext`
    /// filter rejects almost every row on one case-folded byte compare before `scan`.
    #[inline]
    fn ends_match_ascii(&self, bytes: &[u8]) -> bool {
        if bytes.len() < self.prefix.len() + self.suffix.len() {
            return false;
        }
        bytes[..self.prefix.len()].eq_ignore_ascii_case(self.prefix.as_bytes())
            && bytes[bytes.len() - self.suffix.len()..].eq_ignore_ascii_case(self.suffix.as_bytes())
    }

    /// The same end check over lowered characters, for a non-ASCII name or glob.
    #[inline]
    fn ends_match_lowered(&self, name: &[char]) -> bool {
        let prefix_len = self.prefix.chars().count();
        let suffix_len = self.suffix.chars().count();
        if name.len() < prefix_len + suffix_len {
            return false;
        }
        name[..prefix_len].iter().copied().eq(self.prefix.chars())
            && name[name.len() - suffix_len..]
                .iter()
                .copied()
                .eq(self.suffix.chars())
    }

    pub(crate) fn is_ascii(&self) -> bool {
        self.ascii
    }

    /// Whether `name` matches, ignoring case.
    #[inline]
    pub(crate) fn matches(&self, name: &str) -> bool {
        if self.ascii && name.is_ascii() {
            let bytes = name.as_bytes();
            self.ends_match_ascii(bytes)
                && scan(&self.tokens, bytes.len(), |n| {
                    bytes[n].to_ascii_lowercase() as char
                })
        } else {
            let lowered: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
            self.matches_lowered(&lowered)
        }
    }

    /// Whether the already-lowered `name` matches: the fallback for a non-ASCII name or glob,
    /// where lowering can expand (one char to several), so the lowered chars are the units.
    #[inline]
    pub(crate) fn matches_lowered(&self, name: &[char]) -> bool {
        self.ends_match_lowered(name) && scan(&self.tokens, name.len(), |n| name[n])
    }
}

/// The glob walk over `name_len` units read through `char_at`: greedy `*` with one remembered
/// retry point, then any trailing stars must close the pattern.
fn scan(tokens: &[Token], name_len: usize, char_at: impl Fn(usize) -> char) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name_len {
        if p < tokens.len() && tokens[p].matches(char_at(n)) {
            p += 1;
            n += 1;
        } else if p < tokens.len() && matches!(tokens[p], Token::Star) {
            star = Some((p + 1, n));
            p += 1;
        } else if let Some((after, from)) = star {
            p = after;
            n = from + 1;
            star = Some((after, from + 1));
        } else {
            return false;
        }
    }
    while p < tokens.len() && matches!(tokens[p], Token::Star) {
        p += 1;
    }
    p == tokens.len()
}

/// Whether a name matches a filter's glob, ignoring case. `*` is any run of characters, `?` is
/// one, and `[abc]`, `[a-z]` and `[!abc]` are the bracket classes the FileChooser contract
/// allows its filters to use.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    CompiledGlob::compile(pattern).matches(name)
}

fn tokens(pattern: &str) -> Vec<Token> {
    let characters: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        match characters[index] {
            '*' => {
                tokens.push(Token::Star);
                index += 1;
            }
            '?' => {
                tokens.push(Token::Any);
                index += 1;
            }
            '[' => match class_end(&characters, index) {
                Some(end) => {
                    tokens.push(class(&characters[index + 1..end]));
                    index = end + 1;
                }
                None => {
                    tokens.push(Token::Char('['));
                    index += 1;
                }
            },
            character => {
                tokens.push(Token::Char(character));
                index += 1;
            }
        }
    }
    tokens
}

/// The `]` that closes a class opened at `open`. A `]` first in the class is a member, as in the
/// shell, so it does not close one.
fn class_end(characters: &[char], open: usize) -> Option<usize> {
    let mut index = open + 1;
    if matches!(characters.get(index), Some('!' | '^')) {
        index += 1;
    }
    if characters.get(index) == Some(&']') {
        index += 1;
    }
    while index < characters.len() {
        if characters[index] == ']' {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn class(members: &[char]) -> Token {
    let (negated, members) = match members.first() {
        Some('!' | '^') => (true, &members[1..]),
        _ => (false, members),
    };
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < members.len() {
        if index + 2 < members.len() && members[index + 1] == '-' {
            ranges.push((members[index], members[index + 2]));
            index += 3;
        } else {
            ranges.push((members[index], members[index]));
            index += 1;
        }
    }
    Token::Class { negated, ranges }
}
