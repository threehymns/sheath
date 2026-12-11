use super::helpers::*;
use crate::material::Material;
use std::fs;

#[test]
fn the_window_material_round_trips_through_config_kdl() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    window-material \"acrylic\"\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    let path = dir.path().join("config.kdl");
    assert_eq!(app.config.material, Material::Acrylic);
    assert!(app.config.material_set, "the file named a material");

    app.set_material(Material::Mica);
    let config = fs::read_to_string(&path).unwrap();
    assert!(config.contains("window-material \"mica\""), "{config}");

    app.reset_material();
    assert_eq!(app.config.material, Material::Off);
    let config = fs::read_to_string(&path).unwrap();
    assert!(!config.contains("window-material"), "{config}");
}

#[test]
fn resetting_the_material_clears_it_from_every_settings_block() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    show-hidden #true\n    window-material \"acrylic\"\n}\nsettings {\n    inspector #false\n    window-material \"mica\"\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(
        app.config.material,
        Material::Acrylic,
        "the first block's value is the one read"
    );

    app.reset_material();

    assert_eq!(app.config.material, Material::Off);
    assert!(!app.config.material_set);
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(!config.contains("window-material"), "{config}");
    assert!(
        config.contains("show-hidden #true"),
        "the first block's unrelated setting stays: {config}"
    );
    assert!(
        config.contains("inspector #false"),
        "the second block's unrelated setting stays: {config}"
    );
    let saved = saved_settings(&dir);
    assert_eq!(
        saved.material,
        Material::Off,
        "a reload does not bring the material back"
    );
    assert!(!saved.material_set);
    assert!(saved.show_hidden);
    assert!(!saved.inspector);
}

/// A Wayland compositor has one blur where Windows and macOS name two materials, so the panel
/// offers it alone, reads a hand-written Windows or macOS value as that one blur, and asks Rune
/// for the blur either way. The shell only tints itself where the desktop drew that blur.
#[cfg(target_os = "linux")]
#[test]
fn linux_offers_a_single_blur_for_the_window_material() {
    use rune::WindowBackdrop;

    assert_eq!(Material::choices(), [Material::Off, Material::Acrylic]);
    assert_eq!(Material::Acrylic.label(), "Blur");
    assert_eq!(Material::Off.choice(), Material::Off);
    assert_eq!(Material::Mica.choice(), Material::Acrylic);
    assert_eq!(Material::Mica.backdrop(), WindowBackdrop::Blur);
    assert_eq!(Material::Acrylic.backdrop(), WindowBackdrop::Blur);
    assert_eq!(Material::Off.backdrop(), WindowBackdrop::None);
    assert_eq!(
        Material::active(Material::Acrylic, WindowBackdrop::Blur),
        Material::Acrylic
    );
    assert_eq!(
        Material::active(Material::Acrylic, WindowBackdrop::None),
        Material::Off
    );
}
