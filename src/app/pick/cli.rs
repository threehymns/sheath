//! The `--pick` command line: the flags it reads, the filter spec, and the two helpers the
//! answer reads from a name, its glob and the extension a save adds.

use super::{Choice, Filter, Mode, Request};
use std::path::PathBuf;

/// Parses the command line. `Ok(None)` means no picker was asked for.
///
/// Each option is read together with its value in one pass, so a name or title that looks like a
/// picker flag is that option's value and does not change the mode.
pub fn parse(args: &[String]) -> Result<Option<Request>, String> {
    let mut requested = false;
    let mut request = Request {
        mode: Mode::Open,
        multiple: false,
        modal: true,
        print0: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
        choices: Vec::new(),
    };
    // The first picker option seen before `--pick` was ever asked for: it is an orphan only
    // if no `--pick` turns up later, but it is the one to name when none does.
    let mut orphan: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].clone();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag.to_owned(), Some(value.to_owned())),
            None => (arg.clone(), None),
        };
        if !requested && orphan.is_none() && super::args::picker_option(&flag) {
            orphan = Some(flag.clone());
        }
        match flag.as_str() {
            "--pick" => {
                requested = true;
                if let Some(value) = inline {
                    request.mode = Mode::parse(&value)
                        .ok_or_else(|| format!("--pick={value} is not open, save or folder"))?;
                }
            }
            "--multiple" => {
                no_value(flag.as_str(), inline.as_deref())?;
                request.multiple = true;
            }
            // The portal's `modal=false`: the dialog keeps the window that asked as its parent
            // but stops taking that window's input.
            "--non-modal" => {
                no_value(flag.as_str(), inline.as_deref())?;
                request.modal = false;
            }
            "--print0" => {
                no_value(flag.as_str(), inline.as_deref())?;
                request.print0 = true;
            }
            // A plain name is the text it spells, so it takes over from bytes an earlier
            // `--name-encoded` left: the last name option on the line is the name.
            "--name" => {
                request.name = value(flag.as_str(), inline, args, &mut index)?;
                request.name_bytes = None;
            }
            // The portal's form of a name that is not UTF-8: the bytes come back here, and the
            // field shows their lossy reading. Only Unix has bytes to keep; another target
            // reads the name the way `--name` does.
            "--name-encoded" => {
                let name = decode_path(&value(flag.as_str(), inline, args, &mut index)?);
                request.name = name.to_string_lossy().into_owned();
                request.name_bytes = Some(name);
            }
            // `--in`, not `--start`: Rune reads `--start SECONDS` for its own frame dumps, and
            // would try to read the folder as a number before this parser ever sees it.
            "--in" => {
                let path = value(flag.as_str(), inline, args, &mut index)?;
                request.start = Some(crate::app::paths::absolute(expand(&path)));
            }
            // The portal's own forms: a folder that is not UTF-8, and a filter whose label or
            // globs hold the separators `--in` and `--filter` divide on.
            "--in-encoded" => {
                let path = value(flag.as_str(), inline, args, &mut index)?;
                request.start = Some(crate::app::paths::absolute(decode_path(&path)));
            }
            "--filter" => {
                let spec = value(flag.as_str(), inline, args, &mut index)?;
                request.filters.push(parse_filter(&spec));
            }
            "--filter-encoded" => {
                let spec = value(flag.as_str(), inline, args, &mut index)?;
                request.filters.push(parse_filter_encoded(&spec));
            }
            "--choice-encoded" => {
                let spec = value(flag.as_str(), inline, args, &mut index)?;
                request.choices.push(parse_choice_encoded(&spec)?);
            }
            // The portal's filter answer: start on this filter, and write the filter the user
            // settles on to this file. Neither is an end-user option.
            "--filter-current" => {
                let value = value(flag.as_str(), inline, args, &mut index)?;
                request.filter_current = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--filter-current needs a number, not {value}"))?,
                );
            }
            "--filter-out" => {
                request.filter_out = Some(PathBuf::from(value(
                    flag.as_str(),
                    inline,
                    args,
                    &mut index,
                )?));
            }
            // The portal's form of the report file when its path is not UTF-8: the bytes
            // come back here, where the answer writes the report (`finish_pick`).
            "--filter-out-encoded" => {
                let path = value(flag.as_str(), inline, args, &mut index)?;
                request.filter_out = Some(decode_path(&path));
            }
            "--accept-label" => {
                request.accept_label = named(value(flag.as_str(), inline, args, &mut index)?)
                    .map(|label| without_mnemonic(&label))
                    .filter(|label| !label.trim().is_empty())
            }
            "--title" => request.title = named(value(flag.as_str(), inline, args, &mut index)?),
            "--parent-window" => {
                request.parent_window = named(value(flag.as_str(), inline, args, &mut index)?)
            }
            // Before the picker flag the arguments are an ordinary command line, which this mode
            // does not read; after it they are picker arguments or a mistake. Values that look
            // like flags were consumed with the option that named them.
            _ if requested => return Err(format!("{arg} is not a picker option")),
            _ => {}
        }
        index += 1;
    }
    // Picker options with no `--pick` anywhere on the line opened no dialog: refuse them
    // rather than dropping them and opening the browser as though nothing was asked.
    if !requested && let Some(flag) = orphan {
        return Err(format!("{flag} is a picker option and needs --pick"));
    }
    Ok(requested.then_some(request))
}

