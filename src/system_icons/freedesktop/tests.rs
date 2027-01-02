use super::*;
use std::time::Duration;

const RED: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
const BLUE: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0000ff"/></svg>"##;

fn cache() -> Arc<ImageCache> {
    Arc::new(ImageCache::new(Arc::new(|| {})))
}

fn wake() -> Waker {
    Arc::new(|| {})
}

fn temp_inputs(root: &tempfile::TempDir) -> Inputs {
    let config = root.path().join("config");
    let icons = root.path().join("icons");
    std::fs::create_dir_all(config.join("gtk-4.0")).unwrap();
    std::fs::create_dir_all(icons.join("Test/scalable/apps")).unwrap();
    std::fs::write(
        config.join("gtk-4.0/settings.ini"),
        "gtk-icon-theme-name=Test\n",
    )
    .unwrap();
    Inputs {
        config_home: Some(config),
        roots: vec![icons],
    }
}

fn icon_path(inputs: &Inputs) -> PathBuf {
    inputs.roots[0].join("Test/scalable/apps/folder.svg")
}

fn icons_with(inputs: Inputs) -> SystemIcons {
    let mut icons = SystemIcons {
        inputs,
        ..SystemIcons::default()
    };
    icons.attach(cache());
    icons
}

fn wait_due(icons: &mut SystemIcons) -> Instant {
    let start = Instant::now();
    for _ in 0..200 {
        let poll = icons.poll(start);
        if let Some(due) = poll.due {
            return due;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the watcher reported no change");
}

#[test]
fn a_theme_keeps_the_best_picture_for_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let theme = dir.path().join("Theme");
    for sub in [
        "16x16/apps",
        "128x128/apps",
        "512x512/apps",
        "scalable/apps",
    ] {
        std::fs::create_dir_all(theme.join(sub)).unwrap();
    }
    let small = theme.join("16x16/apps/folder.png");
    let near = theme.join("128x128/apps/folder.png");
    let large = theme.join("512x512/apps/folder.png");
    for path in [&small, &near, &large] {
        std::fs::write(path, b"").unwrap();
    }

    let theme = Theme::at(theme);
    assert_eq!(theme.find("folder"), Some(near), "128 wins over 16 and 512");

    let vector = dir.path().join("Theme/scalable/apps/folder.svg");
    std::fs::write(&vector, b"").unwrap();
    let theme = Theme::at(dir.path().join("Theme"));
    assert_eq!(
        theme.find("folder"),
        Some(vector),
        "a vector draws at any size, so it beats the raster"
    );
}

#[test]
fn a_numeric_ancestor_does_not_set_the_icon_size() {
    let dir = tempfile::tempdir().unwrap();
    let theme = dir.path().join("1000/Theme");
    for sub in ["16x16/apps", "128x128/apps"] {
        std::fs::create_dir_all(theme.join(sub)).unwrap();
    }
    let small = theme.join("16x16/apps/folder.png");
    let near = theme.join("128x128/apps/folder.png");
    for path in [&small, &near] {
        std::fs::write(path, b"").unwrap();
    }
    assert!(
        rank(&theme, &near) > rank(&theme, &small),
        "the size comes from the theme-relative directory, not the ancestor"
    );
    assert_eq!(Theme::at(theme).find("folder"), Some(near));
}

#[test]
fn relative_data_dirs_are_ignored() {
    assert_eq!(
        data_roots("relative/share:/usr/share::/opt/share"),
        vec![
            PathBuf::from("/usr/share/icons"),
            PathBuf::from("/opt/share/icons")
        ]
    );
}

#[test]
fn a_same_path_edit_gets_a_new_handle_while_the_old_one_lives() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = temp_inputs(&dir);
    let icon = icon_path(&inputs);
    std::fs::write(&icon, RED).unwrap();
    let icons = icons_with(inputs);

    let first = icons.image_for("folder").expect("the first picture");
    let first_id = first.id();
    assert_eq!(first.wait().unwrap(), [64, 64]);

    std::fs::write(&icon, BLUE).unwrap();
    icons.invalidate();
    let second = icons.image_for("folder").expect("the edited picture");
    assert_ne!(first_id, second.id());
    assert_eq!(second.wait().unwrap(), [64, 64]);
}

