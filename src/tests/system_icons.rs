#![cfg(not(target_arch = "wasm32"))]

use super::helpers::*;

#[test]
fn toggling_system_icons_advances_the_icon_generation() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    let before = rt.state.system_icon_generation();
    click(&mut rt, "open-settings");
    click(&mut rt, "setting-system-icons");
    rt.frame(0.0);
    assert!(rt.state.config.system_icons);
    assert!(rt.state.system_icon_generation() > before);
    let on = rt.state.system_icon_generation();
    click(&mut rt, "setting-system-icons");
    rt.frame(0.0);
    assert!(!rt.state.config.system_icons);
    assert!(rt.state.system_icon_generation() > on);
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
mod freedesktop {
    use super::*;
    use rune::ImageCache;
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;

    const RED: &[u8] =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
    const BLUE: &[u8] =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0000ff"/></svg>"##;

    fn theme(dir: &Path) {
        fs::create_dir_all(dir.join("scalable/apps")).unwrap();
        fs::write(dir.join("scalable/apps/folder.svg"), RED).unwrap();
    }

    #[test]
    fn a_reloaded_theme_gives_the_folder_row_a_new_picture() {
        let dir = fixture();
        let theme_dir = tempfile::tempdir().unwrap();
        theme(theme_dir.path());
        let mut app = app(&dir);
        app.config.system_icons = true;
        app.use_images(ImageCache::new(Arc::new(|| {})));
        app.prime_system_icons(theme_dir.path().to_path_buf());
        let entry = (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .find(|entry| entry.name == "alpha")
            .cloned()
            .expect("the folder row");
        let first = app.system_icon(&entry).expect("the theme's folder icon");
        let first_id = first.id();
        assert_eq!(first.wait().unwrap(), [64, 64]);

        fs::write(theme_dir.path().join("scalable/apps/folder.svg"), BLUE).unwrap();
        let before = app.system_icon_generation();
        app.invalidate_system_icons();
        app.set_system_icon_theme(theme_dir.path().to_path_buf());
        assert!(app.system_icon_generation() > before);
        let second = app.system_icon(&entry).expect("the reloaded folder icon");
        assert_ne!(first_id, second.id());
        assert_eq!(second.wait().unwrap(), [64, 64]);
    }
}
