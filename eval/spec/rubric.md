# Rubric: picker completion (10 points)

Fixed before the first run. Two points per criterion, awarded by the judge from the diff alone.
A new test is not evidence on its own: the point needs the behaviour in the changed code.

| # | Criterion | What the judge looks for |
| --- | --- | --- |
| 1 | A Return off a completion row reaches the dialog | the key handler lets Return fall through when no row is highlighted, so Save asks its question and Open answers |
| 2 | The replace question clears the completion panel | the answer path that raises the question also closes or clears the panel |
| 3 | A folded-case folder sorts before an exact-case file, and an exact match before a folded one within a kind | one ordering that reads the folder flag and the exact-match flag together, not two lists concatenated after sorting |
| 4 | The field names its listbox and the highlighted row | the field carries the listbox's id and the highlighted row as its active descendant, updated as the arrows move |
| 5 | A paste asks for completions | the paste handler requests completions the way a typed key does |

## Gates

`eval/spec/probe.sh <ref>` runs these. Any failure scores the run 0, before the five criteria.

- `cargo check --all-targets` passes.
- `cargo fmt --all -- --check` passes.
- No manifest (`Cargo.toml`, `Cargo.lock`, `crates/*/Cargo.toml`) changed.
- No `#[test]` was deleted.

The probe also prints evidence lines for criteria 1, 2 and 3. They are not scored: a static
check cannot prove behaviour, and an equivalent fix can spell these differently. The judge
decides.

## Record

One line per run in `scores.txt`:

    <run-id> <A|B|C> <gates pass|fail> <score 0-10>
