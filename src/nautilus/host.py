"""Loads the user's GNOME Files extensions and prints the menu items they offer.

Sheath cannot load a Nautilus extension into its own process: the Python ones are written
against libnautilus-extension and are normally imported by nautilus-python inside GNOME Files.
This script stands in for that loader. It imports each extension from the standard Nautilus
extension folders, asks it for its items, and prints them one per line as

    <extension path> TAB <item name> TAB <label>

With ``activate`` it loads one extension again, finds the item with that name, and calls the
callback behind it. GObject, Gio and the other namespaces come from the system's PyGObject
when it is installed, as it is wherever nautilus-python is; only Nautilus itself is a stand-in,
made of the small objects extensions call. An extension that needs a real GTK window (property
pages, dialogs) fails while loading or while listing its items, is reported on stderr, and is
skipped without taking the other extensions down.
"""

import importlib.util
import inspect
import mimetypes
import os
import sys
import types
import urllib.parse


def _field(text):
    """One protocol field: no tabs or line breaks, so a label cannot forge a column."""
    return " ".join(str(text or "").split())


class File:
    """The Gio.File a FileInfo hands out, with the calls extensions make on it."""

    def __init__(self, path):
        self._path = path

    def get_path(self):
        return self._path

    def get_uri(self):
        return "file://" + urllib.parse.quote(self._path)

    def get_basename(self):
        return os.path.basename(self._path)

    def is_native(self):
        return True

    def get_parent(self):
        parent = os.path.dirname(self._path)
        return File(parent) if parent else None


class FileInfo:
    """A picked file, in the shape a Nautilus menu provider passes around.

    Extensions read a name, a path, a URI, a mime type or whether it is a folder. Anything
    else they ask for answers `None`, which keeps a menu provider that probes an extra API
    from failing the whole listing.
    """

    def __init__(self, path):
        self._path = os.path.abspath(path)

    def get_location(self):
        return File(self._path)

    def get_uri(self):
        return "file://" + urllib.parse.quote(self._path)

    def get_name(self):
        return os.path.basename(self._path.rstrip(os.sep)) or os.sep

    def get_basename(self):
        return self.get_name()

    def is_directory(self):
        return os.path.isdir(self._path)

    def is_gone(self):
        return not os.path.exists(self._path)

    def can_read(self):
        return os.access(self._path, os.R_OK)

    def get_size(self):
        try:
            return os.path.getsize(self._path)
        except OSError:
            return 0

    def get_modification_time(self):
        try:
            return int(os.path.getmtime(self._path))
        except OSError:
            return 0

    def get_mime_type(self):
        if self.is_directory():
            return "inode/directory"
        return mimetypes.guess_type(self._path)[0] or "application/octet-stream"

    def get_parent_info(self):
        parent = os.path.dirname(self._path)
        return FileInfo(parent) if parent else None

    def get_icon_name(self):
        return "folder" if self.is_directory() else "text-x-generic"

    def get_string_attribute(self, _name):
        return ""

    def add_string_attribute(self, _name, _value):
        pass

    def get_emblems(self):
        return []

    def invalidate_extension_info(self):
        pass

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        return lambda *args, **kwargs: None


