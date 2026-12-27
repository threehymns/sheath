use crate::app::App;
use crate::drives::{Drive, DriveAction};
use crate::keybinds::Action;
use crate::places::{Place, Section};
use rune::{El, Tx, el, icon};
use rune_kit::shell::Reorder;
use rune_kit::{
    ControlSize, IconButton, IconButtonVariant, Kit, Sidebar, SidebarRow, SidebarSection, Spinner,
};
use rune_theme_opencode as theme;
use std::path::{Path, PathBuf};

/// What one sidebar build learned about a place from a single stat of where it opens now:
/// whether its row shows, and the folder it opens (itself when it is a folder, else the
/// folder holding it, so a file place opens its folder).
struct PlaceProbe {
    visible: bool,
    live: PathBuf,
    folder: PathBuf,
}

/// Probes one place: the one `metadata` of its live path answers both questions the
/// build asks of every row — [`Place::is_available_on`]'s stored-path existence (the live
/// path is the stored path whenever that fallback applies: a listed volume is visible
/// whatever the stat says, and an unlisted or unmounted one opens where it is stored) and
/// the folder a file place opens.
///
/// The stat's answer is cached in the app by live path for
/// [`PLACE_PROBE_TTL`](crate::app::PLACE_PROBE_TTL) (~1s), so the frames a search
/// keystroke, a drag or a terminal chunk asks for in between stat nothing: a sleeping or
/// network place otherwise blocks the UI thread on its timeout every frame. A folder
/// recreated while the app runs brings its builtin's row back within the TTL rather than
/// on the next frame, and a places or drives change clears the cache at once (see
/// `App::save_places` and the drives poll), so an edit or a remount never waits it out.
fn probe_place(s: &App, place: &Place) -> PlaceProbe {
    let live = s.place_live_path(place);
    if place.hidden {
        // A hidden place is never drawn nor a current candidate, so it needs no stat and
        // its folder is never read.
        return PlaceProbe {
            visible: false,
            live: live.clone(),
            folder: live,
        };
    }
    let now = std::time::Instant::now();
    let cached = s
        .place_probes
        .borrow()
        .get(&live)
        .filter(|entry| entry.until > now)
        .map(|entry| (entry.exists, entry.folder.clone()));
    let (exists, folder) = match cached {
        Some(hit) => hit,
        None => {
            let meta = crate::vfs::metadata(&live);
            let folder = match &meta {
                Ok(meta) if meta.is_dir() => live.clone(),
                _ => live
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| live.clone()),
            };
            let exists = meta.is_ok();
            let mut cache = s.place_probes.borrow_mut();
            let now = std::time::Instant::now();
            // Expired entries for places no longer drawn leave with the next miss, so the
            // cache holds at most the places probed within one TTL.
            cache.retain(|_, entry| entry.until > now);
            cache.insert(
                live.clone(),
                crate::app::CachedPlaceProbe {
                    exists,
                    folder: folder.clone(),
                    until: now + crate::app::PLACE_PROBE_TTL,
                },
            );
            (exists, folder)
        }
    };
    // A listed volume's place row shows whatever the stat said, so that half of visibility
    // is read from the drive list every build — it needs no stat and no cache invalidation
    // of its own (a drives change still clears the cache, above).
    let visible = (place.is_volume() && s.drives.find(&place.id).is_some()) || exists;
    PlaceProbe {
        visible,
        live,
        folder,
    }
}

