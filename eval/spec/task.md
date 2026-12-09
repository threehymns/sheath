Fix five defects in Sheath's picker completion UI.

Sheath is a Rust file manager built on Rune. The picker (`sheath --pick`) draws a name field in
its footer, and that field completes names as you type.

1. Return, when the keyboard is not on a completion row, must reach the dialog: a Save asks its
   replace question and an Open answers, instead of the completion panel swallowing the key.
2. When a Save over an existing file asks its replace question, the completion panel must go
   away. The question's line sits where the panel floats.
3. A folder that matched the typed text only when case is ignored must still sort before a file
   that matched exactly. Among names of the same kind, an exact-case match comes before a
   case-folded one.
4. The field must name the listbox it completes into, and the row the arrows currently
   highlight, so a screen reader can follow it.
5. A paste into the field must ask for completions, as a typed key does.

Keep every existing test. Add tests that prove each change. Keep `cargo fmt` clean. Do not change
what the picker does when the completion panel is closed.