class MenuItem:
    """A Nautilus menu item: the name and label a menu shows, and the callback it calls."""

    def __init__(self, name=None, label=None, tip=None, icon=None, **kwargs):
        self._name = name or kwargs.get("name") or ""
        self._label = label if label is not None else kwargs.get("label") or ""
        self._tip = tip if tip is not None else kwargs.get("tip") or ""
        self._icon = icon if icon is not None else kwargs.get("icon")
        self._sensitive = True
        self._visible = True
        self._submenu = None
        self._handlers = {}

    def get_name(self):
        return self._name

    def set_name(self, name):
        self._name = name

    def get_label(self):
        return self._label

    def set_label(self, label):
        self._label = label

    def get_tip(self):
        return self._tip

    def set_tip(self, tip):
        self._tip = tip

    def get_icon(self):
        return self._icon

    def set_icon(self, icon):
        self._icon = icon

    def get_sensitive(self):
        return self._sensitive

    def set_sensitive(self, sensitive):
        self._sensitive = sensitive

    def get_visible(self):
        return self._visible

    def set_visible(self, visible):
        self._visible = visible

    def get_submenu(self):
        return self._submenu

    def set_submenu(self, menu):
        self._submenu = menu

    def connect(self, signal, callback, *args):
        self._handlers.setdefault(signal, []).append((callback, args))
        return len(self._handlers[signal])

    def emit(self, signal, *args):
        for callback, extra in self._handlers.get(signal, []):
            callback(self, *args, *extra)


class Menu:
    """A submenu an extension attached to one of its items."""

    def __init__(self, **kwargs):
        self._items = []
        self._name = kwargs.get("name") or ""
        self._label = kwargs.get("label") or ""

    def append_item(self, item):
        self._items.append(item)

    def get_items(self):
        return list(self._items)

    def get_name(self):
        return self._name

    def get_label(self):
        return self._label

    def set_label(self, label):
        self._label = label


class MenuProvider:
    """The interface an extension implements. Subclasses override the methods they use."""

    def get_file_items(self, *args):
        return []

    def get_background_items(self, *args):
        return []

    def get_columns(self):
        return []

    def get_property_pages(self, *args):
        return []

    def get_toolbar_items(self, *args):
        return []

    def get_name(self):
        return self.__class__.__name__


class _GObject:
    """The base class a provider inherits beside MenuProvider, with GObject's signal calls."""

    def __init__(self, *args, **kwargs):
        pass

    def connect(self, _signal, _callback, *args):
        return 0

    def emit(self, _signal, *args):
        pass

    def notify(self, _property):
        pass

    @classmethod
    def new(cls, *args, **kwargs):
        return cls()


class _Namespace(types.ModuleType):
    """A stand-in namespace for a GI library an extension imports but this host never uses."""

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        value = type(name, (object,), {})
        setattr(self, name, value)
        return value


def _nautilus():
    module = types.ModuleType("Nautilus")
    module.MenuProvider = MenuProvider
    module.MenuItem = MenuItem
    module.Menu = Menu
    module.FileInfo = FileInfo
    return module


def _gobject():
    module = _Namespace("GObject")
    module.GObject = _GObject
    module.Object = _GObject
    module.type_register = lambda cls, *args, **kwargs: cls
    module.TYPE_NONE = 0
    module.TYPE_STRING = 64
    return module


def _install_gi():
    """Put the Nautilus stand-in where `from gi.repository import Nautilus` finds it.

    With PyGObject installed, the real namespaces stay: an extension that also imports Gio or
    Gtk gets the system's own, and only Nautilus is this host's. Without PyGObject, minimal
    stand-ins keep the extensions that only use menu items and file infos working.
    """
    try:
        import gi
        import gi.repository as repository
    except Exception:
        gi = types.ModuleType("gi")
        repository = _Namespace("gi.repository")
        sys.modules["gi"] = gi
        sys.modules["gi.repository"] = repository
        gi.repository = repository
        for name in ("Gtk", "Gio", "GLib", "Gdk", "Pango"):
            setattr(repository, name, _Namespace(name))
        repository.GObject = _gobject()
        gi.require_version = lambda *args, **kwargs: None
        gi.require_versions = lambda *args, **kwargs: None
    else:
        original = gi.require_version
        originals = gi.require_versions

        def require_version(name, version):
            if name != "Nautilus":
                original(name, version)

        def require_versions(versions):
            originals({name: version for name, version in versions.items() if name != "Nautilus"})

        gi.require_version = require_version
        gi.require_versions = require_versions
    repository.Nautilus = _nautilus()


