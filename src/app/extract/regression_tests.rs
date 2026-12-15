use super::*;
use crate::app::App;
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
    app.settle_extract();

    let sheet = app
        .sheet
        .expect("the ready failure lands and reopens its sheet");
    assert_eq!(sheet.kind, SheetKind::Extract);
    assert_eq!(sheet.targets, ["f:pkg"]);
    assert!(sheet.error.is_some(), "the landed failure is reported");
    assert_eq!(
        fs::read_to_string(out_b.join("readme.txt")).unwrap(),
        "readme\n"
    );
}
