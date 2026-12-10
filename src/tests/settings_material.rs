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
