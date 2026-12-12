//! The patterns a rule's matchers name: glob text, whole paths with `~`, and how the config
//! writes a string back out.

use std::borrow::Cow;

pub fn quote(text: &str) -> String {
    kdl::KdlValue::String(text.to_owned()).to_string()
}

pub fn glob(pattern: &str, text: &str) -> bool {
    glob_bytes(pattern.as_bytes(), text.as_bytes(), true)
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

// A `**` standing as a whole component crosses any number of segments. Any other run of `*` is
// a plain `*`, as gitignore reads it.
fn glob_bytes(pattern: &[u8], text: &[u8], at_boundary: bool) -> bool {
    let Some(&first) = pattern.first() else {
        return text.is_empty();
    };
    match first {
        b'*' => {
            let run = pattern.iter().take_while(|&&byte| byte == b'*').count();
            let rest = &pattern[run..];
            let whole = at_boundary && run == 2 && rest.first().is_none_or(|&b| is_separator(b));
            if whole {
                if rest.first().is_some_and(|&b| is_separator(b))
                    && glob_bytes(&rest[1..], text, true)
                {
                    return true;
                }
                if rest.is_empty() {
                    return true;
                }
                return (0..=text.len()).any(|at| glob_bytes(rest, &text[at..], false));
            }
            if rest.is_empty() {
                return !text.iter().any(|&byte| is_separator(byte));
            }
            for at in 0..=text.len() {
                if text[..at].iter().any(|&byte| is_separator(byte)) {
                    break;
                }
                if glob_bytes(rest, &text[at..], false) {
                    return true;
                }
            }
            false
        }
        b'?' => {
            !text.is_empty()
                && !is_separator(text[0])
                && glob_bytes(&pattern[1..], &text[1..], false)
        }
        separator if is_separator(separator) => {
            // Either separator in the text answers either in the pattern, as both separate
            // segments everywhere else in the glob: no `\` to `/` rewrite is needed first.
            text.first().is_some_and(|b| is_separator(*b))
                && glob_bytes(&pattern[1..], &text[1..], true)
        }
        literal => {
            !text.is_empty() && text[0] == literal && glob_bytes(&pattern[1..], &text[1..], false)
        }
    }
}

/// A path pattern expanded once, when its rule was parsed, so matching a row allocates
/// nothing and stats nothing. The matcher's own `path` string stays beside it for `to_kdl`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedPath {
    pattern: String,
}

impl PreparedPath {
    pub fn matches(&self, path: &str) -> bool {
        match_expanded(&self.pattern, path)
    }
}

pub fn prepare_path(pattern: &str) -> PreparedPath {
    PreparedPath {
        pattern: expand_home(pattern).into_owned(),
    }
}

pub fn path_match(pattern: &str, path: &str) -> bool {
    match expand_home(pattern) {
        Cow::Borrowed(expanded) => match_expanded(expanded, path),
        Cow::Owned(expanded) => match_expanded(&expanded, path),
    }
}

fn match_expanded(pattern: &str, path: &str) -> bool {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let target = if trimmed.is_empty() { "/" } else { trimmed };
    let Some(base) = tree_base(pattern) else {
        return glob(pattern, target);
    };
    if literal_base(base) {
        return literal_tree_matches(base, target);
    }
    glob(pattern, target) || glob(base, target)
}

/// The base of a trailing `/**` (written with either separator), if the pattern ends in one.
fn tree_base(pattern: &str) -> Option<&str> {
    pattern
        .strip_suffix("/**")
        .or_else(|| pattern.strip_suffix("\\**"))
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