/// A switch takes no value: `--multiple=false` would otherwise switch on what it spells off.
fn no_value(flag: &str, inline: Option<&str>) -> Result<(), String> {
    match inline {
        Some(_) => Err(format!("{flag} takes no value")),
        None => Ok(()),
    }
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
    Filter::new(
        if label.is_empty() {
            "Files".to_owned()
        } else {
            label
        },
        globs
            .split(',')
            .map(str::trim)
            .filter(|glob| !glob.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// An encoded filter. Each field decodes on its own, so a literal colon or comma inside a label
/// or a glob does not divide the fields as the separators do. A space the encoder sent is part
/// of its field: it is the plain `--filter` syntax that trims.
fn parse_filter_encoded(spec: &str) -> Filter {
    let (label, globs) = match spec.split_once(':') {
        Some((label, globs)) => (decode_text(label), globs),
        None => (String::new(), spec),
    };
    Filter::new(
        if label.is_empty() {
            "Files".to_owned()
        } else {
            label
        },
        globs
            .split(',')
            .map(decode_text)
            .filter(|glob| !glob.is_empty())
            .collect(),
    )
}

/// An encoded choice: `ID:LABEL:SELECTED`, then one `VALUE-ID:VALUE-LABEL` pair per combo value.
/// Every field is `%XX`-encoded, so a label's colon or a value's comma stays part of its field;
/// no pairs at all is the protocol's boolean check button.
fn parse_choice_encoded(spec: &str) -> Result<Choice, String> {
    let mut fields = spec.split(',');
    let head = fields.next().unwrap_or_default();
    let mut parts = head.split(':');
    let id = decode_text(parts.next().unwrap_or_default());
    let label = parts
        .next()
        .map(decode_text)
        .ok_or_else(|| format!("--choice-encoded needs an id, a label and a start: {spec}"))?;
    let selected = parts.next().map(decode_text).unwrap_or_default();
    if id.is_empty() {
        return Err(format!("--choice-encoded names no choice id: {spec}"));
    }
    let mut values = Vec::new();
    for pair in fields {
        let (value_id, value_label) = pair
            .split_once(':')
            .ok_or_else(|| format!("--choice-encoded needs a value id and label: {pair}"))?;
        values.push((decode_text(value_id), decode_text(value_label)));
    }
    Ok(Choice {
        label: if label.is_empty() { id.clone() } else { label },
        id,
        values,
        selected,
    })
}

/// A named flag's value, or nothing when it is blank: spaces are no title and no handle.
fn named(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// A portal accept label without its mnemonic marks: the character after `_` is kept and the
/// mark is not, while `__` is one literal underscore. Rune draws no underline, so keeping the
/// mark would show `_Open` where the frontend asked for “Open”.
fn without_mnemonic(label: &str) -> String {
    let mut plain = String::with_capacity(label.len());
    let mut characters = label.chars();
    while let Some(character) = characters.next() {
        if character != '_' {
            plain.push(character);
        } else if let Some(next) = characters.next() {
            plain.push(next);
        }
    }
    plain
}

/// Percent-encoded text, as `--filter-encoded` carries it.
fn decode_text(text: &str) -> String {
    String::from_utf8_lossy(&decode_bytes(text)).into_owned()
}

/// Percent-encoded bytes, as `--in-encoded` carries them: a folder need not be UTF-8.
fn decode_path(text: &str) -> PathBuf {
    let bytes = decode_bytes(text);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// The bytes a `%XX` field carries; anything that is not an escape is itself.
fn decode_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    decoded
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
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
}

impl CompiledGlob {
    pub(crate) fn compile(pattern: &str) -> Self {
        let tokens = tokens(pattern);
        let ascii = tokens.iter().all(Token::is_ascii);
        Self { tokens, ascii }
    }

    pub(crate) fn is_ascii(&self) -> bool {
        self.ascii
    }

    /// Whether `name` matches, ignoring case.
    pub(crate) fn matches(&self, name: &str) -> bool {
        if self.ascii && name.is_ascii() {
            let bytes = name.as_bytes();
            scan(&self.tokens, bytes.len(), |n| {
                bytes[n].to_ascii_lowercase() as char
            })
        } else {
            let lowered: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
            self.matches_lowered(&lowered)
        }
    }

    /// Whether the already-lowered `name` matches: the fallback for a non-ASCII name or glob,
    /// where lowering can expand (one char to several), so the lowered chars are the units.
    pub(crate) fn matches_lowered(&self, name: &[char]) -> bool {
        scan(&self.tokens, name.len(), |n| name[n])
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

/// The name to save, with a trailing separator dropped and the filter's extension added when the
/// typed name has none. Only spaces are how the field says it holds no name: any other text is
/// the name itself, spaces and all, because a file name may begin or end with one. The picker
/// never creates the file: this is only what the request answers with.
pub fn save_name(typed: &str, filter: Option<&Filter>) -> String {
    let typed = typed.trim_end_matches(separators());
    if typed.trim().is_empty() {
        return String::new();
    }
    let bare = typed.rsplit(separators()).next().unwrap_or(typed);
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

/// The host's path separators: on Unix a backslash is an ordinary filename character, and only
/// there is it also a separator.
fn separators() -> &'static [char] {
    if cfg!(windows) { &['/', '\\'] } else { &['/'] }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_plain_name_takes_over_from_encoded_bytes() {
        let request = parse(&[
            "--pick=save".to_owned(),
            "--name-encoded".to_owned(),
            "caf%C3%A9.txt".to_owned(),
            "--name".to_owned(),
            "report.txt".to_owned(),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(request.name, "report.txt");
        assert!(
            request.name_bytes.is_none(),
            "the plain name is the one the field and the answer spell"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_filter_out_encoded_report_path_keeps_its_bytes() {
        use std::os::unix::ffi::OsStrExt;

        let request = parse(&[
            "--pick".to_owned(),
            "--filter-out-encoded".to_owned(),
            "/tmp/rep%FFort".to_owned(),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            request.filter_out,
            Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
                b"/tmp/rep\xffort"
            ))),
            "the report file is the exact path the portal named"
        );
    }

    #[test]
    fn encoded_only_requests_keep_their_bytes() {
        let request = parse(&[
            "--pick=save".to_owned(),
            "--name-encoded".to_owned(),
            "report.txt".to_owned(),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(request.name, "report.txt");
        assert!(request.name_bytes.is_some());
    }
}
