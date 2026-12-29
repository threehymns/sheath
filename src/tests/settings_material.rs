use super::helpers::*;
use crate::app::SettingsTab;
use crate::keybinds::Keybinds;
use crate::material::Material;
use crate::rules::Rules;
use crate::settings_search::{SettingsTarget, search_on};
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

#[test]
fn a_known_material_raises_no_config_notice() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    show-hidden #true\n    window-material \"mica\"\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    let details: Vec<&str> = app
        .notices
        .entries()
        .iter()
        .map(|entry| entry.options.detail.as_str())
        .collect();
    assert!(
        details.is_empty(),
        "window-material is a setting the codec knows: {details:?}"
    );
    assert_eq!(app.config.material, Material::Mica);
}

#[test]
fn a_bad_material_is_reported_and_off_stands_in() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    window-material \"smoke\"\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.config.material, Material::Off);
    assert!(!app.config.material_set);
    assert_eq!(
        app.notices.entries().len(),
        1,
        "one toast names the bad value"
    );
    let detail = &app.notices.entries()[0].options.detail;
    assert!(
        detail.contains("window-material") && detail.contains("smoke"),
        "the setting and the unknown name are named: {detail}"
    );

    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    window-material #true\n}\n",
    )
    .unwrap();
    let (app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.config.material, Material::Off);
    let detail = &app.notices.entries()[0].options.detail;
    assert!(
        detail.contains("window-material") && detail.contains("needs"),
        "a switch does not name a material: {detail}"
    );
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
    assert_eq!(
        Material::Acrylic.tint_alpha(),
        Some(0.75),
        "untinted blur keeps most of the shell's own colour behind text"
    );
    assert_eq!(Material::Mica.tint_alpha(), Some(0.75));
}

#[test]
fn the_window_section_appears_only_where_the_desktop_supports_a_material() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "open-settings");

    if cfg!(feature = "hot") {
        assert!(
            rt.find("settings-window").is_none(),
            "hot builds never offer a window material"
        );
        assert!(
            rt.find("window-material").is_none(),
            "hot builds draw no material control"
        );
        return;
    }

    if cfg!(target_os = "macos") {
        assert!(
            rt.find("settings-window").is_some(),
            "macOS always has a system material to offer"
        );
        assert!(rt.find("window-material").is_some());
        return;
    }

    if cfg!(any(target_os = "windows", target_os = "linux")) {
        // Headless runs start with no backdrop support, so the section is not there yet.
        assert!(rt.find("settings-window").is_none());
        assert!(rt.find("window-material").is_none());

        use rune::WindowBackdrop;
        let probe = if cfg!(target_os = "windows") {
            WindowBackdrop::Mica
        } else {
            WindowBackdrop::Blur
        };
        rt.set_window_backdrop_supported(probe, true);
        rt.frame(0.0);
        assert!(
            rt.find("settings-window").is_some(),
            "the Window section appears once the desktop supports a material"
        );
        assert!(
            rt.find("window-material").is_some(),
            "the material choice is on screen"
        );
    } else {
        assert!(
            rt.find("settings-window").is_none(),
            "a platform without a material offers no choice"
        );
    }
}

#[cfg(not(feature = "hot"))]
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
#[test]
fn the_material_control_writes_the_choice_and_reset_takes_it_out() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    if cfg!(any(target_os = "windows", target_os = "linux")) {
        use rune::WindowBackdrop;
        let probe = if cfg!(target_os = "windows") {
            WindowBackdrop::Mica
        } else {
            WindowBackdrop::Blur
        };
        rt.set_window_backdrop_supported(probe, true);
        rt.frame(0.0);
    }
    click(&mut rt, "open-settings");
    scroll_settings_into_view(&mut rt, "window-material");
    assert!(
        rt.find("reset-window-material").is_none(),
        "the default has no key to reset"
    );

    // Pick the last segment: the control writes the material the desktop names.
    let choices = Material::choices();
    let last = choices.len() - 1;
    let (rect, _) = rt
        .presented("window-material")
        .expect("the choice is drawn");
    let x = rect[0] + rect[2] * (last as f32 + 0.5) / choices.len() as f32;
    let y = rect[1] + rect[3] * 0.5;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);

    let chosen = choices[last];
    assert_eq!(rt.state.config.material, chosen);
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(
        config.contains(&format!("window-material \"{}\"", chosen.name())),
        "{config}"
    );
    assert!(rt.find("reset-window-material").is_some());

    scroll_settings_into_view(&mut rt, "reset-window-material");
    click(&mut rt, "reset-window-material");
    assert_eq!(rt.state.config.material, Material::Off);
    assert!(!rt.state.config.material_set);
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(!config.contains("window-material"), "{config}");
    assert!(
        rt.find("reset-window-material").is_none(),
        "the reset button leaves with the key"
    );
}

