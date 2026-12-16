use crate::app::listing::SelectMode;
use crate::app::{Entry, Found, Listing};
use crate::rules::Rules;
use std::collections::BTreeSet;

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
    listing.apply(query, None, &Rules::default(), show_hidden);
}

fn found(names: &[&str], truncated: bool) -> Found {
    Found {
        entries: rows(names),
        truncated,
    }
}

fn rules(text: &str) -> Rules {
    let doc: kdl::KdlDocument = text.parse().expect("the test's KDL parses");
    Rules::parse(&doc).expect("the test's rules parse")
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
fn selection_stats_follow_selection_and_row_changes() {
    let mut listing = Listing::default();
    listing.adopt(vec![
        Entry::fixture("alpha", true),
        Entry::fixture("bravo.txt", false),
        Entry::fixture("charlie.txt", false),
    ]);
    assert_eq!(listing.selection_stats(), (0, 0));

    listing.select_only("f:alpha");
    assert_eq!(listing.selection_stats(), (1, 0));
    listing.toggle("f:bravo.txt");
    assert_eq!(listing.selection_stats(), (1, 1));
    listing.toggle("f:alpha");
    assert_eq!(listing.selection_stats(), (0, 1));
    listing.click(2, SelectMode::Toggle);
    assert_eq!(
        listing.selection_stats(),
        (0, 2),
        "a click's range path reaches the same cache"
    );
    assert_eq!(listing.selection_stats(), (0, 2), "a cached read stays put");

    listing.adopt(vec![Entry::fixture("charlie.txt", false)]);
    assert_eq!(
        listing.selection_stats(),
        (0, 1),
        "adopt prunes the vanished row before the next sum"
    );
    listing.select_all();
    assert_eq!(listing.selection_stats(), (0, 1));
    listing.clear_selection();
    assert_eq!(listing.selection_stats(), (0, 0));

    listing.select_only("f:charlie.txt");
    filter(&mut listing, "nomatch-zzz", false);
    assert_eq!(
        listing.selection_stats(),
        (0, 0),
        "a filter that hides the row prunes it from the sum"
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
fn a_box_sweep_keeps_the_anchor_it_started_with() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta"]);
    listing.select_only("f:bravo");

    let swept: BTreeSet<String> = ["f:charlie", "f:delta"]
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    listing.set_selection(swept);

    assert_eq!(listing.focused(), Some("f:charlie"));
    assert_eq!(
        listing.anchor_index(),
        Some(1),
        "the sweep changes what is selected, not where a shift range starts"
    );

    listing.set_selection(BTreeSet::new());
    assert_eq!(listing.focused(), None);
    assert_eq!(
        listing.anchor_index(),
        Some(1),
        "an empty sweep keeps it too"
    );
}

#[test]
fn a_large_selection_prunes_to_the_rows_a_filter_shows() {
    let names: Vec<String> = (0..12).map(|index| format!("file{index:02}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut listing = listing(&names);
    listing.select_all();

    filter(&mut listing, "file03", false);

    assert_eq!(
        listing.selected_ids(),
        ["f:file03.txt"],
        "the set-based prune keeps only the row the filter shows"
    );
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
fn extending_step_by_step_grows_shrinks_and_crosses_the_anchor() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta", "echo"]);
    listing.select_only("f:bravo");

    listing.click(2, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:bravo", "f:charlie"]);
    listing.click(3, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:bravo", "f:charlie", "f:delta"]);
    listing.click(2, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:bravo", "f:charlie"],
        "stepping back removes only the row the range no longer reaches"
    );
    listing.click(0, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:alpha", "f:bravo"],
        "crossing the anchor keeps it and takes the rows on the other side"
    );
    listing.click(4, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:bravo", "f:charlie", "f:delta", "f:echo"]
    );
    listing.click(1, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:bravo"]);
    assert_eq!(listing.focused(), Some("f:bravo"));
}

#[test]
fn extending_back_over_a_duplicate_id_keeps_the_anchor_selected() {
    // Non-UTF8 names lossily read to one id; both rows stay.
    let mut listing = listing(&["a\u{fffd}", "a\u{fffd}", "z"]);
    listing.click(0, SelectMode::Extend);
    listing.click(2, SelectMode::Extend);

    listing.click(0, SelectMode::Extend);

    assert!(listing.is_selected("f:a\u{fffd}"), "anchor stays selected");
    assert_eq!(listing.selected_ids(), ["f:a\u{fffd}", "f:a\u{fffd}"]);

    // After the size resort, extending to `b` rebuilds from the first A.
    let mut sized = rows(&["b", "c", "a\u{fffd}", "z", "a\u{fffd}"]);
    for (i, row) in sized.iter_mut().enumerate() {
        row.size = (i + 1) as u64;
    }
    let mut listing = Listing::default();
    listing.adopt(sized);
    listing.select_only("f:a\u{fffd}");
    listing.click(3, SelectMode::Extend);
    listing.sort(&("size".to_owned(), rune_kit::SortDir::Descending), false);
    filter(&mut listing, "", false);
    listing.click(4, SelectMode::Extend);

    assert!(
        listing.is_selected("f:z"),
        "range starts at the first duplicate"
    );
    assert_eq!(
        listing.selected_ids(),
        ["f:a\u{fffd}", "f:z", "f:a\u{fffd}", "f:c", "f:b"]
    );
}

#[test]
fn a_first_extend_click_starts_its_range_at_the_click() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta"]);

    listing.click(1, SelectMode::Extend);

    assert_eq!(listing.selected_ids(), ["f:bravo"]);
    listing.click(3, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:bravo", "f:charlie", "f:delta"]);
}

#[test]
fn extend_toggle_never_removes_and_a_plain_extend_after_it_rebuilds() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta", "echo"]);
    listing.select_only("f:alpha");

    listing.click(2, SelectMode::ExtendToggle);
    listing.click(3, SelectMode::ExtendToggle);
    assert_eq!(listing.selection_len(), 4);
    listing.click(1, SelectMode::ExtendToggle);
    assert_eq!(
        listing.selection_len(),
        4,
        "stepping a toggle range back removes nothing"
    );
    listing.click(4, SelectMode::ExtendToggle);
    assert_eq!(listing.selection_len(), 5);

    listing.click(2, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:alpha", "f:bravo", "f:charlie"],
        "a plain extend after a toggle chain is exactly the range, not a superset"
    );
    listing.click(1, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:alpha", "f:bravo"]);
}

#[test]
fn extending_after_a_toggle_or_a_sweep_rebuilds_the_range() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta"]);
    listing.select_only("f:alpha");
    listing.click(2, SelectMode::Extend);
    listing.click(1, SelectMode::Toggle);
    assert_eq!(listing.selected_ids(), ["f:alpha", "f:charlie"]);

    listing.click(3, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:bravo", "f:charlie", "f:delta"],
        "the toggle moved the anchor to bravo, so the range starts there"
    );

    listing.click(0, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:alpha", "f:bravo"]);

    // The sweep keeps both the anchor (bravo) and the focus (alpha): only the selection
    // changed, so the next extend must rebuild rather than delta from the swept set.
    let swept: BTreeSet<String> = ["f:alpha", "f:delta"]
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    listing.set_selection(swept);
    listing.click(0, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:alpha", "f:bravo"],
        "a sweep kept the anchor and focus but replaced the selection: the range rebuilds"
    );
}

#[test]
fn extending_after_the_anchor_is_pruned_starts_at_the_click() {
    let mut listing = listing(&["alpha", "bravo", "charlie", "delta"]);
    listing.select_only("f:alpha");
    listing.click(2, SelectMode::Extend);

    filter(&mut listing, "charlie", false);
    assert_eq!(listing.anchor_index(), None);

    listing.click(0, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:charlie"]);

    filter(&mut listing, "", false);
    listing.click(3, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:charlie", "f:delta"],
        "the new anchor survives the filter clearing, at its restored position"
    );
}

#[test]
fn extending_after_an_adopt_moves_the_anchor_resolves_it_afresh() {
    let mut listing = listing(&["alpha", "bravo", "charlie"]);
    listing.select_only("f:alpha");
    listing.click(1, SelectMode::Extend);
    assert_eq!(listing.anchor_index(), Some(0));

    listing.adopt(rows(&["charlie", "bravo", "alpha"]));

    listing.click(0, SelectMode::Extend);
    assert_eq!(
        listing.selected_ids(),
        ["f:charlie", "f:bravo", "f:alpha"],
        "alpha is the last row now: the range to the first row is every row"
    );
    listing.click(1, SelectMode::Extend);
    assert_eq!(listing.selected_ids(), ["f:bravo", "f:alpha"]);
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
fn a_search_parks_the_folder_rows_and_clearing_brings_them_back() {
    let rules = Rules::default();
    let mut listing = listing(&["alpha", "notes.md"]);

    listing.apply("notes", Some(found(&["notes.md"], false)), &rules, false);
    assert_eq!(names(&listing), ["notes.md"]);
    assert_eq!(listing.total(), 2, "the path bar still counts the folder");
    assert!(listing.is_searching());

    listing.apply("", None, &rules, false);
    assert_eq!(names(&listing), ["alpha", "notes.md"]);
    assert_eq!(listing.total(), 2);
    assert!(!listing.is_searching());
    assert!(!listing.truncated());
}

#[test]
fn a_second_search_keeps_the_folders_rows_parked() {
    let rules = Rules::default();
    let mut listing = listing(&["alpha", "notes.md"]);

    listing.apply("alpha", Some(found(&["alpha"], false)), &rules, false);
    listing.apply("notes", Some(found(&["notes.md"], false)), &rules, false);
    assert_eq!(names(&listing), ["notes.md"]);

    listing.apply("", None, &rules, false);
    assert_eq!(
        names(&listing),
        ["alpha", "notes.md"],
        "the first search's matches never replaced the folder's rows"
    );
}

#[test]
fn a_folder_read_while_searching_refreshes_the_parked_rows() {
    let rules = Rules::default();
    let mut listing = listing(&["alpha", "notes.md"]);
    listing.apply("notes", Some(found(&["notes.md"], false)), &rules, false);

    listing.adopt(rows(&["alpha", "notes.md", "later.txt"]));
    assert_eq!(names(&listing), ["notes.md"], "the matches stay on screen");

    listing.apply("", None, &rules, false);
    assert_eq!(names(&listing), ["alpha", "notes.md", "later.txt"]);
}

#[test]
fn a_selection_from_below_is_dropped_when_the_search_ends() {
    let rules = Rules::default();
    let mut listing = listing(&["alpha"]);
    listing.apply(
        "notes",
        Some(found(&["sub/notes.md"], false)),
        &rules,
        false,
    );
    listing.select_only("f:sub/notes.md");

    listing.apply("", None, &rules, false);

    assert_eq!(listing.selection_len(), 0);
    assert_eq!(listing.focused(), None);
}

#[test]
fn a_truncated_search_reports_a_floor_until_the_query_clears() {
    let rules = Rules::default();
    let mut listing = listing(&["alpha"]);

    listing.apply("a", Some(found(&["alpha"], true)), &rules, false);
    assert!(listing.truncated());

    listing.apply("", None, &rules, false);
    assert!(!listing.truncated());
}

#[test]
fn sorting_while_searching_sorts_the_rows_the_clear_will_show() {
    let rules = Rules::default();
    let mut listing = listing(&["file10.txt", "file2.txt"]);
    listing.apply("2", Some(found(&["file2.txt"], false)), &rules, false);

    listing.sort(&("name".to_owned(), rune_kit::SortDir::Ascending), false);
    listing.apply("", None, &rules, false);

    assert_eq!(names(&listing), ["file2.txt", "file10.txt"]);
}

#[test]
fn a_worker_permutation_reorders_the_rows_it_was_computed_for() {
    // The permutation a worker sort lands: new order as indices into the old rows.
    let mut listed = listing(&["file10.txt", "alpha", "file2.txt"]);
    assert!(listed.reorder_rows(&[1, 2, 0]));
    filter(&mut listed, "", false);
    assert_eq!(names(&listed), ["alpha", "file2.txt", "file10.txt"]);

    // The same permutation against changed rows is the caller's fingerprint guard to
    // catch; the listing's own guard is that a malformed permutation moves nothing.
    for bad in [
        &[0, 1][..],
        &[1, 2, 0, 0][..],
        &[1, 1, 0][..],
        &[1, 2, 9][..],
    ] {
        let mut listed = listing(&["file10.txt", "alpha", "file2.txt"]);
        assert!(!listed.reorder_rows(bad), "permutation {bad:?}");
        filter(&mut listed, "", false);
        assert_eq!(
            names(&listed),
            ["file10.txt", "alpha", "file2.txt"],
            "a rejected permutation leaves every row where it was"
        );
    }
}

#[test]
fn the_fingerprint_names_the_rows_a_permutation_was_computed_for() {
    let base = rows(&["alpha", "file2.txt"]);
    let same = rows(&["alpha", "file2.txt"]);
    let reordered = rows(&["file2.txt", "alpha"]);
    let resized = {
        let mut changed = rows(&["alpha", "file2.txt"]);
        changed[1].size = 99;
        changed
    };
    assert_eq!(Listing::fingerprint(&base), Listing::fingerprint(&same));
    assert_ne!(
        Listing::fingerprint(&base),
        Listing::fingerprint(&reordered),
        "a permutation computed for one order must not land on another"
    );
    assert_ne!(
        Listing::fingerprint(&base),
        Listing::fingerprint(&resized),
        "the compared fields are part of the identity"
    );
}

#[test]
fn a_name_only_rule_hides_rows_without_a_path_pattern() {
    // No matcher reads the path, so apply passes the empty-path sentinel and the name
    // matcher alone decides: *.log rows hide, the rest show and count.
    let rules = rules("entry-rule \"logs\" {\n    match name=\"*.log\"\n    hidden #true\n}\n");
    let mut listing = listing(&["notes.md", "debug.log", "trace.log", "alpha.txt"]);

    listing.apply("", None, &rules, false);

    assert_eq!(names(&listing), ["notes.md", "alpha.txt"]);
    assert_eq!(listing.total(), 2);
}

#[test]
fn an_exclude_path_only_rule_spares_the_row_its_path_names() {
    // The only path pattern sits on the exclude, so needs_path must notice excludes too:
    // with the empty-path sentinel the exclude could never spare alpha and the rule
    // would hide every row.
    let rules =
        rules("entry-rule \"hide-rest\" {\n    exclude path=\"alpha\"\n    hidden #true\n}\n");
    let mut listing = listing(&["alpha", "bravo"]);

    listing.apply("", None, &rules, false);

    assert_eq!(names(&listing), ["alpha"]);
    assert_eq!(listing.total(), 1);
}

#[test]
fn an_empty_path_pattern_matches_no_row() {
    // path="" is a real pattern (needs_path stays set), not an absent matcher: it matches
    // no path, so even the name-matching row in the same matcher stays shown.
    let rules =
        rules("entry-rule \"empty\" {\n    match path=\"\" name=\"alpha\"\n    hidden #true\n}\n");
    let mut listing = listing(&["alpha", "bravo"]);

    listing.apply("", None, &rules, false);

    assert_eq!(names(&listing), ["alpha", "bravo"]);
    assert_eq!(listing.total(), 2);
}

#[test]
fn a_search_counts_the_parked_folder_under_a_path_rule() {
    // While searching, total recounts the parked folder with the same hoisted flags:
    // bravo hides by its path there even though the search rows never see it hidden.
    let rules = rules("entry-rule \"no-bravo\" {\n    match path=\"bravo\"\n    hidden #true\n}\n");
    let mut listing = listing(&["alpha", "bravo", "notes.md"]);

    listing.apply("notes", Some(found(&["notes.md"], false)), &rules, false);
    assert_eq!(names(&listing), ["notes.md"]);
    assert_eq!(
        listing.total(),
        2,
        "the parked folder counts alpha and notes.md, not the path-hidden bravo"
    );
    assert!(listing.is_searching());

    listing.apply("", None, &rules, false);
    assert_eq!(names(&listing), ["alpha", "notes.md"]);
    assert_eq!(listing.total(), 2);
    assert!(!listing.is_searching());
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
