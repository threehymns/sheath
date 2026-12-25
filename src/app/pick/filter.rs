//! One entry of the filter dropdown: a label and the globs it accepts.

use super::glob;

/// One entry of the filter dropdown: a label and the name globs it accepts.
#[derive(Clone, Debug)]
pub struct Filter {
    pub label: String,
    pub globs: Vec<String>,
    /// Each glob compiled once, parallel to `globs`: matching a name must not re-tokenise the
    /// patterns for every row of every view build.
    pub(crate) compiled: Vec<glob::CompiledGlob>,
}

impl Filter {
    /// A filter from its label and globs, compiling each glob for matching.
    pub fn new(label: impl Into<String>, globs: Vec<String>) -> Self {
        let compiled = globs
            .iter()
            .map(|pattern| glob::CompiledGlob::compile(pattern))
            .collect();
        Self {
            label: label.into(),
            globs,
            compiled,
        }
    }

    /// Whether a name passes any of this filter's globs, ignoring case. An empty glob list
    /// accepts everything, as it always has. `globs` is public, so a caller that changes how
    /// many globs it holds (which desyncs `compiled`) falls back to the strings as written.
    pub(crate) fn matches_name(&self, name: &str) -> bool {
        if self.globs.is_empty() {
            return true;
        }
        if self.compiled.len() != self.globs.len() {
            return self
                .globs
                .iter()
                .any(|glob| super::glob_matches(glob, name));
        }
        if name.is_ascii() {
            // An ASCII-compiled glob matches byte-wise with no allocation. A non-ASCII glob
            // against an ASCII name goes through the string matcher, which lowers by char.
            self.compiled
                .iter()
                .zip(&self.globs)
                .any(|(glob, pattern)| {
                    if glob.is_ascii() {
                        glob.matches(name)
                    } else {
                        super::glob_matches(pattern, name)
                    }
                })
        } else {
            // Lower the name once for every glob, not once per glob: lowering can expand a
            // char, and a non-ASCII char can lower to ASCII, so no glob is skipped here.
            let lowered: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
            self.compiled
                .iter()
                .any(|glob| glob.matches_lowered(&lowered))
        }
    }
}
