use super::helpers::*;
use std::fs;

fn shown_names(app: &crate::app::App, count: usize) -> Vec<String> {
    (0..count)
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.name.clone())
        .collect()
}

#[test]
fn the_trash_sheet_caches_five_names_and_more_count_across_reloads() {
    let dir = long_folder(8);
    let mut app = app(&dir);
    app.listing.select_all();
    app.begin_trash();
    let first = shown_names(&app, 5);
    let sheet = app.sheet.as_ref().expect("the trash sheet opens");
    assert_eq!(
        sheet.selection_names(&app),
        format!("{}\nand 3 more", first.join("\n")),
        "the first five resolved names and the remainder"
    );

    let removed = app
        .listing
        .row(7)
        .expect("the last row exists")
        .name
        .clone();
    fs::remove_file(dir.path().join(&removed)).unwrap();
    app.refresh();
    app.settle_scan();
    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    let remaining = shown_names(&app, 5);
    assert_eq!(
        sheet.selection_names(&app),
        format!("{}\nand 2 more", remaining.join("\n")),
        "a reload invalidates the cached name list"
    );
}

#[test]
fn a_multi_selection_with_no_remainder_has_no_more_line() {
    let dir = long_folder(5);
    let mut app = app(&dir);
    app.listing.select_all();
    app.begin_delete();
    let sheet = app.sheet.as_ref().expect("the delete sheet opens");
    let names = shown_names(&app, 5);
    assert_eq!(
        sheet.selection_names(&app),
        names.join("\n"),
        "five names need no 'and more' line"
    );
}