pub(super) fn sidebar(s: &App, k: &'static Kit) -> El {
    // One probe per place for the whole build, across both sections: the sections used to
    // re-ask visibility and the opening folder of every place between them, several stats
    // per place per frame.
    let probed: [Vec<PlaceProbe>; 2] = std::array::from_fn(|index| {
        s.places
            .places(Section::ALL[index])
            .iter()
            .map(|place| probe_place(s, place))
            .collect()
    });
    // Every shown place competes, across both sections: a place is current when the folder on
    // screen is inside it and no other place is a closer ancestor of that folder. A volume
    // competes at its drive's mountpoint, not its stored path (the probe's folder).
    let current = closest_ancestor(
        &s.cwd,
        probed
            .iter()
            .flat_map(|section| section.iter())
            .filter(|probe| probe.visible)
            .map(|probe| probe.folder.as_path()),
    );
    let mut sidebar = Sidebar::new()
        .label("Places")
        .inset(10.0)
        .row_gap(1.0)
        .child(place_section(
            s,
            k,
            Section::Favourites,
            &probed[0],
            current,
        ))
        .child(place_section(s, k, Section::Locations, &probed[1], current));
    if !s.drives.is_empty() {
        sidebar = sidebar.child(drives_section(s, k));
    }
    sidebar.footer(settings_button(s, k)).build(k)
}

/// The window's one way into settings, in the footer so it sits in the sidebar's bottom corner.
fn settings_button(s: &App, k: &'static Kit) -> El {
    IconButton::new(&theme::icons::SETTINGS_GEAR)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Settings")
        .help("Settings")
        .shortcut(s.keybinds.accelerator(Action::OpenSettings))
        // A dialog has no settings way in: the command is out of the picker's palette and
        // menu alike, and the sidebar's button is no side door.
        .disabled(s.pick.is_some())
        .on_press(|s: &mut App| s.open_settings())
        .build(k)
        .key("open-settings")
}

/// The folder among `folders` that contains `cwd` most closely: the longest one `cwd` starts
/// with, so nested places highlight the innermost rather than every ancestor.
fn closest_ancestor<'a>(
    cwd: &Path,
    folders: impl IntoIterator<Item = &'a Path>,
) -> Option<&'a Path> {
    folders
        .into_iter()
        .filter(|folder| cwd.starts_with(folder))
        .max_by_key(|folder| folder.components().count())
}

fn place_section(
    s: &App,
    k: &'static Kit,
    section: Section,
    probed: &[PlaceProbe],
    current: Option<&Path>,
) -> El {
    let places = s.places.places(section);
    let count = probed.iter().filter(|probe| probe.visible).count();
    let mut rows = SidebarSection::new(section.title());
    for (index, (place, probe)) in places
        .iter()
        .zip(probed)
        .filter(|(_, probe)| probe.visible)
        .enumerate()
    {
        let is_current = current.is_some_and(|folder| folder == probe.folder.as_path());
        rows = rows.row(place_row(
            s,
            k,
            section,
            index,
            count,
            place,
            &probe.live,
            &probe.folder,
            is_current,
        ));
    }
    rows.build(k)
        .key(format!("places-{}", section.key()))
        .on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
            // The drop indicator reads this, so only a report that changed nothing skips the view.
            if s.sections_at.insert(section, rect) == Some(rect) {
                tx.live_only();
            }
        })
}

/// The drives the machine reports, mounted or not. They are not places, so this section has no
/// reorder and no entry in `places.kdl`.
fn drives_section(s: &App, k: &'static Kit) -> El {
    // A drive is current the same way a place is: the folder on screen inside its mountpoint,
    // with no other mounted drive mounted closer to it.
    let current = closest_ancestor(
        &s.cwd,
        s.drives.drives().iter().filter_map(|drive| drive.path()),
    );
    let mut rows = SidebarSection::new("Drives");
    for drive in s.drives.drives() {
        let is_current = current.is_some_and(|mount| drive.path() == Some(mount));
        rows = rows.row(drive_row(s, k, drive, is_current));
    }
    rows.build(k).key("places-drives")
}

