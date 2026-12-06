//! The `--pick` command line: the flags it reads, the filter spec, and the two helpers the
//! answer reads from a name, its glob and the extension a save adds.

use super::{Filter, Mode, Request};
use std::path::PathBuf;

/// Parses the command line. `Ok(None)` means no picker was asked for.
pub fn parse(args: &[String]) -> Result<Option<Request>, String> {
    let mut requested = false;
    let mut mode = Mode::Open;
    for arg in args {
        if arg == "--pick" {
            requested = true;
        } else if let Some(value) = arg.strip_prefix("--pick=") {
            requested = true;
            mode = Mode::parse(value)
                .ok_or_else(|| format!("--pick={value} is not open, save or folder"))?;
        }
    }
    if !requested {
        return Ok(None);
    }
    let mut request = Request {
        mode,
        multiple: false,
        print0: false,
        name: String::new(),
        filters: Vec::new(),
        start: None,
        title: None,
        parent_window: None,
    };
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].clone();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag.to_owned(), Some(value.to_owned())),
            None => (arg.clone(), None),
        };
        match flag.as_str() {
            "--pick" | "--multiple" | "--print0" => {
                if flag == "--multiple" {
                    request.multiple = true;
                }
                if flag == "--print0" {
                    request.print0 = true;
                }
            }
            "--name" => request.name = value(flag.as_str(), inline, args, &mut index)?,
            // `--in`, not `--start`: Rune reads `--start SECONDS` for its own frame dumps, and
            // would try to read the folder as a number before this parser ever sees it.
            "--in" => {
                let path = value(flag.as_str(), inline, args, &mut index)?;
                request.start = Some(expand(&path));
            }
            "--filter" => {
                let spec = value(flag.as_str(), inline, args, &mut index)?;
                request.filters.push(parse_filter(&spec));
            }
            "--title" => request.title = named(value(flag.as_str(), inline, args, &mut index)?),
            "--parent-window" => {
                request.parent_window = named(value(flag.as_str(), inline, args, &mut index)?)
            }
            _ => {
                return Err(format!("{arg} is not a picker option"));
            }
        }
        index += 1;
    }
    Ok(Some(request))
}

/// The value a flag takes, either inline (`--in=/tmp`) or as the next word.
fn value(
    flag: &str,
    inline: Option<String>,
    args: &[String],
    index: &mut usize,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

/// `LABEL:GLOB,GLOB`; without a colon the whole value is globs and the label is `Files`.
fn parse_filter(spec: &str) -> Filter {
    let (label, globs) = match spec.split_once(':') {
        Some((label, globs)) => (label.trim().to_owned(), globs),
        None => (String::new(), spec),
    };
    Filter {
        label: if label.is_empty() {
            "Files".to_owned()
        } else {
            label
        },
        globs: globs
            .split(',')
            .map(str::trim)
            .filter(|glob| !glob.is_empty())
            .map(str::to_owned)
            .collect(),
    }
}

/// A named flag's value, or nothing when it is blank: spaces are no title and no handle.
fn named(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// `~` in a picker argument means the home folder, as it does in the rest of the app.
pub(super) fn expand(raw: &str) -> PathBuf {
    if raw == "~" {
        return crate::app::home_dir().unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return crate::app::home_dir()
            .map(|home| home.join(rest))
            .unwrap_or_else(|| PathBuf::from(raw));
    }
    PathBuf::from(raw)
}

/// Whether a name matches a filter's glob, ignoring case. `*` is any run of characters and `?`
/// is one, the two wildcards portal filters use.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let name: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    let mut mark = 0;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            mark = n;
        } else if let Some(at) = star {
            p = at + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// The name to save, with a trailing separator dropped and the filter's extension added when the
/// typed name has none. The picker never creates the file: this is only what the request answers
/// with.
pub fn save_name(typed: &str, filter: Option<&Filter>) -> String {
    let typed = typed.trim().trim_end_matches(['/', '\\']);
    if typed.is_empty() {
        return String::new();
    }
    let bare = typed.rsplit(['/', '\\']).next().unwrap_or(typed);
    if bare.contains('.') {
        return typed.to_owned();
    }
    match filter
        .and_then(|filter| filter.globs.first())
        .and_then(|glob| {
            let suffix = glob.strip_prefix("*.")?;
            (!suffix.contains(['*', '?', '[', ']'])).then(|| suffix.to_owned())
        }) {
        Some(extension) => format!("{typed}.{extension}"),
        None => typed.to_owned(),
    }
}
