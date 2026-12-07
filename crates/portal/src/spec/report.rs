//! The private report a picker leaves behind: the filter the dialog settled on and the
//! value every choice was left holding.

use super::args::decode_field;

/// The picks a finished picker reported over the private report file: the filter index it
/// settled on, and the value it left each choice holding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The index in the request's filters the dialog closed on.
    pub filter: Option<usize>,
    /// The choices' answers, as the ids and values the results carry.
    pub choices: Vec<(String, String)>,
}

/// Reads the report a picker wrote: one `filter` line carrying the index it settled on, then a
/// `choice` line per choice carrying its id and value as `%XX`-encoded fields. A report that is
/// just an index, as a picker that only answered filters writes, is that index.
pub fn report(text: &str) -> Report {
    let mut report = Report::default();
    for line in text.lines() {
        if let Some(index) = line.strip_prefix("filter ") {
            report.filter = index.trim().parse().ok();
        } else if let Some(rest) = line.strip_prefix("choice ") {
            let Some((id, value)) = rest.split_once('\t') else {
                continue;
            };
            report.choices.push((decode_field(id), decode_field(value)));
        } else if let Ok(index) = line.trim().parse() {
            report.filter = Some(index);
        }
    }
    report
}
