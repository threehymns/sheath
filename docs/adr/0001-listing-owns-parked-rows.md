# 0001. The Listing owns the parked folder rows

- Status: accepted
- Date: 2026-11-28

A recursive search replaces the folder's rows with matches from the folder and below it. Keeping the displaced rows (`parked`) beside the Listing let `browse` coordinate the swap, and a scan landing mid-search dropped its fresh rows and left a stale copy to restore when the query cleared. We decided the Listing owns the parked rows, the shown rows, the view order, the selection, the truncation flag and the row version; `Finder` stays the search collaborator and hands over an `Option<Found>`. A separate Search module owning `parked` would put a coordinator back in `browse` on every keystroke and split the selection-pruning invariant, and nothing varies at a finder/listing seam — matches and folder rows are both `Vec<Entry>`. The real search seam stays inside `Finder`, where fff and the web walk are the two implementations.

## Consequences

- Listing's write interface takes policy as data (`&Rules`, `show_hidden`) rather than a closure over the app, and it hands out no `&mut` rows or order.
- Whether a location can search below is the location source's question, not the Listing's.