#[test]
fn syncing_the_setting_advances_the_generation_and_clears_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = temp_inputs(&dir);
    let icon = icon_path(&inputs);
    std::fs::write(&icon, RED).unwrap();
    let mut icons = icons_with(inputs);

    let before = icons.generation();
    assert!(icons.sync(true, Some(wake())));
    assert!(!icons.sync(true, Some(wake())));
    assert_eq!(icons.generation(), before + 1);
    let image = icons.image_for("folder").expect("the icon");
    image.wait().unwrap();
    assert!(!icons.images.borrow().is_empty());

    assert!(icons.sync(false, None));
    assert_eq!(icons.generation(), before + 2);
    assert!(
        icons.images.borrow().is_empty(),
        "disabling releases the pictures"
    );
}

#[test]
fn an_edited_icon_reloads_after_the_watcher_quiet_spell() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = temp_inputs(&dir);
    let icon = icon_path(&inputs);
    std::fs::write(&icon, RED).unwrap();
    let mut icons = icons_with(inputs);
    icons.sync(true, Some(wake()));

    let first = icons.image_for("folder").expect("the first picture");
    let first_id = first.id();
    first.wait().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let quiet = icons.poll(Instant::now());
    assert!(!quiet.changed, "reading the icon is not a change");
    assert!(quiet.due.is_none());

    std::fs::write(&icon, BLUE).unwrap();
    let due = wait_due(&mut icons);
    let poll = icons.poll(due + Duration::from_millis(1));
    assert!(poll.changed, "the edited icon reloads the theme");
    let second = icons.image_for("folder").expect("the reloaded picture");
    assert_ne!(first_id, second.id());
    assert_eq!(second.wait().unwrap(), [64, 64]);
}

#[test]
fn a_new_icon_appears_when_the_theme_folder_changes() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = temp_inputs(&dir);
    let icon = icon_path(&inputs);
    let mut icons = icons_with(inputs);
    icons.sync(true, Some(wake()));

    assert!(
        icons.image_for("folder").is_none(),
        "the theme starts without it"
    );
    std::fs::write(&icon, RED).unwrap();
    let due = wait_due(&mut icons);
    let poll = icons.poll(due + Duration::from_millis(1));
    assert!(poll.changed);
    let image = icons.image_for("folder").expect("the added picture");
    assert_eq!(image.wait().unwrap(), [64, 64]);
}

#[test]
fn a_theme_switch_watches_the_new_chain() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = temp_inputs(&dir);
    let config = inputs.config_home.clone().unwrap();
    let roots = inputs.roots.clone();
    std::fs::create_dir_all(roots[0].join("Other/scalable/apps")).unwrap();
    std::fs::write(roots[0].join("Test/scalable/apps/folder.svg"), RED).unwrap();
    std::fs::write(roots[0].join("Other/scalable/apps/folder.svg"), BLUE).unwrap();
    let mut icons = icons_with(inputs);
    icons.sync(true, Some(wake()));

    let first = icons
        .image_for("folder")
        .expect("the first theme's picture");
    let first_id = first.id();
    std::fs::write(
        config.join("gtk-4.0/settings.ini"),
        "gtk-icon-theme-name=Other\n",
    )
    .unwrap();
    let due = wait_due(&mut icons);
    let poll = icons.poll(due + Duration::from_millis(1));
    assert!(poll.changed);
    let second = icons
        .image_for("folder")
        .expect("the second theme's picture");
    assert_ne!(first_id, second.id());
    assert!(
        icons
            .resolve("folder")
            .unwrap()
            .starts_with(roots[0].join("Other"))
    );
}
