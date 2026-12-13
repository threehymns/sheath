//! The places file's own tests: merged blocks, skipped entries, and duplicate ids.

use super::*;

#[test]
fn duplicate_blocks_merge_and_wrong_typed_entries_are_reported_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        "favourites {\n    place \"folder:/tmp/alpha\" path=\"/tmp/alpha\"\n}\n\
         favourites {\n    place \"folder:/tmp/beta\" path=\"/tmp/beta\"\n}\n\
         locations {\n    place \"folder:/tmp/gamma\" path=\"/tmp/gamma\"\n    \
         place \"folder:/tmp/bad-path\" path=123\n    \
         place \"folder:/tmp/bad-hidden\" path=\"/tmp/bad-hidden\" hidden=123\n}\n",
    )
    .unwrap();

    let places = Places::at(path);
    assert!(
        places.get("folder:/tmp/alpha").is_some(),
        "the first favourites block still shows"
    );
    assert!(
        places.get("folder:/tmp/beta").is_some(),
        "the second favourites block merged instead of replacing the first"
    );
    assert!(places.get("folder:/tmp/gamma").is_some());
    assert!(
        places.get("folder:/tmp/bad-path").is_none(),
        "a numeric path is skipped, not read as no path"
    );
    assert!(
        places.get("folder:/tmp/bad-hidden").is_none(),
        "a numeric hidden is skipped, not read as visible"
    );
    let error = places.error().expect("the skipped entries are reported");
    assert!(
        error.contains("2 skipped place entries"),
        "the report counts and names the skipped entries: {error}"
    );
}

#[test]
fn a_duplicate_place_keeps_its_last_entry_at_its_newest_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        "favourites {\n    place \"folder:/tmp/alpha\" name=\"Alpha old\" path=\"/tmp/alpha\"\n    \
         place \"folder:/tmp/beta\" name=\"Beta\" path=\"/tmp/beta\"\n    \
         place \"folder:/tmp/alpha\" name=\"Alpha new\" path=\"/tmp/alpha\"\n}\n",
    )
    .unwrap();

    let places = Places::at(path);
    let favourites = places.places(Section::Favourites);
    assert_eq!(
        favourites
            .iter()
            .filter(|place| place.id == "folder:/tmp/alpha")
            .count(),
        1,
        "one row per place id"
    );
    assert_eq!(
        favourites[0].id, "folder:/tmp/beta",
        "the place between the duplicates now precedes the repeated one"
    );
    assert_eq!(
        favourites[1].id, "folder:/tmp/alpha",
        "the repeated place keeps its newest position"
    );
    assert_eq!(
        favourites[1].name, "Alpha new",
        "the later entry for the place wins"
    );
}
