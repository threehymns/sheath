/// Whether `name` holds `query`, ignoring case the way `name.to_lowercase().contains(&query)`
/// does (`query` arrives already lowercased, folded once per keystroke by the callers). A plain
/// ASCII name is compared byte by byte: a keystroke runs this on every row, and a lowercased
/// copy of each name costs more than the comparison. Anything else streams the name through
/// `char::to_lowercase`, the same expansion `str::to_lowercase` applies (`İ`
/// included), against the query's chars, so no row pays for a copy; a non-ASCII query
/// never fits a lowercased ASCII name, so those rows answer `false` straight away.
pub(in crate::app) fn contains_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        query.is_empty()
            || name
                .as_bytes()
                .windows(query.len())
                .any(|window| window.eq_ignore_ascii_case(query.as_bytes()))
    } else if name.is_ascii() {
        false
    } else {
        // Advance one lowered stream so nonmatches never rescan the prefix.
        let mut wanted = query.chars();
        let Some(first) = wanted.next() else {
            return true;
        };
        let mut starts = lowered_chars(name);
        while let Some(ch) = starts.next() {
            if ch != first {
                continue;
            }
            let mut rest = starts.clone();
            if wanted.clone().all(|want| rest.next() == Some(want)) {
                return true;
            }
        }
        false
    }
}

/// The same fold, for the start of a name: typeahead matches its first letters against every row.
pub(in crate::app) fn starts_with_folded(name: &str, query: &str) -> bool {
    if name.is_ascii() && query.is_ascii() {
        name.len() >= query.len()
            && name.as_bytes()[..query.len()].eq_ignore_ascii_case(query.as_bytes())
    } else {
        let mut wanted = query.chars();
        lowered_chars(name)
            .zip(&mut wanted)
            .all(|(got, want)| got == want)
            && wanted.next().is_none()
    }
}

/// `name` through `char::to_lowercase` with no copy: `name.to_lowercase()`'s chars.
fn lowered_chars(name: &str) -> impl Iterator<Item = char> + Clone + '_ {
    name.chars().flat_map(char::to_lowercase)
}
