use super::*;
use crate::app::{App, Location};
use crate::settings::Settings;
use std::fs;
use std::io::Write;

fn zip_named(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join(name);
    let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (inner, body) in entries {
        writer.start_file(*inner, options).unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap();
    path
}

/// An archive whose `pkg/bad.bin` entry fails its checksum partway out, with a
/// `blocker.txt` and a `readme.txt` beside it.
fn corrupt_archive(dir: &Path, name: &str) -> PathBuf {
    let bad = vec![b'A'; 100_000];
    let path = zip_named(
        dir,
        name,
        &[
            ("blocker.txt", b"blocker\n".as_slice()),
            ("readme.txt", b"readme\n".as_slice()),
            ("pkg/good.txt", b"good\n".as_slice()),
            ("pkg/bad.bin", bad.as_slice()),
        ],
    );
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes
        .windows(8)
        .position(|window| window == b"AAAAAAAA")
        .expect("the stored run is in the file");
    bytes[at + 50_000] = b'B';
    fs::write(&path, &bytes).unwrap();
    path
}

fn submit_extract(app: &mut App, id: &str, destination: &Path) {
    app.select_id(id);
    app.begin_extract();
    app.sheet
        .as_mut()
        .expect("the extract sheet opens")
        .edit
        .replace_text(destination.display().to_string());
    app.submit_sheet(&mut rune::Tx::default());
}

fn open_app(dir: &Path, archive: PathBuf) -> App {
    let mut app = App::open_with(dir.to_path_buf(), Settings::default());
    app.settle_scan();
    app.open_archive(archive);
    app
}

#[test]
fn reaping_a_worker_with_a_ready_result_retains_it_for_landing() {
    let dir = tempfile::tempdir().unwrap();
    let archive = corrupt_archive(dir.path(), "many.zip");
    let out_a = dir.path().join("out-a");
    let out_b = dir.path().join("out-b");
    fs::create_dir(&out_a).unwrap();
    fs::create_dir(&out_b).unwrap();
    let mut app = open_app(dir.path(), archive);

    submit_extract(&mut app, "f:pkg", &out_a);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.extractor.jobs.has_ready() {
        assert!(
            std::time::Instant::now() < until,
            "the first extraction published its result"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // A second batch waits behind the landed-but-untaken first one.
    submit_extract(&mut app, "f:readme.txt", &out_b);

    assert!(
        !app.extractor.reap_empty(),
        "a ready result is not an empty settlement to reap"
    );
    // Land the ready first batch on its own: its failure is reported (as the
    // banner, since the second submit's sheet has since been and gone).
    assert!(app.land_extract(), "the ready result lands");
    assert!(
        app.error.is_some(),
        "the landed failure is reported, not dropped with the batch"
    );
    app.settle_extract();

    assert_eq!(
        fs::read_to_string(out_b.join("readme.txt")).unwrap(),
        "readme\n",
        "the queued batch lands after it"
    );
}

#[test]
fn an_extraction_failure_from_one_archive_does_not_reopen_its_sheet_over_another() {
    let dir = tempfile::tempdir().unwrap();
    let archive_a = corrupt_archive(dir.path(), "a.zip");
    let archive_b = zip_named(dir.path(), "b.zip", &[("other.txt", b"other\n".as_slice())]);
    let blocker_out = dir.path().join("blocker-out");
    let out = dir.path().join("out");
    fs::create_dir(&blocker_out).unwrap();
    fs::create_dir(&out).unwrap();
    let mut app = open_app(dir.path(), archive_a.clone());

    // A blocker batch keeps the corrupt extraction queued behind it, so it
    // cannot land until the window has moved to the other archive: both
    // archives share this folder as their cwd, so cwd alone cannot tell
    // the two locations apart.
    submit_extract(&mut app, "f:blocker.txt", &blocker_out);
    submit_extract(&mut app, "f:pkg", &out);
    app.open_archive(archive_b.clone());
    app.settle_extract();

    assert_eq!(
        app.location(),
        Location::Archive {
            file: archive_b,
            inner: String::new(),
        },
        "still showing the second archive"
    );
    assert!(
        app.sheet.is_none(),
        "the first archive's failed sheet must not reopen over the second"
    );
    assert_eq!(app.error, None, "no banner from the archive left behind");

    app.open_archive(archive_a);
    let error = app.error.expect("the failure surfaces back at its origin");
    assert!(error.contains("checksum"), "{error}");
}

#[test]
fn an_extraction_failure_survives_navigating_away_and_back_to_its_origin() {
    let dir = tempfile::tempdir().unwrap();
    let archive = corrupt_archive(dir.path(), "many.zip");
    let elsewhere = dir.path().join("elsewhere");
    let blocker_out = dir.path().join("blocker-out");
    let out = dir.path().join("out");
    fs::create_dir(&elsewhere).unwrap();
    fs::create_dir(&blocker_out).unwrap();
    fs::create_dir(&out).unwrap();
    let mut app = open_app(dir.path(), archive);

    submit_extract(&mut app, "f:blocker.txt", &blocker_out);
    submit_extract(&mut app, "f:pkg", &out);
    app.navigate(elsewhere);
    app.settle_extract();

    assert_eq!(app.error, None, "no banner in the folder navigated to");
    assert!(app.sheet.is_none(), "no sheet over the folder navigated to");

    app.back();
    app.settle_scan();

    let error = app
        .error
        .expect("the deferred failure surfaces on returning to its origin");
    assert!(error.contains("checksum"), "{error}");
    assert!(
        app.sheet.is_none(),
        "the failure reports as a banner, not a sheet"
    );
}

#[test]
fn a_stale_extraction_failure_does_not_replace_a_newer_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let archive = corrupt_archive(dir.path(), "many.zip");
    let blocker_out = dir.path().join("blocker-out");
    let out = dir.path().join("out");
    let sentinel = dir.path().join("typed-by-the-user");
    fs::create_dir(&blocker_out).unwrap();
    fs::create_dir(&out).unwrap();
    let mut app = open_app(dir.path(), archive);

    // The corrupt extraction waits behind the blocker; meanwhile the user
    // opens a fresh extract sheet and types a new destination into it.
    submit_extract(&mut app, "f:blocker.txt", &blocker_out);
    submit_extract(&mut app, "f:pkg", &out);
    app.select_id("f:readme.txt");
    app.begin_extract();
    app.sheet
        .as_mut()
        .expect("the newer extract sheet opens")
        .edit
        .replace_text(sentinel.display().to_string());

    app.settle_extract();

    let sheet = app.sheet.expect("the newer sheet is still up");
    assert_eq!(sheet.kind, SheetKind::Extract);
    assert_eq!(
        sheet.targets,
        ["f:readme.txt"],
        "still the newer sheet's rows"
    );
    assert_eq!(
        sheet.edit.text,
        sentinel.display().to_string(),
        "the user's typed destination survives"
    );
    assert_eq!(
        sheet.error, None,
        "the stale failure is not dressed as its error"
    );
    assert!(
        app.error.is_some(),
        "the stale failure is still reported, without replacing the sheet"
    );
}

#[test]
fn queued_extractions_reserve_destination_names_across_plans() {
    let dir = tempfile::tempdir().unwrap();
    let archive = zip_named(
        dir.path(),
        "many.zip",
        &[
            ("blocker.txt", b"blocker\n".as_slice()),
            ("readme.txt", b"readme\n".as_slice()),
        ],
    );
    let blocker_out = dir.path().join("blocker-out");
    let out = dir.path().join("out");
    fs::create_dir(&blocker_out).unwrap();
    fs::create_dir(&out).unwrap();
    let mut app = open_app(dir.path(), archive);

    // The blocker keeps both readme extractions queued (neither has written
    // anything when the second is planned), so the second must number its
    // arrival against the first plan's reserved name, not the empty disk.
    submit_extract(&mut app, "f:blocker.txt", &blocker_out);
    submit_extract(&mut app, "f:readme.txt", &out);
    submit_extract(&mut app, "f:readme.txt", &out);
    app.settle_extract();

    assert!(
        app.sheet.is_none(),
        "no accepted extraction fails on the other's name: {:?}",
        app.error
    );
    assert_eq!(
        fs::read_to_string(out.join("readme.txt")).unwrap(),
        "readme\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("readme copy.txt")).unwrap(),
        "readme\n",
        "the second queued extraction numbers against the first plan"
    );
}