#[cfg(feature = "hot")]
#[test]
fn hot_builds_paint_no_material_whatever_the_config_saves() {
    let mut config = crate::settings::Settings::default();
    config.set_material(Material::Acrylic);

    assert_eq!(
        config.material,
        Material::Acrylic,
        "the saved choice stays unchanged"
    );
    assert_eq!(
        config.material.shell(),
        Material::Off,
        "the hot shell paints no material"
    );
    assert_eq!(Material::Mica.shell(), Material::Off);
    assert_eq!(Material::Off.shell(), Material::Off);
}

#[test]
fn choosing_a_material_clears_its_config_notice() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "settings {\n    window-material \"smoke\"\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.notices.entries().len(), 1);

    app.set_material(Material::Mica);

    assert_eq!(app.config.material, Material::Mica);
    assert!(app.store.write_error.is_none());
    assert!(
        app.notices.entries().is_empty(),
        "replacing the bad value clears its notice"
    );
    let config = fs::read_to_string(dir.path().join("config.kdl")).unwrap();
    assert!(config.contains("window-material \"mica\""), "{config}");
}

#[test]
fn a_failed_material_save_keeps_the_saved_choice_and_its_reset() {
    let dir = fixture();
    let path = dir.path().join("config.kdl");
    fs::write(
        &path,
        "settings {\n    window-material \"acrylic\"\n}\nsettings {\n    window-material \"smoke\"\n}\n",
    )
    .unwrap();
    let (mut app, _path) = app_in_config_dir(&dir);
    assert_eq!(app.config.material, Material::Acrylic);
    assert!(app.config.material_set);
    assert_eq!(
        app.notices.entries().len(),
        1,
        "the bad duplicate is reported"
    );

    // A folder at the target path makes the atomic rename fail.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    app.reset_material();

    assert_eq!(
        app.config.material,
        Material::Acrylic,
        "a failed reset leaves the saved choice live"
    );
    assert!(app.config.material_set, "Reset stays available for a retry");
    assert!(
        app.store.write_error.is_some(),
        "the failed save is reported"
    );
    assert_eq!(
        app.notices.entries().len(),
        1,
        "a failed save leaves the config notice alone"
    );
    app.set_material(Material::Mica);
    assert_eq!(
        app.config.material,
        Material::Acrylic,
        "a failed choice leaves the saved choice live"
    );
    assert!(app.config.material_set);
    assert_eq!(app.notices.entries().len(), 1);

    fs::remove_dir(&path).unwrap();
    app.reset_material();
    assert_eq!(app.config.material, Material::Off);
    assert!(!app.config.material_set);
    assert!(app.store.write_error.is_none());
    assert!(
        app.notices.entries().is_empty(),
        "the retried reset clears every material entry and its notice"
    );
    let config = fs::read_to_string(&path).unwrap();
    assert!(!config.contains("window-material"), "{config}");
}

#[test]
fn settings_search_finds_the_window_material_only_when_it_is_offered() {
    let keybinds = Keybinds::defaults();
    let rules = Rules::default();
    let offered = search_on("window material", &keybinds, &rules, false, true);
    assert_eq!(offered[0].target, SettingsTarget::WindowMaterial);
    assert_eq!(offered[0].title, "Window material");
    assert_eq!(offered[0].section, "General › Window");
    assert!(
        search_on("blur", &keybinds, &rules, false, true)
            .iter()
            .any(|hit| hit.target == SettingsTarget::WindowMaterial),
        "keywords find the material choice"
    );
    assert!(
        search_on("window material", &keybinds, &rules, false, false).is_empty(),
        "no result where the desktop draws no material"
    );
    assert!(
        search_on("window material", &keybinds, &rules, true, true).is_empty(),
        "the web build offers no material choice"
    );

    let target = SettingsTarget::WindowMaterial;
    assert_eq!(target.tab(), SettingsTab::General);
    assert_eq!(target.row_key(), "settings-result-window-material");
    assert_eq!(target.dom_key(&rules), "settings-target-window-material");
    assert_eq!(target.focus_key(&rules), "window-material");
}

#[cfg(not(feature = "hot"))]
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
#[test]
fn settings_search_jumps_to_the_window_material_choice() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);
    if cfg!(any(target_os = "windows", target_os = "linux")) {
        use rune::WindowBackdrop;
        let probe = if cfg!(target_os = "windows") {
            WindowBackdrop::Mica
        } else {
            WindowBackdrop::Blur
        };
        rt.set_window_backdrop_supported(probe, true);
        rt.frame(0.0);
    }
    open_settings(&mut rt);

    find_shortcut(&mut rt);
    type_text(&mut rt, "window material");
    key(&mut rt, plain(rune::Key::Enter));
    settle(&mut rt, 25);

    assert_eq!(rt.state.settings, Some(SettingsTab::General));
    assert_eq!(
        focused_key(&rt).as_deref(),
        Some("segment0"),
        "the material control takes focus on its active segment"
    );
    assert!(rt.find("settings-target-window-material").is_some());
    assert!(
        inside(&rt, "segment0", "settings-target-window-material"),
        "focus lands inside the material row"
    );
    assert!(
        rt.state
            .settings_search
            .pulse(SettingsTarget::WindowMaterial)
            .is_some(),
        "the material row is the target that pulses"
    );
}
