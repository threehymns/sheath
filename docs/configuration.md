# Configuration

This reference lives beside the README; see [the README](../README.md) for the app itself.

The settings, rules and keybinds are KDL files in one config folder:

- Linux: `$XDG_CONFIG_HOME/sheath` (`~/.config/sheath` by default)
- macOS: `~/Library/Application Support/Sheath`
- Windows: `%APPDATA%\Sheath`
- Any platform: `$SHEATH_CONFIG_DIR` overrides the others

The folder also holds `sheath.log`. A frame that takes longer than a quarter of a second — the
window stopped responding — appends a line with the time and the folder on screen, and prints
the same line to stderr. A frame still stuck twenty seconds in writes its line while it is
stuck, so a window that has to be force-quit still leaves one behind. It is what to include when a
freeze needs looking at.

`config.kdl` holds the browser settings, all of which the settings panel can also change:

```kdl
settings {
    show-hidden #false
    inspector #true
    grid #false
    zebra-stripes #true
    folders-first #true
    confirm-trash #true
    confirm-delete #true
    show-kind #true
    show-size #true
    show-modified #true
    show-thumbnails #true
    system-icons #false
    nautilus-extensions #false
}
```

`grid` shows the folder as tiles instead of a table of rows, with the same sort controls in a
bar of the header's height, and is also the toolbar's layout button. `zebra-stripes` alternates
row backgrounds in the list layout. `show-thumbnails` draws a
picture for each image, falling back to the file icon. `system-icons` draws folders and files
with the desktop's own icons.
`nautilus-extensions` (Linux only, off by default) offers the menu items of the Python Nautilus
extensions the machine already has, read from the folders nautilus-python loads them from:
`$XDG_DATA_HOME/nautilus-python/extensions` (usually `~/.local/share/nautilus-python/extensions`)
and the same folder under each `$XDG_DATA_DIRS` entry. The extensions need `python3`; Sheath
imports the Python scripts directly and does not load native `.so` extension modules, so only
Python ones appear. Columns an extension adds are shown in the list, with the values its file
info provides; an info provider that answers asynchronously is waited for, and what it set is
read when it completes. An extension that announces changed items through
`emit_items_updated_signal` refreshes the open menu. Extensions run as your user inside
Sheath's Python host, with the same access as Sheath, so only enable this setting when you
trust the installed extensions and `python3`. Sheath starts Python in isolated mode, so the
launch folder and `PYTHONPATH` are not on `sys.path` and user site-packages are skipped; the
host also drops the launch folder before loading extension code. Extensions still load from
the nautilus-python extension folders, and an action runs on the same provider instance that
offered it.

Executables in `$XDG_DATA_HOME/nautilus/scripts` (usually `~/.local/share/nautilus/scripts`)
are offered in a Scripts submenu, and its subfolders become submenus of their own. Each runs
from the folder the menu was opened in, with the selected files as arguments (relative to that
folder when they are inside it) and `NAUTILUS_SCRIPT_SELECTED_FILE_PATHS`,
`NAUTILUS_SCRIPT_SELECTED_URIS` and `NAUTILUS_SCRIPT_CURRENT_URI` set to their absolute paths
and URIs.
`folders-first` keeps folders
above files, `confirm-trash` asks before trashing, and `confirm-delete` asks
before deleting something for good. `show-kind`, `show-size` and `show-modified` keep or drop
those columns.

`config.kdl` also holds folder and entry rules, as top-level nodes beside `settings`, in file
order:

```kdl
// How a folder presents its own listing.
folder-rule "projects" {
    match path="~/Projects/**"
    layout grid
    sort modified
    direction descending
}

// A crowded folder switches itself.
folder-rule "downloads" {
    match path="~/Downloads" min-items=20
    layout list
}

// One entry's presence, wherever it is listed.
entry-rule "config" {
    match path="~/.config"
    hidden #false
}
```

A `folder-rule` sets `layout` (`list`, `grid`), `sort` (`name`, `kind`, `size`, `modified`), `direction`
(`ascending`, `descending`) and `show-hidden`; an `entry-rule` sets `hidden`. Any property takes
`inherit` to undo what an earlier rule said.

