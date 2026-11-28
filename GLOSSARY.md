# Sheath

The language of the file browser: what a window shows, what a search displaces, and what a choice selects.

## Language

**Entry**:
One row of a folder, an archive, or a search result: a name, a path, and the metadata a row paints.
_Avoid_: File, item, node

**Listing**:
The rows a location shows, in the order the window shows them, the selection, the focused row and the anchor, including the folder rows a recursive search has parked.
_Avoid_: View, model, result set

**Shown rows**:
The rows a Listing hands to the window, in view order. Every row index a painter uses is a shown-row index.
_Avoid_: Visible rows, display rows

**Parked rows**:
The folder's own rows while a recursive search shows matches from below it. Clearing the query restores them.
_Avoid_: Cached rows, backup, original rows

**Recursive search**:
A search that matches names in the folder on screen and every folder below it. Its matches replace the folder's rows while the query is non-empty.
_Avoid_: Filter, global search

**Selection**:
The set of shown rows the window has chosen. It can differ from the focused row.
_Avoid_: Highlight, marks

**Focus**:
The one row whose details and preview the inspector shows.
_Avoid_: Current row, cursor, active row

**Anchor**:
The row a range selection starts from.
_Avoid_: Origin, base, start
