# Pre-registration

Base commit: `34f14ca13f354a9c4cd70d076528a1ff0fce8948`. It does not move.

Written 2026-12-09, before any run. It does not change after the first run.

## Conditions

Same base, same task text, three branches. Only the agent-facing text differs.

| Condition | Branch | What an agent can read |
| --- | --- | --- |
| A | `eval/full-text` | `AGENTS.md` (887 bytes), `GLOSSARY.md`, `docs/` (four files), the six crate READMEs |
| B | `eval/domain-text` | `AGENTS.md` (887 bytes) and `GLOSSARY.md` only; `docs/` is gone and each crate README is a stub |
| C | `eval/minimal-text` | a 221-byte `AGENTS.md` only; no glossary, no `docs/`, crate READMEs are stubs |

`README.md` is identical on all three and is not part of the test: it is the product's front
page, not instructions. The crate READMEs keep a `## Scope` heading on every branch because
`crates/*/tests/scope.rs` reads them with `include_str!`; a missing file would break the build
rather than measure what the agent knows.

One known asymmetry: `AGENTS.md` ends by naming `docs/splitting-files.md`, which B and C do not
carry. That dangling pointer is part of B's and C's text, and the audit records whether any run
followed it.

## Replicates

Three runs per condition, nine in total, one task. Each run is a fresh thread on a fresh copy
of its branch.

## Primary rule (R1)

C ships by default. A's extra text is kept only if

    median(A) - median(C) >= 2.0 points out of 10.

If the gap is smaller, the documents only A reads are deleted from the repository.

## Secondary rule (R2)

A text file is deleted without a score if either holds:

1. The code contradicts it: it states a rule, limit, path or behaviour the code no longer has.
2. No run opened it, in any condition, and nothing else refers to it: no hook, script, test,
   `include_str!` or other doc.

R2 needs the audit. Each run's file list is what the agent actually opened, not what sat in its
prompt.

## Blinding

Grade a patch, not a branch. Copy each run's `git diff` to an opaque name, drop the `scores.txt`
row's branch column while grading, and give the judge `rubric.md` and one patch. No branch
names, commit shas, run notes or condition labels reach the judge.

## Stopping

Nine runs are the budget. A run that does not start scores 0 and is not repeated unless the
harness itself failed.
