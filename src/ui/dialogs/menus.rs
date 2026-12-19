use crate::app::App;
use crate::icons;
use crate::keybinds::Action;
use rune::{El, PointerPress, el};
use rune_kit::{Kit, MenuEntry, MenuItem, context_menu, glyphs};
use rune_theme_opencode as theme;

pub(crate) fn place_menu(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(open) = &s.place_menu else {
        return;
    };
    let Some(place) = s.places.get(&open.id) else {
        return;
    };
    let name = place.name.clone();
    // A volume opens at its drive's mountpoint, and its mount state comes from the drive
    // list: an unmounted volume has nothing to reveal until its row is clicked to mount it.
    let live = s.place_live_path(place);
    let drive = if place.is_volume() {
        s.drives.find(&place.id)
    } else {
        None
    };
    let mounted = drive.and_then(|drive| drive.path());
    let can_reveal = match drive {
        Some(_) => mounted.is_some_and(|path| path.parent().is_some()),
        None => live.parent().is_some(),
    };
    let busy = drive.is_some_and(|drive| s.drives.busy(&drive.id).is_some());
    let mut menu = context_menu("place-menu", el(), Some(open.press))
        .label("Sidebar place actions")
        .min_width(220.0)
        .item(
            MenuItem::new("Show in Folder")
                .icon(&glyphs::FOLDER)
                .disabled(!can_reveal)
                .on_select(|s: &mut App| s.reveal_menu_place()),
        );
    if mounted.is_some() {
        menu = menu.item(
            MenuItem::new(format!("Eject “{name}”"))
                .icon(&icons::EJECT)
                .disabled(busy)
                .on_select(|s: &mut App| s.eject_menu_place()),
        );
    }
    menu = menu
        .separator()
        .item(
            MenuItem::new("Edit Name…")
                .icon(&theme::icons::EDIT)
                .on_select(|s: &mut App| s.begin_menu_place_rename()),
        )
        .item(
            MenuItem::new("Rename on Disk…")
                .icon(&glyphs::FOLDER)
                // The home folder itself is not renamed from a sidebar menu: a misclick
                // there renames the folder everything else lives under. A volume's
                // folder belongs to its drive, and the temp folder to the system.
                .disabled(
                    place.is_volume()
                        || place.id == "temp"
                        || place.path.file_name().is_none()
                        || crate::app::is_home_path(&place.path),
                )
                .on_select(|s: &mut App| s.begin_menu_place_rename_on_disk()),
        )
        .item(
            MenuItem::new("Remove from Sidebar")
                .icon(&theme::icons::TRASH)
                .on_select(|s: &mut App| s.remove_menu_place()),
        );
    menu.on_close(|s: &mut App| s.close_place_menu())
        .build(k, layers);
}

/// The menu behind a right click on a mounted drive row: show its folder, eject it, or
/// start a shell there. An unmounted drive gets no menu — pressing its row mounts it — and
/// a picker gets no drive menu either.
pub(crate) fn drive_menu(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(open) = &s.drive_menu else {
        return;
    };
    let Some(drive) = s.drives.find(&open.id) else {
        return;
    };
    // A drive that lost its mountpoint has no menu to offer: `close_stale_drive_menu` drops
    // the open menu once the probe sees the change, and this guard keeps a stale one from
    // drawing in between. Both Eject and Open Terminal Here need a live mountpoint.
    if !drive.is_mounted() {
        return;
    }
    let name = drive.name.clone();
    let busy = s.drives.busy(&drive.id).is_some();
    let can_reveal = drive
        .mountpoint
        .as_deref()
        .is_some_and(|path| path.parent().is_some());
    let menu = context_menu("drive-menu", el(), Some(open.press))
        .label("Drive actions")
        .min_width(220.0)
        .item(
            MenuItem::new("Show in Folder")
                .icon(&glyphs::FOLDER)
                .disabled(!can_reveal)
                .on_select(|s: &mut App| s.reveal_menu_drive()),
        )
        .separator()
        .item(
            MenuItem::new(format!("Eject “{name}”"))
                .icon(&icons::EJECT)
                .disabled(busy)
                .on_select(|s: &mut App| s.eject_menu_drive()),
        )
        .item(
            MenuItem::new("Open Terminal Here")
                .icon(&icons::TERMINAL)
                .disabled(busy)
                .on_select(|s: &mut App| s.open_terminal_menu_drive()),
        );
    menu.on_close(|s: &mut App| s.close_drive_menu())
        .build(k, layers);
}

