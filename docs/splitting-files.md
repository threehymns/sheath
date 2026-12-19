# Splitting a file that outgrew the limit

`.githooks/pre-commit` blocks a commit that stages a file over 5,000 tokens
(bytes ÷ 4). `max_tokens` in the hook is the limit, and it measures the staged
blob, so stage the split result before you commit again.

- **Hand-written** — source, tests, or a page with behaviour: split it.
- **Generated, vendored, or a fixture nobody hand-writes** — add a narrow glob
  to `skip_globs` in `.githooks/pre-commit`, such as `'tests/fixtures/*.json'`.
- **A mechanical commit that cannot be split** — bypass once with
  `git commit --no-verify`, then split it in the next commit.

## Split around responsibilities

Give each module one job and a small interface that hides the work behind it.
Callers and tests should use that interface, not reach past it to the
implementation. Put the seam where callers already cross; keep existing imports
working with re-exports while callers move over.

Avoid pass-through modules: if deleting a module would make no complexity
reappear, it hides nothing. Move behaviour with its tests, and move code
instead of copying it.

Move one responsibility at a time. Run `cargo check` and the tests for each
crate you touch after each move.

Tests split the same way: group them by behaviour, test through the same
interface as callers, and keep the existing test names.
