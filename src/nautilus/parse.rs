use std::collections::HashMap;
use std::path::PathBuf;

use super::model::{Column, Item};

/// One line per item, in preorder: `extension TAB depth TAB name TAB label TAB sensitive`.
/// The last field is `0` for an item the extension disabled; an older host leaves it out, and
/// those items are enabled. Deeper lines belong to the item before them.
pub(super) fn parse(text: &str) -> Vec<Item> {
    let mut flat = Vec::new();
    let mut index = 0;
    for line in text.lines() {
        let mut fields = line.splitn(5, '\t');
        let (Some(extension), Some(depth), Some(name), Some(label)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(depth) = depth.trim().parse::<usize>() else {
            continue;
        };
        let (extension, name, label) = (extension.trim(), name.trim(), label.trim());
        if extension.is_empty() || name.is_empty() || label.is_empty() {
            continue;
        }
        let sensitive = fields.next().is_none_or(|field| field.trim() != "0");
        flat.push((
            depth,
            Item {
                extension: PathBuf::from(extension),
                name: name.to_owned(),
                label: label.to_owned(),
                sensitive,
                script: None,
                index,
                children: Vec::new(),
            },
        ));
        index += 1;
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(usize, Item)> = Vec::new();
    for (depth, mut item) in flat.into_iter().rev() {
        while stack.last().is_some_and(|(deeper, _)| *deeper > depth) {
            let (_, child) = stack.pop().expect("the stack is not empty");
            item.children.push(child);
        }
        if depth == 0 {
            roots.push(item);
        } else {
            stack.push((depth, item));
        }
    }
    roots.reverse();
    roots
}

/// `extension TAB name TAB label TAB attribute`, one per extension column.
pub(super) fn parse_columns(text: &str) -> Vec<Column> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let _extension = fields.next()?;
            let name = fields.next()?.trim();
            let label = fields.next()?.trim();
            let attribute = fields.next()?.trim();
            if attribute.is_empty() {
                return None;
            }
            Some(Column {
                name: name.to_owned(),
                label: if label.is_empty() {
                    name.to_owned()
                } else {
                    label.to_owned()
                },
                attribute: attribute.to_owned(),
            })
        })
        .collect()
}

/// `path TAB attribute TAB value`, one per value an InfoProvider set.
pub(super) fn parse_attributes(text: &str) -> HashMap<PathBuf, HashMap<String, String>> {
    let mut values: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(path), Some(attribute), Some(value)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (path, attribute, value) = (path.trim(), attribute.trim(), value.trim());
        if path.is_empty() || attribute.is_empty() {
            continue;
        }
        values
            .entry(PathBuf::from(path))
            .or_default()
            .insert(attribute.to_owned(), value.to_owned());
    }
    values
}
