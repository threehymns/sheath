use crate::app::listing::SelectMode;
use crate::app::{Entry, Listing};
use crate::rules::Rules;

fn rows(names: &[&str]) -> Vec<Entry> {
    names
        .iter()
        .map(|name| Entry::fixture(name, false))
        .collect()
}

fn listing(names: &[&str]) -> Listing {
    let mut listing = Listing::default();
    listing.adopt(rows(names));
    listing
}

fn names(listing: &Listing) -> Vec<&str> {
    (0..listing.len())
        .filter_map(|index| listing.row(index))
        .map(|entry| entry.name.as_str())
        .collect()
}

fn filter(listing: &mut Listing, query: &str, show_hidden: bool) {
    let rules = Rules::default();
    let total = listing.count_unhidden(&rules, show_hidden);
    listing.apply(query, false, total, &rules, show_hidden);
}

#[test]
fn a_name_filter_keeps_matching_rows_and_the_folder_count() {
    let mut listing = listing(&["alpha", "file2.txt", "file10.txt", "notes.md"]);

    filter(&mut listing, "file", false);

    assert_eq!(names(&listing), ["file2.txt", "file10.txt"]);
    assert_eq!(
        listing.total(),
        4,
        "the path bar counts the folder, not the filter"
    );
}

#[test]
fn hidden_rows_obey_the_setting_and_count_with_the_folder() {
    let mut listing = listing(&[".secret", "notes.md"]);

    filter(&mut listing, "", false);
    assert_eq!(names(&listing), ["notes.md"]);
    assert_eq!(listing.total(), 1);

    filter(&mut listing, "", true);
    assert_eq!(names(&listing), [".secret", "notes.md"]);
    assert_eq!(listing.total(), 2);
}

#[test]
fn selected_rows_follow_the_view_order() {
    let mut listing = listing(&["charlie", "alpha", "bravo"]);
    listing.select_only("f:alpha");
    listing.toggle("f:bravo");

    assert_eq!(listing.selected_ids(), ["f:alpha", "f:bravo"]);
    assert_eq!(
        listing
            .selected_rows()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "bravo"]
    );
}

#[test]
fn pruning_drops_a_selection_a_filter_hides() {
    let mut listing = listing(&["alpha", "notes.md"]);
    listing.select_only("f:notes.md");

    filter(&mut listing, "alpha", false);

    assert_eq!(listing.selection_len(), 0);
    assert_eq!(listing.focused(), None);
    filter(&mut listing, "", false);
    assert_eq!(names(&listing), ["alpha", "notes.md"]);
    assert_eq!(
        listing.focused(),
        None,
        "the row that was focused is still gone"
    );
}

#[test]
fn adopt_keeps_the_focus_and_selection_that_still_exist() {
    let mut listing = listing(&["alpha", "bravo", "charlie"]);
    listing.select_only("f:alpha");
    listing.toggle("f:bravo");
    assert_eq!(listing.focused(), Some("f:bravo"));

    listing.adopt(rows(&["charlie", "bravo", "alpha"]));

    assert_eq!(listing.selected_ids(), ["f:bravo", "f:alpha"]);
    assert_eq!(listing.focused(), Some("f:bravo"));

    listing.adopt(rows(&["charlie"]));

    assert_eq!(listing.selection_len(), 0);
    assert_eq!(listing.focused(), None);
}

#[test]
fn extending_selects_the_range_from_the_anchor() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta"]);
    listing.select_only("f:bravo");

    listing.click(2, SelectMode::Extend);

    assert_eq!(listing.selected_ids(), ["f:bravo", "f:charlie"]);
    assert_eq!(listing.focused(), Some("f:charlie"));
}

#[test]
fn removing_the_focused_row_focuses_the_nearest_selected_row() {
    let mut listing = listing(&["alpha", "bravo", "charlie"]);
    listing.select_only("f:alpha");
    listing.toggle("f:bravo");

    listing.click(1, SelectMode::Toggle);

    assert_eq!(listing.selected_ids(), ["f:alpha"]);
    assert_eq!(listing.focused(), Some("f:alpha"));
}

#[test]
fn option_select_everything_and_invert_keep_a_focus_in_the_set() {
    let mut listing = listing(&["alpha", "bravo", "charlie"]);
    listing.select_only("f:alpha");

    listing.select_all();
    assert_eq!(listing.selection_len(), 3);
    assert_eq!(listing.focused(), Some("f:alpha"));

    listing.select_only("f:alpha");
    listing.invert();
    assert_eq!(listing.selected_ids(), ["f:bravo", "f:charlie"]);
    assert_eq!(listing.focused(), Some("f:bravo"));
}

#[test]
fn sorting_reorders_and_the_following_filter_keeps_folders_first() {
    let mut listing = Listing::default();
    listing.adopt(vec![
        Entry::fixture("file2.txt", false),
        Entry::fixture("alpha", true),
        Entry::fixture("file10.txt", false),
    ]);

    listing.sort(&("name".to_owned(), rune_kit::SortDir::Ascending), true);
    filter(&mut listing, "", false);

    assert_eq!(names(&listing), ["alpha", "file2.txt", "file10.txt"]);
}

#[test]
fn the_version_changes_with_the_rows_not_the_selection() {
    let mut listing = listing(&["alpha", "bravo"]);
    let before = listing.version();
    filter(&mut listing, "", false);
    let after = listing.version();
    assert!(after > before, "the filter rebuilt the shown rows");

    listing.select_only("f:alpha");
    listing.toggle("f:bravo");
    assert_eq!(listing.version(), after, "selection alone redraws no rows");
}
