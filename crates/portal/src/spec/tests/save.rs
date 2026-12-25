use super::super::*;
use super::open;

#[test]
fn save_files_asks_for_a_folder_and_keeps_each_name_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let options = Options {
        files: vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")],
        ..open()
    };
    let request = request(Method::SaveFiles, &options, "", "");
    assert_eq!(request.mode, Mode::Folder);
    assert_eq!(
        request.names,
        [PathBuf::from("a.txt"), PathBuf::from("b.txt")]
    );
    assert_eq!(
        save_files(dir.path(), &request.names).unwrap(),
        [dir.path().join("a.txt"), dir.path().join("b.txt")],
        "one destination per name, in the order that was asked"
    );
}

#[test]
fn save_files_refuses_a_name_that_could_leave_the_chosen_folder() {
    for name in ["", ".", "..", "/tmp/x", "a/b", "a/.", "a/..", "a/", "a\0b"] {
        assert!(
            validate_names(&[PathBuf::from(name)]).is_err(),
            "{name:?} names a path, not a file in the folder"
        );
    }
    assert!(save_files(Path::new("/tmp"), &[]).is_err());
}

#[test]
fn save_files_accepts_one_ordinary_name() {
    for name in ["report.txt", ".hidden"] {
        assert!(
            validate_names(&[PathBuf::from(name)]).is_ok(),
            "{name:?} is one file name"
        );
    }
}

#[test]
fn save_files_numbers_a_name_the_folder_already_holds() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), b"").unwrap();
    std::fs::write(dir.path().join("a (1).txt"), b"").unwrap();
    let saved = save_files(
        dir.path(),
        &[PathBuf::from("a.txt"), PathBuf::from("a.txt")],
    )
    .unwrap();
    assert_eq!(saved[0], dir.path().join("a (2).txt"));
    assert_eq!(saved[1], dir.path().join("a (3).txt"));
}

#[test]
fn save_files_numbers_many_duplicate_names_without_skipping() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<PathBuf> = std::iter::repeat_n(PathBuf::from("report.pdf"), 12).collect();
    let saved = save_files(dir.path(), &names).unwrap();
    assert_eq!(saved[0], dir.path().join("report.pdf"));
    assert_eq!(saved[1], dir.path().join("report (1).pdf"));
    assert_eq!(saved[11], dir.path().join("report (11).pdf"));
}

#[test]
fn save_files_numbers_past_existing_gaps_and_directories() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("report.pdf"), b"").unwrap();
    std::fs::write(dir.path().join("report (2).pdf"), b"").unwrap();
    std::fs::write(dir.path().join("report (4).pdf"), b"").unwrap();
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    let saved = save_files(
        dir.path(),
        &[
            PathBuf::from("report.pdf"),
            PathBuf::from("report.pdf"),
            PathBuf::from("folder"),
            PathBuf::from("folder"),
        ],
    )
    .unwrap();
    assert_eq!(
        saved,
        [
            dir.path().join("report (1).pdf"),
            dir.path().join("report (3).pdf"),
            dir.path().join("folder (1)"),
            dir.path().join("folder (2)")
        ]
    );
}

#[test]
fn save_files_continues_numbering_across_separate_batches() {
    let dir = tempfile::tempdir().unwrap();
    let first = save_files(
        dir.path(),
        &[PathBuf::from("report.pdf"), PathBuf::from("report.pdf")],
    )
    .unwrap();
    assert_eq!(
        first,
        [
            dir.path().join("report.pdf"),
            dir.path().join("report (1).pdf")
        ]
    );
    for path in &first {
        std::fs::write(path, b"").unwrap();
    }
    let second = save_files(
        dir.path(),
        &[PathBuf::from("report.pdf"), PathBuf::from("report.pdf")],
    )
    .unwrap();
    assert_eq!(
        second,
        [
            dir.path().join("report (2).pdf"),
            dir.path().join("report (3).pdf")
        ]
    );
}

#[test]
fn save_files_interleaves_duplicate_names_and_their_numbered_twins() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<PathBuf> = vec![
        PathBuf::from("report.pdf"),
        PathBuf::from("report.pdf"),
        PathBuf::from("report (1).pdf"),
        PathBuf::from("report.pdf"),
    ];
    let saved = save_files(dir.path(), &names).unwrap();
    assert_eq!(
        saved,
        [
            dir.path().join("report.pdf"),
            dir.path().join("report (1).pdf"),
            dir.path().join("report (1) (1).pdf"),
            dir.path().join("report (2).pdf")
        ]
    );
}