fn drive_row(s: &App, k: &'static Kit, drive: &Drive, is_current: bool) -> El {
    let id = drive.id.clone();
    let open = id.clone();
    let selected = is_current;
    let busy = s.drives.busy(&drive.id);
    let mut row = SidebarRow::new(drive.name.clone());
    row = if let Some(action) = busy {
        // The spinner replaces whatever the row could do until the worker lands. The detail
        // says which command it is, and the row's press is a no-op in `Drives`.
        row.avatar(busy_indicator(k, &drive.id, action, &drive.name))
            .detail(format!("{}…", action.verb()))
    } else if drive.is_mounted() {
        // The unmount button sits in the row's trailing slot, at its end: the kit holds that
        // slot outside its hidden leading slot, so the button is a Tab stop of its own.
        let row = row.icon(&crate::icons::DRIVE);
        // A picker changes nothing: it offers no drive menu, and the row button
        // (guarded to a no-op under pick) is not offered as a Tab stop either.
        if s.pick.is_some() {
            row
        } else {
            row.trailing(unmount_button(k, id.clone(), drive.name.clone()))
        }
    } else {
        row.icon(&crate::icons::DRIVE)
    };
    let highlight = s.drop_drive() == Some(drive.id.as_str())
        || s.ext_drop_drive.as_deref() == Some(drive.id.as_str());
    let mountpoint = drive.mountpoint.clone();
    let layout_id = drive.id.clone();
    let menu_id = drive.id.clone();
    let mut built = row
        .selected(selected || highlight)
        .on_select(move |s: &mut App, _| s.open_drive(&open))
        .build(k)
        .key(format!("drive-{id}"))
        .on_secondary_press(move |s: &mut App, press, _: &mut Tx| {
            s.open_drive_menu(menu_id.clone(), press);
        })
        .on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
            // The drop aim reads this; a report that moved nothing skips the view.
            if !s.set_drive_at(layout_id.clone(), rect, mountpoint.clone()) {
                tx.live_only();
            }
        });
    // A mounted drive takes files dropped from another app onto its row — unless a mount or
    // unmount is already in flight on it.
    if let Some(dest) = &drive.mountpoint
        && busy.is_none()
    {
        let dest = dest.clone();
        let feedback_dest = dest.clone();
        let dest_name = drive.name.clone();
        let hover_id = drive.id.clone();
        built = built
            .on_drop_files(move |s: &mut App, files, tx| s.external_drop_into(files, &dest, tx))
            .accepts_drag(|s: &App, _| s.ext_drag_ok())
            .drop_feedback(move |s: &App, info| {
                s.ext_drop_feedback(info, &feedback_dest, &dest_name, true)
            })
            .on_drop_hover(move |s: &mut App, over, _| s.ext_drive_hover(&hover_id, over));
    }
    built
}

fn busy_indicator(k: &'static Kit, id: &str, action: DriveAction, name: &str) -> El {
    let tip = format!("{} “{name}”…", action.verb());
    el().key(format!("drive-busy-{id}"))
        .size(16.0, 16.0)
        .center()
        .help(tip)
        .child(Spinner::new().size(12.0).color(k.c.icon_muted).build(k))
}

fn unmount_button(k: &'static Kit, id: String, name: String) -> El {
    let key = format!("drive-unmount-{id}");
    let tip = format!("Unmount “{name}”");
    k.interactive(
        el().size(16.0, 16.0).center().child(
            icon(&crate::icons::EJECT, 14.0)
                .color(k.c.icon_muted)
                .a11y_hidden(),
        ),
    )
    .role("button")
    .label(tip.clone())
    .help(tip)
    // A Tab stop of its own: the kit's trailing slot is not hidden from the accessible tree
    // as its avatar slot is, and a control inside a focus-group row is no group item, so Tab
    // visits the button after its row.
    .focusable(true)
    .on_press(move |s: &mut App| s.unmount_drive(&id))
    .key(key)
}