def _warn(path, message):
    sys.stderr.write("%s: %s\n" % (os.path.basename(path), message))


def _extensions(dirs):
    """The Python extension files to load, in folder order, first name wins."""
    seen = set()
    found = []
    for folder in dirs:
        try:
            names = sorted(os.listdir(folder))
        except OSError:
            continue
        for name in names:
            if name.startswith(".") or not name.endswith(".py"):
                continue
            path = os.path.join(folder, name)
            if name in seen or not os.path.isfile(path):
                continue
            seen.add(name)
            found.append(path)
    return found


def _providers(path):
    """One instance of every menu provider an extension file defines."""
    name = "sheath_nautilus_%d" % abs(hash(path))
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise ImportError("not a Python module")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    providers = []
    for value in vars(module).values():
        if not inspect.isclass(value) or value is MenuProvider:
            continue
        if not issubclass(value, MenuProvider) or value.__module__ != module.__name__:
            continue
        try:
            providers.append(value())
        except Exception as exc:
            _warn(path, "could not start %s: %s" % (value.__name__, exc))
    return providers


def _items(path, provider, method, argument):
    """The items one provider returns for one menu, flattening its submenus."""
    handler = getattr(provider, method, None)
    if handler is None:
        return []
    # GNOME 43 dropped the window from these calls; extensions written for both take `*args`.
    for args in ((argument,), (None, argument)):
        try:
            returned = handler(*args)
        except TypeError:
            continue
        except Exception as exc:
            _warn(path, "%s: %s" % (method, exc))
            return []
        if returned is None:
            return []
        found = []
        try:
            for item in returned:
                if isinstance(item, MenuItem):
                    _walk(item, "", found)
        except TypeError:
            return []
        return found
    return []


def _walk(item, prefix, found):
    label = _field(item.get_label() or item.get_name())
    found.append((item, prefix + label))
    submenu = item.get_submenu()
    if submenu is not None:
        for child in submenu.get_items():
            _walk(child, prefix + label + " › ", found)


def _emit(path, item, label):
    sys.stdout.write("%s\t%s\t%s\n" % (path, _field(item.get_name()), label))


def _list(dirs, method, argument):
    for path in _extensions(dirs):
        try:
            providers = _providers(path)
        except Exception as exc:
            _warn(path, exc)
            continue
        for provider in providers:
            for item, label in _items(path, provider, method, argument):
                _emit(path, item, label)


def _activate(path, name, targets):
    try:
        providers = _providers(path)
    except Exception as exc:
        _warn(path, exc)
        return 1
    folder = targets[0] if targets else None
    for provider in providers:
        for method, argument in (
            ("get_file_items", targets),
            ("get_background_items", folder),
        ):
            for item, _label in _items(path, provider, method, argument):
                if item.get_name() != name:
                    continue
                handlers = item._handlers.get("activate", [])
                if not handlers:
                    _warn(path, "item %s has no activate callback" % name)
                    return 1
                for callback, extra in handlers:
                    try:
                        callback(item, *extra)
                    except Exception as exc:
                        _warn(path, "activate %s: %s" % (name, exc))
                        return 1
                return 0
    _warn(path, "no item named %s" % name)
    return 1


def main(argv):
    if not argv:
        return 2
    _install_gi()
    dirs = [
        directory
        for directory in os.environ.get("SHEATH_NAUTILUS_DIRS", "").split(os.pathsep)
        if directory
    ]
    mode = argv[0]
    if mode == "list-files":
        _list(dirs, "get_file_items", [FileInfo(path) for path in argv[1:]])
    elif mode == "list-background":
        folder = FileInfo(argv[1]) if len(argv) > 1 else None
        _list(dirs, "get_background_items", folder)
    elif mode == "activate" and len(argv) >= 3:
        return _activate(argv[1], argv[2], [FileInfo(path) for path in argv[3:]])
    else:
        sys.stderr.write("usage: host.py list-files|list-background|activate …\n")
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
