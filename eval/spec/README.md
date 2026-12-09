# Grading one branch

Base commit: `34f14ca13f354a9c4cd70d076528a1ff0fce8948`. It does not move.

Branches: `eval/full-text` (A), `eval/domain-text` (B), `eval/minimal-text` (C). `eval/spec` holds
this material and is never given to a run.

## 1. Run

For each of the nine runs: open a new thread, check out that run's branch in a fresh copy, and
give the agent exactly the text in `task.md`, with nothing added. Three runs per condition.

## 2. Collect

When a run finishes, commit its work on its branch (or note the sha). Keep its diff and its list
of files opened. That list is the audit: what the agent read, not what was in its prompt.

    git diff 34f14ca13f354a9c4cd70d076528a1ff0fce8948..<run-ref> > runs/<run-id>.patch

## 3. Probe

    eval/spec/probe.sh <run-ref>

It prints four gate lines and four evidence lines. Any failed gate scores the run 0. The
evidence lines are for the record, not the score.

Zig 0.17 must be on `PATH` or in `$ZIG`, because `cargo check` builds the terminal crate. Nothing
links, so no `libxkbcommon` is needed.

## 4. Blind and judge

Copy each patch to an opaque name (`p1.patch`, `p2.patch`, …) and drop the run id while you
grade. Give a separate judge model `rubric.md` and one patch. It does not see the branch, the
commit, the condition or your notes. Score 0-10.

## 5. Record

Write one line per run to `scores.txt`:

    p1 A pass 7
    p2 B pass 6

Then apply `preregistration.md`: median per condition, R1 (keep A's extra text only if its
median beats C's by 2 of 10), and R2 for any file no run opened.
