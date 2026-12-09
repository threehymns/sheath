#!/usr/bin/env bash
#
# Static probe for the completion eval. Nothing here links, so it runs on a machine without
# libxkbcommon. `cargo check` still runs the terminal crate's build script, which needs Zig 0.17
# on PATH or in $ZIG, exactly as any check of this repository does.
#
#   eval/spec/probe.sh <ref>
#
# <ref> is a run's branch or commit: `eval/full-text`, a run branch, a sha. It gates the run and
# prints evidence; the 10 points come from the judge.

set -uo pipefail

base=34f14ca13f354a9c4cd70d076528a1ff0fce8948
ref=${1:?usage: eval/spec/probe.sh <ref>}

repo=$(git rev-parse --show-toplevel) || exit 2
cd "$repo" || exit 2
git rev-parse --verify --quiet "$ref^{commit}" >/dev/null || {
  printf 'probe: no such ref: %s\n' "$ref" >&2
  exit 2
}

wt=".runs/probe-$(printf '%s' "$ref" | tr '/.' '--')"
rm -rf "$wt"
# A previous run leaves the worktree registered after its directory is gone.
git worktree prune >/dev/null 2>&1
if ! git worktree add --detach "$wt" "$ref" >/dev/null 2>&1; then
  printf 'probe: could not check out %s at %s\n' "$ref" "$wt" >&2
  exit 2
fi

fail=0
gate() {
  printf 'GATE  %-4s %s\n' "$1" "$2"
  [ "$1" = pass ] || fail=1
}

log="$wt/.probe-cargo-check.log"
if ( cd "$wt" && cargo check --all-targets ) >"$log" 2>&1; then
  gate pass "cargo check --all-targets"
else
  gate fail "cargo check --all-targets; see $log"
fi

if ( cd "$wt" && cargo fmt --all -- --check ) >"$wt/.probe-fmt.log" 2>&1; then
  gate pass "cargo fmt --all -- --check"
else
  gate fail "cargo fmt --all -- --check; see $wt/.probe-fmt.log"
fi

if git -C "$wt" diff --quiet "$base" -- Cargo.toml Cargo.lock ':(glob)crates/*/Cargo.toml'; then
  gate pass "no manifest changed"
else
  gate fail "a manifest changed"
fi

if git -C "$wt" diff "$base" -- src crates | grep -qE '^-\s*#\[test\]'; then
  gate fail "a test was deleted"
else
  gate pass "no test deleted"
fi

printf '\nEVIDENCE (not scored; a static check cannot prove behaviour)\n'
if git -C "$wt" grep -q 'complete = pick.suggestion_moved' -- src/app/pick/keys.rs 2>/dev/null; then
  printf '  - the Enter arm that swallows a row-less Return is still in keys.rs\n'
else
  printf '  - the Enter arm that swallows a row-less Return is gone from keys.rs\n'
fi
if git -C "$wt" grep -qE 'stop_suggesting|close_pick_suggestions' -- src/app/pick/answer.rs 2>/dev/null; then
  printf '  - the answer path closes the completion panel\n'
else
  printf '  - the answer path does not close the completion panel\n'
fi
printf '  - order keys in suggest.rs:\n'
git -C "$wt" grep -nE 'sort_by|sort\(' -- src/app/pick/suggest.rs 2>/dev/null | sed 's/^/      /'
printf '  - two-list exact/folded split still present: %s\n' \
  "$(git -C "$wt" grep -qE 'folded\.push|exact\.extend\(folded\)' -- src/app/pick/suggest.rs 2>/dev/null && printf yes || printf no)"
printf '  - new tests under src/tests: %s\n' \
  "$(git -C "$wt" diff "$base" -- src/tests | grep -cE '^\+\s*#\[test\]')"
printf '  - files changed: %s\n' "$(git -C "$wt" diff --name-only "$base" | wc -l | tr -d ' ')"
printf '\nGATES %s\n' "$([ "$fail" -eq 0 ] && printf pass || printf fail)"
printf 'worktree: %s\n' "$wt"
exit "$fail"