/// The menu behind a right click on the header: which columns the list keeps.
///
/// Name is always there, since a list of rows with no names says nothing.
pub(crate) fn header_menu(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(at) = s.header_menu else {
        return;
    };
    let column = |on: bool, label: &str| MenuItem::new(label).checked(on);
    context_menu("header-menu", el(), Some(at))
        .label("View Options")
        .min_width(200.0)
        .item(
            column(s.config.show_kind, "Kind Column").on_select(|s: &mut App| {
                s.close_header_menu();
                s.toggle_setting(crate::settings::Setting::ShowKind);
            }),
        )
        .item(
            column(s.config.show_size, "Size Column").on_select(|s: &mut App| {
                s.close_header_menu();
                s.toggle_setting(crate::settings::Setting::ShowSize);
            }),
        )
        .item(
            column(s.config.show_modified, "Date Modified Column").on_select(|s: &mut App| {
                s.close_header_menu();
                s.toggle_setting(crate::settings::Setting::ShowModified);
            }),
        )
        .separator()
        .item(
            column(s.config.folders_first, "Folders First")
                .shortcut(s.keybinds.menu_label(Action::ToggleFoldersFirst))
                .on_select(|s: &mut App| {
                    s.close_header_menu();
                    s.toggle_setting(crate::settings::Setting::FoldersFirst);
                }),
        )
        .on_close(|s: &mut App| s.close_header_menu())
        .build(k, layers);
}

/// The menu behind a right click that landed past the last row: what the folder itself offers.
pub(crate) fn empty_menu(s: &App, k: &Kit, layers: &mut Vec<El>) {
    let Some(at) = s.empty_menu else {
        return;
    };
    let any = !s.listing.is_empty();
    // A picker only looks: the folder actions that would make, paste or remember something are
    // left out, and what stays is the browsing a dialog still does.
    let picker = s.pick.is_some();
    let archived = s.in_archive();
    let mut menu = context_menu("empty-menu", el(), Some(at))
        .label("Folder actions")
        .min_width(220.0);
    if !picker {
        menu = menu
            .item(
                MenuItem::new("New Folder")
                    .icon(&icons::FOLDER_PLUS)
                    .disabled(archived)
                    .shortcut(s.keybinds.menu_label(Action::NewFolder))
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_empty_menu();
                        s.new_folder(tx);
                    }),
            )
            .item(
                MenuItem::new("New File")
                    .icon(&glyphs::FILE)
                    .disabled(archived)
                    .shortcut(s.keybinds.menu_label(Action::NewFile))
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_empty_menu();
                        s.new_file(tx);
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Paste")
                    .icon(&icons::CLIPBOARD)
                    .disabled(archived)
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_empty_menu();
                        s.paste_here(tx);
                    }),
            )
            .separator();
    }
    menu = menu
        .item(
            MenuItem::new("Select All")
                .icon(&icons::CHECK_SQUARE)
                .shortcut(s.keybinds.menu_label(Action::SelectAll))
                .disabled(!any)
                .on_select(|s: &mut App| {
                    s.close_empty_menu();
                    s.select_all();
                }),
        )
        .item(
            MenuItem::new("Refresh")
                .icon(&icons::REFRESH)
                .shortcut(s.keybinds.menu_label(Action::Refresh))
                .on_select(|s: &mut App| {
                    s.close_empty_menu();
                    s.refresh();
                }),
        )
        .separator()
        .item(
            MenuItem::new(if s.show_hidden {
                "Hide Hidden Files"
            } else {
                "Show Hidden Files"
            })
            .icon(k.glyph.eye)
            .shortcut(s.keybinds.menu_label(Action::ToggleHidden))
            .on_select(|s: &mut App| {
                s.close_empty_menu();
                s.toggle_hidden();
            }),
        );
    if !picker {
        menu = menu
            .item(
                MenuItem::new("Open Terminal Here")
                    .icon(&icons::TERMINAL)
                    .disabled(s.in_archive() || !crate::vfs::is_dir(&s.cwd))
                    .on_select(|s: &mut App| {
                        s.close_empty_menu();
                        s.open_terminal_here();
                    }),
            )
            .item(
                MenuItem::new("Add This Folder to the Sidebar")
                    .icon(&icons::FOLDER_PLUS)
                    .shortcut(s.keybinds.menu_label(Action::AddPlace))
                    .on_select(|s: &mut App| {
                        s.close_empty_menu();
                        s.add_current_place();
                    }),
            );
    }
    if !picker && !archived && s.config.nautilus_extensions && !s.nautilus.items().is_empty() {
        menu = menu.separator();
        for item in s.nautilus.items() {
            menu = menu.item(nautilus_item(item, true));
        }
    }
    menu.on_close(|s: &mut App| s.close_empty_menu())
        .build(k, layers);
}

