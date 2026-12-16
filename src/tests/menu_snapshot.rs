//! The filesystem answers a menu-open snapshots are only captured when the menu
//! can still use them: a picker's place menu has no rename item, a volume's (and
//! the temp folder's) rename-on-disk is refused without asking, and a picker or
//! archive folder menu has no enabled terminal item. Asking anyway would stat or
//! canonicalize a possibly sleeping volume before a menu that cannot use the
//! answer opens — the captures this file pins down must stay skipped there.

use super::helpers::*;
use crate::app::App;
use crate::places::Places;
use rune::{PointerPress, Runtime};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

fn press() -> PointerPress {
    PointerPress { x: 1.0, y: 1.0 }
}

fn picker() -> crate::app::pick::Pick {
    crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    )
}

/// Open the folder menu through its own handler, at the bottom of the rows view,
/// past the last row: the same point a right click there presses. One frame is
/// not enough: `rows_view` is only recorded when the layout lands, a frame later
/// (the empty-folder drag test settles the same way).
fn open_empty_menu(rt: &mut Runtime<App>) {
    rt.frame(0.1);
    assert!(
        rt.state.rows_view[2] > 0.0,
        "the rows view has been laid out before its bottom is pressed"
    );
    let view = rt.state.rows_view;
    rt.state.row_menu_at(PointerPress {
        x: view[0] + view[2] * 0.5,
        y: view[1] + view[3] - 1.0,
    });
}

fn zip_with(dir: &tempfile::TempDir, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.path().join(name);
    let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (inner, body) in files {
        writer
            .start_file(*inner, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap();
    path
}

#[test]
fn the_place_menu_skips_the_home_check_the_rename_item_does_not_need() {
    // The real home folder is read here and asked about below; no parallel test
    // may point HOME elsewhere in between (see `home_lock` in helpers).
    let _home = home_lock();
    // A place at the real home folder: the plain menu must capture that it is
    // home, because refusing rename-on-disk there is the check's only use.
    let home = crate::app::home_dir().expect("the test has a home folder");
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    let home_id = format!("folder:{}", home.display());
    // A volume place, stored at home: its rename-on-disk is refused as a
    // volume's before any home check, so the answer is never read.
    write_places(
        &file,
        &[
            (home_id.clone(), home.display().to_string()),
            ("volume:stick".to_owned(), home.display().to_string()),
        ],
        "",
    );
    let mut app = app(&dir);
    app.places = Places::at(file);

    app.open_place_menu(home_id.clone(), press());
    let open = app.place_menu.as_ref().expect("the place menu opens");
    assert!(open.is_home, "a plain home place captures is_home");
    assert!(open.is_dir_icon, "and its folder icon");

    app.open_place_menu("volume:stick".to_owned(), press());
    let open = app.place_menu.as_ref().expect("the place menu opens");
    assert!(!open.is_home, "a volume place never asks");
    assert!(
        open.is_dir_icon,
        "the folder icon snapshot stays independent of the check"
    );

    app.pick = Some(picker());
    app.open_place_menu(home_id.clone(), press());
    let open = app.place_menu.as_ref().expect("the place menu opens");
    assert!(!open.is_home, "a picker offers no rename item to protect");
    assert!(open.is_dir_icon, "the folder icon is still captured");
}

#[test]
fn a_folder_menu_captures_the_folder_stat_for_its_terminal_item() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    open_empty_menu(&mut rt);
    let open = rt.state.empty_menu.as_ref().expect("the folder menu opens");
    assert!(
        open.cwd_is_dir,
        "a plain folder menu captures that the folder on screen is one"
    );
}

#[test]
fn a_pickers_folder_menu_skips_the_folder_stat() {
    let dir = fixture();
    let mut folded = app(&dir);
    folded.pick = Some(picker());
    let mut rt = runtime(folded);
    rt.frame(0.0);

    open_empty_menu(&mut rt);
    let open = rt.state.empty_menu.as_ref().expect("the folder menu opens");
    assert!(
        !open.cwd_is_dir,
        "a picker has no terminal item: the folder is never statted"
    );
}

#[test]
fn an_archives_folder_menu_skips_the_folder_stat() {
    let dir = fixture();
    let archive = zip_with(
        &dir,
        "bundle.zip",
        &[
            ("readme.txt", b"hello\n"),
            ("src/main.rs", b"fn main() {}\n"),
        ],
    );
    let mut app = app(&dir);
    app.open_archive(archive);
    assert!(app.in_archive(), "the archive owns the list");
    let mut rt = runtime(app);
    rt.frame(0.0);

    open_empty_menu(&mut rt);
    let open = rt.state.empty_menu.as_ref().expect("the folder menu opens");
    assert!(
        !open.cwd_is_dir,
        "an archive's terminal item is disabled: the folder is never statted"
    );
}