#[allow(clippy::too_many_arguments)]
fn place_row(
    s: &App,
    k: &'static Kit,
    section: Section,
    index: usize,
    count: usize,
    place: &Place,
    live: &Path,
    folder: &Path,
    is_current: bool,
) -> El {
    // A volume opens at its drive's mountpoint, not its stored path; a place that is a file
    // opens its folder, and a drop on it lands there too. Both were probed once for this
    // build (see `probe_place`), so the row asks the disk nothing.
    let target = folder.to_path_buf();
    let id = place.id.clone();
    let open_id = id.clone();
    let menu_id = place.id.clone();
    let highlight = s.drop_place() == Some(place.id.as_str())
        || s.ext_drop_place.as_deref() == Some(place.id.as_str());
    let (drag, access) = match section {
        Section::Favourites => (
            &s.favourites_drag,
            favourites_drag as fn(&mut App) -> &mut Reorder,
        ),
        Section::Locations => (
            &s.locations_drag,
            locations_drag as fn(&mut App) -> &mut Reorder,
        ),
    };
    let mut row = SidebarRow::new(place.name.clone())
        .icon(place.icon)
        .selected(is_current || highlight);
    row = match s.place_rename.as_ref().filter(|rename| rename.id == id) {
        Some(rename) => row.renaming(
            &rename.edit,
            crate::app::place_rename_edit,
            |s: &mut App, _: &mut Tx| s.commit_place_rename(),
            |s: &mut App, _: &mut Tx| s.cancel_place_rename(),
        ),
        None => row
            .on_select(move |s: &mut App, _| s.open_place_by_id(&open_id))
            .reorder(drag, index, count, access, move |s: &mut App, from, to| {
                s.move_place(section, from, to);
            }),
    };
    let dest = target.clone();
    let feedback_dest = dest.clone();
    // A drop on a file place lands in the folder holding it, so the feedback names that
    // folder, not the file place.
    let dest_name = if target.as_path() == live {
        place.name.clone()
    } else {
        target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| target.display().to_string())
    };
    let hover_id = place.id.clone();
    let drop_id = hover_id.clone();
    row.build(k)
        .key(format!("place-{id}"))
        .on_secondary_press(move |s: &mut App, press, _: &mut Tx| {
            s.open_place_menu(menu_id.clone(), press);
        })
        .on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
            // The drop indicator reads this; a report that moved the row commits.
            if !s.set_place_at(id.clone(), rect, target.clone(), section, index) {
                tx.live_only();
            }
        })
        // Files dropped from another app land in the place's folder; the row's edges still
        // insert a place for this app's own icon drag-out — from this window, or from a
        // sibling window whose published paths match — landing on an edge inserts the
        // dragged rows there, as the internal drag does.
        .on_drop_files(move |s: &mut App, files, tx| {
            if s.own_session_for(files)
                && let Some(point) = tx.drop_point()
                && let Some(at) = s.places_at.get(&drop_id).cloned()
            {
                let edge = crate::app::PLACE_EDGE_BAND;
                if point.y < edge || point.y > at.rect[3] - edge {
                    let index = if point.y < at.rect[3] * 0.5 {
                        at.index
                    } else {
                        at.index + 1
                    };
                    if s.own_session() {
                        let ids = s.own_drag_ids();
                        // Nothing was transferred: the moved cleanup must leave the dragged
                        // originals standing, or inserting the place deletes them.
                        if let Some(pressed) = s.own_drag_pressed.clone()
                            && let Some(paths) = s.drag_out_paths(&pressed)
                        {
                            s.record_drop_left(&paths);
                        }
                        s.add_places(at.section, index, &ids);
                    } else {
                        // The drag began in another window: its rows are not in this
                        // listing, so the place is inserted by the dropped paths, and
                        // recording them left is what spares the originals in the
                        // source window's moved cleanup.
                        s.record_drop_left(files);
                        s.add_places_by_paths(at.section, index, files);
                    }
                    return;
                }
            }
            s.external_drop_into(files, &dest, tx)
        })
        .accepts_drag(|s: &App, _| s.ext_drag_ok())
        .drop_feedback(move |s: &App, info| s.ext_place_feedback(info, &feedback_dest, &dest_name))
        .on_drop_hover(move |s: &mut App, over, _| s.ext_place_hover(&hover_id, over))
}

fn favourites_drag(s: &mut App) -> &mut Reorder {
    &mut s.favourites_drag
}

fn locations_drag(s: &mut App) -> &mut Reorder {
    &mut s.locations_drag
}
