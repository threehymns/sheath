use super::helpers::*;
use std::fs;

#[test]
fn narrow_rule_editors_keep_property_controls_inside_the_form() {
    let dir = fixture();
    fs::write(
        dir.path().join("config.kdl"),
        "folder-rule \"here\" {\n    match path=\"/old\"\n    show-hidden #true\n}\n",
    )
    .unwrap();

    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    open_rule_editor(&mut rt);
    rt.set_viewport((440.0, 760.0), 2.0);
    rt.frame(0.3);

    let (row, _) = rt
        .presented("prop-show-hidden")
        .expect("the property row is drawn");
    for key in ["prop-select-show-hidden-trigger", "clear-prop-show-hidden"] {
        let (rect, _) = rt
            .presented(key)
            .unwrap_or_else(|| panic!("{key} is drawn"));
        assert!(
            rect[0] >= row[0] - 0.5 && rect[0] + rect[2] <= row[0] + row[2] + 0.5,
            "{key} stays inside the row: rect {rect:?}, row {row:?}"
        );
        assert!(
            rect[1] >= row[1] - 0.5 && rect[1] + rect[3] <= row[1] + row[3] + 0.5,
            "{key} stays in the row's lines: rect {rect:?}, row {row:?}"
        );
    }
    let (remove, _) = rt
        .presented("clear-prop-show-hidden")
        .expect("the remove button is drawn");
    assert!(
        remove[0] + remove[2] <= 440.5,
        "the remove button stays in the window"
    );
}
