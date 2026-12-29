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
        if let Some(format) = parent_node.format_mut() {
            if format.before_children.is_empty() {
                format.before_children = " ".to_owned();
            }
            let (before_terminator, comments) = strip_slashdash(&format.before_terminator);
            format.before_terminator = before_terminator;
            if !comments.is_empty() {
                format.leading = format!("{comments}{}", format.leading);
            }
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

/// Takes the child out of every block with that name, not just the first: reads scan every
/// such block, so leaving a later copy behind would bring the value back on the next load.
pub fn remove_child(doc: &mut KdlDocument, parent: &str, name: &str) {
    for node in doc.nodes_mut() {
        if node.name().value() != parent {
            continue;
        }
        if let Some(children) = node.children_mut().as_mut() {
            children
                .nodes_mut()
                .retain(|child| child.name().value() != name);
        }
    }
}

fn strip_slashdash(text: &str) -> (String, String) {
    let mut out = String::new();
    let mut comments = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("//") {
            let end = rest
                .char_indices()
                .find(|&(_, ch)| is_newline(ch))
                .map(|(index, ch)| index + ch.len_utf8())
                .unwrap_or(rest.len());
            comments.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with("/*") {
            let end = block_comment_end(rest);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if c == '"' || c == '#' {
            rest = &rest[string_end(rest)..];
        } else if c == '\\' {
            let end = continuation_end(rest, 0);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else {
            if is_newline(c) {
                out.push(' ');
            } else if c.is_whitespace() {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    if !comments.is_empty() && !comments.chars().last().is_some_and(is_newline) {
        comments.push('\n');
    }
    (out, comments)
}

fn is_newline(c: char) -> bool {
    matches!(
        c,
        '\r' | '\n' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

fn newline_end(text: &str, index: usize) -> usize {
    if text[index..].starts_with("\r\n") {
        return index + 2;
    }
    let c = text[index..]
        .chars()
        .next()
        .expect("index is on a char boundary");
    index + c.len_utf8()
}

fn continuation_end(text: &str, backslash: usize) -> usize {
    let mut index = backslash + 1;
    loop {
        if index >= text.len() {
            return index;
        }
        if text[index..].starts_with("/*") {
            index += block_comment_end(&text[index..]);
            continue;
        }
        let c = text[index..]
            .chars()
            .next()
            .expect("index is on a char boundary");
        if c.is_whitespace() && !is_newline(c) {
            index += c.len_utf8();
        } else {
            break;
        }
    }
    if text[index..].starts_with("//") {
        return text[index..]
            .char_indices()
            .find(|&(_, ch)| is_newline(ch))
            .map(|(offset, ch)| index + offset + ch.len_utf8())
            .unwrap_or(text.len());
    }
    if let Some(c) = text[index..].chars().next()
        && is_newline(c)
    {
        return newline_end(text, index);
    }
    index
}

fn block_comment_end(text: &str) -> usize {
    let mut depth = 0usize;
    let mut index = 0;
    while index < text.len() {
        if text[index..].starts_with("/*") {
            depth += 1;
            index += 2;
        } else if text[index..].starts_with("*/") {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return index;
            }
        } else {
            let c = text[index..]
                .chars()
                .next()
                .expect("index is on a char boundary");
            index += c.len_utf8();
        }
    }
    text.len()
}

fn string_end(text: &str) -> usize {
    let hashes = text.bytes().take_while(|&b| b == b'#').count();
    if !text[hashes..].starts_with('"') {
        return hashes;
    }
    let multiline = text[hashes..].starts_with("\"\"\"")
        && text[hashes + 3..].chars().next().is_some_and(is_newline);
    let mut index = hashes + if multiline { 3 } else { 1 };
    if hashes == 0 {
        while index < text.len() {
            let c = text[index..]
                .chars()
                .next()
                .expect("index is on a char boundary");
            if c == '\\' {
                index = escaped_end(text, index);
            } else if multiline && text[index..].starts_with("\"\"\"") {
                return index + 3;
            } else if !multiline && c == '"' {
                return index + 1;
            } else if !multiline && is_newline(c) {
                return index;
            } else {
                index += c.len_utf8();
            }
        }
        return text.len();
    }
    let closing = if multiline { "\"\"\"" } else { "\"" };
    while index < text.len() {
        if text[index..].starts_with(closing) {
            let after = index + closing.len();
            if has_hashes(text, after, hashes) {
                return after + hashes;
            }
        }
        let c = text[index..]
            .chars()
            .next()
            .expect("index is on a char boundary");
        index += c.len_utf8();
    }
    text.len()
}

fn escaped_end(text: &str, backslash: usize) -> usize {
    let mut index = backslash + 1;
    let Some(c) = text[index..].chars().next() else {
        return index;
    };
    if c.is_whitespace() || is_newline(c) {
        while index < text.len() {
            let c = text[index..]
                .chars()
                .next()
                .expect("index is on a char boundary");
            if !c.is_whitespace() && !is_newline(c) {
                break;
            }
            index += c.len_utf8();
        }
        return index;
    }
    index + c.len_utf8()
}

fn has_hashes(text: &str, index: usize, count: usize) -> bool {
    text.len() >= index + count
        && text.as_bytes()[index..index + count]
            .iter()
            .all(|&b| b == b'#')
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

    #[test]
    fn a_slashdashed_entry_does_not_break_the_parent_when_it_gains_children() {
        let mut doc = doc("settings /- old\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(!text.contains("/-"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
        assert_eq!(
            parsed.nodes()[0].children().unwrap().nodes()[0]
                .name()
                .value(),
            "rename",
            "{text}"
        );
        assert_eq!(parsed.nodes()[1].name().value(), "x", "{text}");
    }

    #[test]
    fn a_slashdashed_entry_keeps_the_terminator_comment() {
        let mut doc = doc("settings /- old // keep\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(text.contains("// keep"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_line_comment_inside_a_slashdash_is_kept() {
        let mut doc = doc("settings /- // keep\n old\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(text.contains("// keep"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_line_comment_inside_a_slashdashed_block_moves_to_the_parent_leading() {
        let mut doc = doc("settings /- { // keep\n old\n};\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(text.contains("// keep"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
        assert_eq!(parsed.nodes()[0].name().value(), "settings", "{text}");
        assert_eq!(parsed.nodes()[1].name().value(), "x", "{text}");
    }

    #[test]
    fn a_slashdashed_child_block_does_not_break_the_parent_when_it_gains_children() {
        let mut doc = doc("settings /- { old }\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_slashdashed_quoted_value_is_dropped_whole() {
        let mut doc = doc("settings /- \"a /* b\"\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(!text.contains("/*"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_slashdashed_raw_string_is_dropped_whole() {
        let mut doc = doc("settings /- #\"a // b\"#\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(!text.contains("// b"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_slashdashed_escaped_crlf_string_is_dropped_whole() {
        let mut doc = doc("settings /- \"a\\\r\n /* b\"\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(!text.contains("/* b"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_slashdashed_single_line_raw_string_keeps_the_following_comment() {
        let mut doc = doc("settings /- #\"\"\"a\"# /* keep */\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(text.contains("/* keep */"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_line_continuation_before_the_terminator_survives_children() {
        let mut doc = doc("settings \\\n;\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        assert!(text.contains("\\\n"), "{text}");
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
    }

    #[test]
    fn a_slashdashed_block_before_a_semicolon_does_not_break_the_parent_when_it_gains_children() {
        let mut doc = doc("settings /- {\n old\n};\nx\n");
        write_child(&mut doc, "settings", "rename", "rename \"f3\"");
        let text = doc.to_string();
        let parsed: KdlDocument = text.parse().expect("the result parses");
        assert_eq!(parsed.nodes().len(), 2, "{text}");
        assert_eq!(
            parsed.nodes()[0].children().unwrap().nodes()[0]
                .name()
                .value(),
            "rename",
            "{text}"
        );
        assert_eq!(parsed.nodes()[1].name().value(), "x", "{text}");
    }
}
