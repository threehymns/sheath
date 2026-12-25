use kdl::KdlDocument;

fn parent_index(doc: &KdlDocument, parent: &str) -> Option<usize> {
    doc.nodes()
        .iter()
        .position(|node| node.name().value() == parent)
}

// Rewrites the one child and keeps the parent's indentation, so the file's comments and layout
// survive a save.
pub fn write_child(doc: &mut KdlDocument, parent: &str, name: &str, body: &str) {
    let Some(index) = parent_index(doc, parent) else {
        let text = format!("\n{parent} {{\n    {body}\n}}\n");
        if let Ok(parsed) = text.parse::<KdlDocument>()
            && let Some(node) = parsed.nodes().first()
        {
            doc.nodes_mut().push(node.clone());
        }
        return;
    };
    let existing = doc.nodes()[index]
        .children()
        .into_iter()
        .flat_map(|kids| kids.nodes())
        .find(|node| node.name().value() == name)
        .and_then(|node| node.format().cloned());
    let leading = existing
        .as_ref()
        .map(|format| format.leading.clone())
        .unwrap_or_else(|| "\n    ".to_owned());
    let text = format!("{leading}{body}\n");
    let Ok(parsed) = text.parse::<KdlDocument>() else {
        return;
    };
    if parsed.nodes().is_empty() {
        return;
    }
    if doc.nodes()[index].children().is_none() {
        let parent_node = &mut doc.nodes_mut()[index];
        if let Some(format) = parent_node.format_mut()
            && format.before_children.is_empty()
        {
            format.before_children = " ".to_owned();
        }
        parent_node.set_children(parsed);
        return;
    }
    let Some(mut node) = parsed.nodes().first().cloned() else {
        return;
    };
    if let Some(format) = existing {
        node.set_format(format);
    }
    let children = doc.nodes_mut()[index]
        .children_mut()
        .as_mut()
        .expect("the parent has children");
    if let Some(slot) = children
        .nodes_mut()
        .iter_mut()
        .find(|child| child.name().value() == name)
    {
        *slot = node;
    } else {
        children.nodes_mut().push(node);
    }
}

pub fn remove_child(doc: &mut KdlDocument, parent: &str, name: &str) {
    let Some(index) = parent_index(doc, parent) else {
        return;
    };
    if let Some(children) = doc.nodes_mut()[index].children_mut().as_mut() {
        children
            .nodes_mut()
            .retain(|node| node.name().value() != name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> KdlDocument {
        text.parse().expect("the fixture parses")
    }

    #[test]
    fn a_bare_parent_keeps_its_comments_when_it_gains_children() {
        let mut doc = doc("// keep the parent\nkeybinds // and its trailing comment\n");
        write_child(&mut doc, "keybinds", "rename", "rename \"f3\"");
        assert_eq!(
            doc.to_string(),
            "// keep the parent\nkeybinds {\n    rename \"f3\"\n} // and its trailing comment\n"
        );
    }

    #[test]
    fn a_child_keeps_its_trailing_comment_when_rewritten() {
        let mut doc = doc("keybinds {\n    rename \"f3\" // keep me\n    copy \"\"\n}\n");
        write_child(&mut doc, "keybinds", "rename", "rename \"f4\"");
        assert_eq!(
            doc.to_string(),
            "keybinds {\n    rename \"f4\" // keep me\n    copy \"\"\n}\n"
        );
    }

    #[test]
    fn a_child_keeps_its_leading_comment_when_rewritten() {
        let mut doc = doc("keybinds {\n    // about rename\n    rename \"f3\"\n}\n");
        write_child(&mut doc, "keybinds", "rename", "rename \"f4\"");
        assert_eq!(
            doc.to_string(),
            "keybinds {\n    // about rename\n    rename \"f4\"\n}\n"
        );
    }

    #[test]
    fn a_new_child_joins_an_existing_parent() {
        let mut doc = doc("keybinds {\n    rename \"f3\"\n}\n");
        write_child(&mut doc, "keybinds", "copy", "copy \"ctrl+x\"");
        let text = doc.to_string();
        assert!(text.contains("rename \"f3\""), "{text}");
        assert!(text.contains("copy \"ctrl+x\""), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes()[0].children().unwrap().nodes().len(), 2);
    }
}