`match` and `exclude` take globs: `path` for a folder or an entry, `name`, `kind` (`file`,
`folder`) and `extension` for entries, and `min-items`/`max-items` for folders. Several `match`
nodes OR together, the keys inside one AND, and any matching `exclude` vetoes the rule; a rule
with no `match` matches everything. Matching is case-sensitive, `~` expands to home, and both
`/` and `\` separate segments, so a file of rules works on every platform.

Every matching rule applies in file order, later rules winning property by property. Rules
outrank what a folder remembers, which outranks `settings`; a change made from the toolbar in
a ruled folder lasts until you leave. `config.kdl` is watched, so an edit in a text editor
reaches the open window. A file that does not parse leaves the last good rules in place, shows
the error in the Rules tab, and is never written back.

Settings > Rules has a section per kind, each listing its rules in file order: Add Rule opens a
form on a new rule — started from the folder on screen and its layout, or from the entry selected
in the browser — and Save writes it after the last rule of its kind, so the file keeps one block
per kind. Drag a rule to reorder it within its section, or delete it. Edit opens that rule as a form holding everything the
file can say: its name, each `match` and `exclude` with every key, and each property,
`inherit` included. `Save This Layout as a Rule`, `Always Show This Entry`
and `Always Hide This Entry` write a rule for what is on screen, and `Show All Rules` and the
two `View Rules for …` commands find the rule behind it, saying so when nothing matches.

`keybinds.kdl` holds the shortcuts. Delete the file, or press Restore Defaults in Settings, to
get the defaults back:

```kdl
keybinds {
    open-settings ctrl+comma
    back ctrl+bracketleft
    rename f5
    move ""
}
```

An empty chord clears the shortcut. Chords are `ctrl`, `alt`, `shift` and `super`, then a key
name, written the way Rune's shortcuts read them, so the file can be edited by hand. The
command names are `command-bar`, `focus-search`, `open-settings`, `back`, `forward`,
`enclosing-folder`, `go-to-folder`,
`refresh`, `new-folder`, `new-file`, `toggle-hidden`, `rename`, `move`, `trash`, `copy`,
`copy-path`, `cut`, `paste`, `delete`,
`duplicate`, `select-all`, `deselect-all`, `invert-selection`, `open-terminal`,
`add-place`, `make-alias`, `extract`, `toggle-layout`, `toggle-inspector`,
`toggle-folders-first`,
`view-folder-rules`, `view-entry-rules`, `save-layout-rule`, `show-entry`,
`hide-entry` and `pick-rule`. The rule commands start with no chord. Recording a chord in
Settings > Keybinds is easier, and it refuses a chord another command already uses.
`keybinds.kdl` is watched, so a new chord works without a restart.

Each folder also remembers the layout and sort it was left in, in a file of its own outside the
config folder:

- Linux: `$XDG_STATE_HOME/sheath/views.kdl` (`~/.local/state/sheath` by default)
- macOS: `~/Library/Application Support/Sheath/State/views.kdl`
- Windows: `%LOCALAPPDATA%\Sheath\views.kdl`
- Any platform: `$SHEATH_STATE_DIR` overrides the folder

`views.kdl` is machine-owned and safe to delete: it forgets the remembered folders and nothing
else, and a damaged file is ignored.

Beside it, `session.kdl` holds the folder the window was last in, so a launch that names no path
reopens there; a folder or file on the command line still wins. It is machine-owned and safe to
delete too.

The sidebar's places are kept in `places.kdl` beside it. The file is written when a place is
dragged, and its order is the order the sidebar shows:

```kdl
favourites {
    place "home"
    place "downloads"
    place "folder:/home/me/Projects" name="Projects" path="/home/me/Projects"
}

locations {
    place "root"
    place "temp"
    place "volume:1A2B-3C4D" name="Backup" path="/run/media/me/Backup"
}
```

A place is its `id`, never its position: `home`, `desktop`, `documents`, `downloads`,
`pictures`, `root` and `temp` follow the machine (`path` overrides where one opens),
`folder:<path>` is a folder of your own, and `file:<path>` is one of your files, which opens
its folder with the file selected. `name` overrides the label; a missing one is the folder's or
file's own name. Dragging a folder or file from the list onto a place moves it inside that
folder (or copies it there when the place is on another volume; a mounted drive copies by
default, too). The modifier keys override either default before the volumes have their say:
holding the copy modifier (Ctrl, or Option on macOS) copies, and holding the move modifier
(Shift, or Command on macOS) moves — so a mounted drive moves its files when the move
modifier is held, drive default notwithstanding. Dropping it between places inserts it there in the section, without moving anything
and with a preview of the landing spot. `volume:<id>` names a drive the sidebar detected, and a
place whose folder is not there — an unmounted drive, a deleted folder — keeps its row in the
file and comes back with the folder. Right-clicking a place opens its menu: open
it, show it in its folder, edit the name it shows, rename the folder or file on disk, or remove
it. The sidebar's name belongs to the sidebar alone; renaming on disk moves both the item and
the place that points at it. A removed place keeps its row in the
file with `hidden #true`, and dragging its folder back restores that same row. Built-in places the file leaves out are added at the end of their
section, and top-level nodes the app does not know are written back untouched. Like
`views.kdl`, the file is machine-owned and safe to delete: the sidebar goes back to its
built-in places.

The sidebar also shows a **Drives** section of its own, after the places. It is never written to
`places.kdl`: it lists the external drives the machine reports. A mounted drive carries an
unmount button at the left of its row. On Linux and macOS a drive that is plugged in but not
mounted is listed too, and clicking it mounts it and opens it. Windows mounts a removable
volume itself and gives it a drive letter as soon as it is plugged in, so there every row is
already mounted and its button is the drive's Eject. The list refreshes every few seconds, so a
drive plugged in later appears without a restart.