/// One extension or Scripts item, with its submenu kept as a submenu. `empty` says which menu
/// is closing so activating an item clears the one it was opened from.
fn nautilus_item(item: &crate::nautilus::Item, empty: bool) -> MenuItem {
    let icon = if item.children.is_empty() {
        &glyphs::FILE
    } else {
        &glyphs::FOLDER
    };
    let mut entry = MenuItem::new(item.label.clone())
        .icon(icon)
        .disabled(!item.sensitive);
    if item.children.is_empty() {
        let index = item.index;
        entry = entry.on_select(move |s: &mut App| {
            // Activate while this menu is the loaded one, then close it.
            s.activate_nautilus(index);
            if empty {
                s.close_empty_menu();
            } else {
                s.close_menu();
            }
        });
    } else {
        let children: Vec<MenuEntry> = item
            .children
            .iter()
            .map(|child| MenuEntry::item(nautilus_item(child, empty)))
            .collect();
        entry = entry.submenu(children, false);
    }
    entry
}

pub(crate) fn row_menu(s: &App, k: &Kit, at: PointerPress, layers: &mut Vec<El>) {
    let count = s.selection_len();
    let many = count > 1;
    // An archive is read-only: its mutating items are disabled here as the palette disables
    // the same commands, instead of offering them and failing at the click.
    let archived = s.in_archive();
    // The one selected folder, when there is exactly one: it takes a New Folder of its own
    // and a place in the sidebar from this menu.
    let single_dir = if count == 1 && !archived {
        s.listing
            .focused()
            .and_then(|id| s.listing.find(id))
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
    } else {
        None
    };
    let single_id = if single_dir.is_some() {
        s.listing.focused().map(str::to_owned)
    } else {
        None
    };
    // A picker changes nothing on disk: opening and copying stay, while renaming,
    // moving, trashing and pasting are left out.
    let picker = s.pick.is_some();
    let mut menu = context_menu("row-menu", el(), Some(at))
        .label("File actions")
        .min_width(240.0)
        .item(
            MenuItem::new("Open")
                .icon(&glyphs::FILE)
                .on_select(|s: &mut App| {
                    s.close_menu();
                    s.open_selected();
                }),
        );
    if !picker {
        // A picker draws no terminal pane, so a shell started here would run where nobody can
        // see it. The browser keeps it above the first separator, where it always was.
        menu = menu
            .item(
                MenuItem::new("Open Terminal Here")
                    .icon(&icons::TERMINAL)
                    .disabled(archived)
                    .on_select(|s: &mut App| {
                        s.close_menu();
                        s.open_terminal_in_selection();
                    }),
            )
            .separator()
            .item(
                MenuItem::new(if many {
                    format!("Rename {count} Items…")
                } else {
                    "Rename…".to_owned()
                })
                .icon(&theme::icons::EDIT)
                .disabled(archived)
                .shortcut(s.keybinds.menu_label(Action::Rename))
                .on_select(|s: &mut App| {
                    s.close_menu();
                    s.begin_rename();
                }),
            )
            .item(
                MenuItem::new(if many {
                    format!("Move {count} Items to Folder…")
                } else {
                    "Move to Folder…".to_owned()
                })
                .icon(&glyphs::FOLDER)
                .disabled(archived)
                .shortcut(s.keybinds.menu_label(Action::Move))
                .on_select(|s: &mut App| {
                    s.close_menu();
                    s.begin_move();
                }),
            )
            .separator()
            .item(
                // A browser tab has no Trash: trashing there deletes for good, so the item
                // says so, as the trash sheet does.
                MenuItem::new(if cfg!(target_arch = "wasm32") {
                    if many {
                        format!("Delete {count} Items Permanently")
                    } else {
                        "Delete Permanently".to_owned()
                    }
                } else if many {
                    format!("Move {count} Items to Trash")
                } else {
                    "Move to Trash".to_owned()
                })
                .icon(&theme::icons::TRASH)
                .danger(true)
                .disabled(archived)
                .shortcut(s.keybinds.menu_label(Action::Trash))
                .on_select(|s: &mut App| {
                    s.close_menu();
                    s.begin_trash();
                }),
            )
            .item(
                MenuItem::new(if many {
                    format!("Delete {count} Items Permanently")
                } else {
                    "Delete Permanently".to_owned()
                })
                .icon(&theme::icons::WARNING)
                .danger(true)
                .disabled(archived)
                .shortcut(s.keybinds.menu_label(Action::Delete))
                .on_select(|s: &mut App| {
                    s.close_menu();
                    s.begin_delete();
                }),
            )
            .item(
                MenuItem::new("Copy")
                    .icon(&theme::icons::COPY)
                    .disabled(archived)
                    .shortcut(s.keybinds.menu_label(Action::Copy))
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_menu();
                        s.copy_selection(false, tx);
                    }),
            )
            .item(
                MenuItem::new("Cut")
                    .icon(&icons::SCISSORS)
                    .disabled(archived)
                    .shortcut(s.keybinds.menu_label(Action::Cut))
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_menu();
                        s.copy_selection(true, tx);
                    }),
            )
            .item(
                MenuItem::new("Paste")
                    .icon(&icons::CLIPBOARD)
                    .shortcut(s.keybinds.menu_label(Action::Paste))
                    .disabled(archived)
                    .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                        s.close_menu();
                        s.paste(tx);
                    }),
            )
            .item(
                MenuItem::new("Duplicate")
                    .icon(&theme::icons::OUTLINE_COPY)
                    .disabled(archived)
                    .shortcut(s.keybinds.menu_label(Action::Duplicate))
                    .on_select(|s: &mut App| {
                        s.close_menu();
                        s.duplicate_selection();
                    }),
            );
        // Inside an archive the one write on offer is out of it: Extract stands where the
        // disabled mutations are, so the menu still answers "how do I change this?" — by
        // taking a copy out.
        if archived && count > 0 {
            menu = menu.item(
                MenuItem::new("Extract…")
                    .icon(&glyphs::FOLDER_OPEN)
                    .shortcut(s.keybinds.menu_label(Action::Extract))
                    .on_select(|s: &mut App| {
                        s.close_menu();
                        s.begin_extract();
                    }),
            );
        }
    }
    menu = menu.item(
        MenuItem::new("Copy Path")
            .icon(&icons::CLIPBOARD)
            .shortcut(s.keybinds.menu_label(Action::CopyPath))
            .disabled(count == 0)
            .on_select_tx(|s: &mut App, tx: &mut rune::Tx| {
                s.close_menu();
                s.copy_paths(tx);
            }),
    );
    // One folder chosen: make a folder in it, or remember it in the sidebar — the two things
    // a folder row is most often right-clicked for, neither of which the menu offered (the
    // empty-space menu has both, for the folder on screen). They stand last so every other
    // item keeps its place.
    if !picker && let (Some(dir), Some(id)) = (single_dir, single_id) {
        menu = menu
            .item(
                MenuItem::new("New Folder")
                    .icon(&icons::FOLDER_PLUS)
                    .on_select_tx(move |s: &mut App, tx: &mut rune::Tx| {
                        s.close_menu();
                        s.new_folder_in(dir.clone(), tx);
                    }),
            )
            // No shortcut is drawn: this item adds the selected folder, while the
            // AddPlace chord adds the folder on screen, so the chord is not this item's.
            .item(
                MenuItem::new("Add This Folder to the Sidebar")
                    .icon(&icons::FOLDER_PLUS)
                    .on_select(move |s: &mut App| {
                        s.close_menu();
                        let at = s.places.places(crate::places::Section::Favourites).len();
                        s.add_places(
                            crate::places::Section::Favourites,
                            at,
                            std::slice::from_ref(&id),
                        );
                    }),
            );
    }
    if !picker && !archived && s.config.nautilus_extensions && !s.nautilus.items().is_empty() {
        menu = menu.separator();
        for item in s.nautilus.items() {
            menu = menu.item(nautilus_item(item, false));
        }
    }
    menu.on_close(|s: &mut App| s.close_menu()).build(k, layers);
}
