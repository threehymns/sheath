//! Fails when the portal backend grows past its rule: it names no workspace crate.

const README: &str = include_str!("../README.md");
const SIBLINGS: &[&str] = &[
    "actions::",
    "actions_ui::",
    "chrome::",
    "rune::",
    "rune_kit::",
    "rune_tty::",
    "scroll::",
    "sheath::",
];

#[test]
fn imports_no_workspace_crate() {
    for (name, source) in sources() {
        for path in SIBLINGS {
            assert!(
                !source.contains(path),
                "{name} imports `{path}`; the portal backend only knows the portal protocol"
            );
        }
    }
}

#[test]
fn readme_states_the_scope() {
    assert!(
        README.contains("## Scope"),
        "the README keeps its scope rule"
    );
}

fn sources() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    let mut stack = vec![dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push((
                    path.display().to_string(),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    out
}
