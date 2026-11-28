# 0001. The Listing owns the parked folder rows

- Status: accepted
- Date: 2026-11-28

A recursive search replaces the folder's rows with matches from the folder and below it. Keeping the displaced rows (`parked`) beside the Listing let `browse` coordinate the swap, and a scan landing mid-search dropped its fresh rows and left a stale copy to restore when the query cleared. We decided the Listing owns the parked rows, the shown rows, the view order, the selection, the focused row, the anchor, the truncation flag and the row version; `Finder` stays the search collaborator and hands over the matches it found, which the Listing receives only when a recursive search is showing. A separate Search module owning `parked` would put a coordinator back in `browse` on every keystroke and split the selection-pruning invariant, and nothing varies at a finder/listing seam — matches and folder rows are both `Vec<Entry>`. The real search seam stays inside `Finder`, where fff and the web walk are the two implementations.

## Consequences

- Listing's write interface takes policy as data (`&Rules`, `show_hidden`) rather than a closure over the app, and it hands out no `&mut` rows or order.
- Selection range, toggle, invert and focus/anchor semantics live behind the Listing interface; the app reconciles preview and folder size from the focused id after a mutation.
- `adopt` preserves focus, anchor and selection by id where the rows still exist, and prunes the ids that vanished. Entering a different location calls `reset`, which drops the parked rows and the selection; `adopt` refreshes the current scope only.
- The read error stays with the app or the location source; the Listing adopts rows only.
- Selection is pruned to the shown rows: matches below the folder drop out when the query clears, while a row that is also in the folder keeps its selection.
- A reload during a recursive search re-reads the folder; the Listing adopts the fresh rows into the parked set, and the matches rerun when the finder's index lands.
- Sort stays a preference outside the Listing; the Listing reorders its shown rows when the app passes the resolved sort.
- Whether a location can search below is the location source's question, not the Listing's.
