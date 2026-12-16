"""Loads the user's GNOME Files extensions and prints the menu items they offer.

Sheath cannot load a Nautilus extension into its own process: the Python ones are written
against libnautilus-extension and are normally imported by nautilus-python inside GNOME Files.
This script stands in for that loader. It imports each extension from the nautilus-python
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
import queue
import stat
import sys
import threading
import time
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
        self._attributes = {}
        self._emblems = []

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

    def get_parent_location(self):
        parent = os.path.dirname(self._path)
        return File(parent) if parent else None

    def get_parent_uri(self):
        parent = os.path.dirname(self._path)
        return File(parent).get_uri() if parent else None

    def is_mime_type(self, mime_type):
        return self.get_mime_type() == mime_type

    def get_file_type(self):
        """The GFileType number extensions compare with Gio.FileType."""
        try:
            mode = os.lstat(self._path).st_mode
        except OSError:
            return 0
        if stat.S_ISLNK(mode):
            return 3
        if stat.S_ISDIR(mode):
            return 2
        if stat.S_ISREG(mode):
            return 1
        return 4

    def get_mount(self):
        return None

    def get_icon_name(self):
        return "folder" if self.is_directory() else "text-x-generic"

    def get_display_name(self):
        return self.get_name()

    def get_edit_name(self):
        return self.get_name()

    def get_uri_scheme(self):
        return "file"

    def is_local(self):
        return True

    def is_hidden(self):
        return self.get_name().startswith(".")

    def can_write(self):
        return os.access(self._path, os.W_OK)

    def can_execute(self):
        return os.access(self._path, os.X_OK)

    def can_delete(self):
        parent = os.path.dirname(self._path) or os.sep
        return os.access(parent, os.W_OK | os.X_OK)

    def is_symbolic_link(self):
        return os.path.islink(self._path)

    def get_activation_uri(self):
        return self.get_uri()

    def get_string_attribute(self, name):
        return self._attributes.get(name, "")

    def add_string_attribute(self, name, value):
        self._attributes[name] = str(value)

    def add_emblem(self, name):
        self._emblems.append(str(name))

    def get_emblems(self):
        return list(self._emblems)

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

    def emit_items_updated_signal(self):
        """Tell the host the provider's items changed, so the open menu is listed again."""
        sys.stdout.write("updated\n")
        sys.stdout.flush()


class OperationResult:
    """What an info provider reports about one update."""

    COMPLETE = 0
    IN_PROGRESS = 1
    FAILED = 2


class OperationHandle:
    """The opaque handle one asynchronous info update is given.

    Nautilus completes the update through ``info_provider_update_complete_invoke``; the
    ``complete`` and ``fail`` spellings are kept because some extensions call them on the
    handle itself.
    """

    def __init__(self, provider=None):
        self._provider = provider
        self._done = threading.Event()
        self._result = OperationResult.IN_PROGRESS

    def complete(self):
        self._finish(OperationResult.COMPLETE)

    def fail(self):
        self._finish(OperationResult.FAILED)

    def _finish(self, result):
        self._result = result
        self._done.set()


class _Closure:
    """Stands in for the GClosure Nautilus hands an asynchronous info provider."""

    def __init__(self, handle):
        self.handle = handle


class InfoProvider:
    """Files call this per entry to add attributes and emblems, which menu items then read."""

    def update_file_info(self, _file):
        pass

    def update_file_info_full(self, _provider, _handle, _closure, _file):
        return OperationResult.COMPLETE

    def cancel_update(self, _provider, _handle):
        pass

    @staticmethod
    def update_complete_invoke(provider, handle, result=None):
        """The method spelling older nautilus-python used for the module-level function."""
        _update_complete(None, provider, handle, result)


class Column:
    """A list view column an extension adds: a name and the attribute it displays."""

    def __init__(self, name=None, attribute=None, label=None, description=None, **kwargs):
        self._name = name if name is not None else kwargs.get("name") or ""
        self._attribute = attribute if attribute is not None else kwargs.get("attribute") or ""
        self._label = label if label is not None else kwargs.get("label") or ""
        self._description = (
            description if description is not None else kwargs.get("description") or ""
        )

    def get_name(self):
        return self._name

    def get_attribute(self):
        return self._attribute

    def get_label(self):
        return self._label

    def get_description(self):
        return self._description


class ColumnProvider:
    def get_columns(self):
        return []


class PropertiesItem:
    """A name and value row in a properties model."""

    def __init__(self, name=None, value=None, **kwargs):
        self._name = name if name is not None else kwargs.get("name") or ""
        self._value = value if value is not None else kwargs.get("value") or ""

    def get_name(self):
        return self._name

    def get_value(self):
        return self._value


class PropertiesModel:
    """One page of custom properties an extension adds to the Properties dialog."""

    def __init__(self, title=None, model=None, **kwargs):
        self._title = title if title is not None else kwargs.get("title") or ""
        self._model = model if model is not None else kwargs.get("model")

    def get_title(self):
        return self._title

    def set_title(self, title):
        self._title = title

    def get_model(self):
        return self._model


class PropertiesModelProvider:
    def get_models(self, _files):
        return []


class PropertyPage:
    """The GTK property page older extensions built; only its identity survives here."""

    def __init__(self, **kwargs):
        self._name = kwargs.get("name") or ""
        self._label = kwargs.get("label") or ""

    def get_name(self):
        return self._name

    def get_label(self):
        return self._label


class PropertyPageProvider:
    def get_pages(self, _files):
        return []


class LocationWidgetProvider:
    def get_widget(self, _uri):
        return None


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
    module.InfoProvider = InfoProvider
    module.Column = Column
    module.ColumnProvider = ColumnProvider
    module.OperationResult = OperationResult
    module.OperationHandle = OperationHandle
    module.PropertiesItem = PropertiesItem
    module.PropertiesModel = PropertiesModel
    module.PropertiesModelProvider = PropertiesModelProvider
    module.PropertyPage = PropertyPage
    module.PropertyPageProvider = PropertyPageProvider
    module.LocationWidgetProvider = LocationWidgetProvider
    module.info_provider_update_complete_invoke = _update_complete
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
    # Extensions use this to tell whether they are running inside Nautilus at all.
    os.environ.setdefault("INSIDE_NAUTILUS_PYTHON", "")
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


# The provider interfaces an extension can implement. The loader starts all of them, so an
# extension that mixes menus with columns, info or properties is not dropped as a whole.
PROVIDERS = (
    MenuProvider,
    InfoProvider,
    ColumnProvider,
    PropertiesModelProvider,
    PropertyPageProvider,
    LocationWidgetProvider,
)


def _providers(path):
    """One instance of every provider an extension file defines."""
    name = "sheath_nautilus_%d" % abs(hash(path))
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise ImportError("not a Python module")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    providers = []
    for value in vars(module).values():
        if not inspect.isclass(value) or value in PROVIDERS:
            continue
        if value.__module__ != module.__name__:
            continue
        if not any(issubclass(value, base) for base in PROVIDERS):
            continue
        try:
            providers.append(value())
        except Exception as exc:
            _warn(path, "could not start %s: %s" % (value.__name__, exc))
    return providers


def _items(path, provider, method, argument):
    """The items one provider returns for one menu, flattening its submenus.

    The ``*_full`` variants pass the provider itself, so an extension can emit
    ``items-updated``; GNOME 43 dropped the window from the plain calls, so both
    the current and the older signature are tried.
    """
    for name, args in (
        (method + "_full", (provider, argument)),
        (method, (argument,)),
        (method, (None, argument)),
    ):
        handler = getattr(provider, name, None)
        if handler is None:
            continue
        try:
            returned = handler(*args)
        except TypeError:
            continue
        except Exception as exc:
            _warn(path, "%s: %s" % (name, exc))
            return []
        if returned is None:
            return []
        found = []
        try:
            for item in returned:
                if isinstance(item, MenuItem):
                    _walk(item, 0, found)
        except TypeError:
            return []
        return found
    return []


def _walk(item, depth, found):
    """One menu entry and its submenu, with the depth the tree is rebuilt from."""
    if not item.get_visible():
        return
    label = _field(item.get_label() or item.get_name())
    children = []
    submenu = item.get_submenu()
    if submenu is not None:
        for child in submenu.get_items():
            _walk(child, depth + 1, children)
    found.append((item, depth, label, item.get_sensitive(), children))


def _emit(path, item, depth, label, sensitive):
    sys.stdout.write(
        "%s\t%d\t%s\t%s\t%s\n"
        % (path, depth, _field(item.get_name()), label, "1" if sensitive else "0")
    )


def _emit_tree(path, found):
    for item, depth, label, sensitive, children in found:
        _emit(path, item, depth, label, sensitive)
        _emit_tree(path, children)


# How long one listing or attributes request waits for asynchronous info updates before it
# cancels them. Sheath stops a host that takes longer than three seconds, so the host gives
# up first and still answers with whatever the extensions have set by then.
ASYNC_WAIT = 2.0


def _update_complete(closure, provider, handle=None, result=None):
    """Completes one asynchronous info update.

    This is ``Nautilus.info_provider_update_complete_invoke``: the closure Nautilus handed
    the provider comes back with the handle whose update it finishes.
    """
    if not isinstance(handle, OperationHandle):
        handle = getattr(closure, "handle", None)
    if not isinstance(handle, OperationHandle):
        return
    try:
        code = OperationResult.COMPLETE if result is None else int(result)
    except (TypeError, ValueError):
        code = OperationResult.COMPLETE
    handle._finish(code)


def _info_kind(provider):
    """Which update method this provider implements, the way nautilus-python picks it.

    A provider that defines ``update_file_info_full`` gets that call and its plain
    ``update_file_info`` is not called; every other provider gets ``update_file_info``.
    """
    full = getattr(type(provider), "update_file_info_full", None)
    if full is not None and full is not InfoProvider.update_file_info_full:
        return "full"
    plain = getattr(type(provider), "update_file_info", None)
    if plain is not None and plain is not InfoProvider.update_file_info:
        return "plain"
    return None


def _wait(handle, deadline):
    """Waits for an asynchronous update, running GLib's timers and idle callbacks meanwhile
    so an extension that completes from a timeout or idle handler gets to run."""
    try:
        from gi.repository import GLib

        context = GLib.MainContext.default()
    except Exception:
        context = None
    while not handle._done.is_set():
        if time.monotonic() >= deadline:
            return False
        if context is not None:
            try:
                while context.pending():
                    context.iteration(False)
            except Exception:
                context = None
        time.sleep(0.005)
    return True


def _cancel(path, provider, handle):
    """Tells a provider that an update Nautilus no longer needs is canceled."""
    handler = getattr(type(provider), "cancel_update", None)
    if handler is None or handler is InfoProvider.cancel_update:
        return
    try:
        handler(provider, provider, handle)
        return
    except TypeError:
        pass
    except Exception as exc:
        _warn(path, "cancel_update: %s" % exc)
        return
    try:
        handler(provider, handle)
    except Exception as exc:
        _warn(path, "cancel_update: %s" % exc)


def _update_full(path, provider, file, deadline):
    """One asynchronous info update, waited for so the attributes it sets are readable."""
    handle = OperationHandle(provider)
    closure = _Closure(handle)
    try:
        result = provider.update_file_info_full(provider, handle, closure, file)
    except Exception as exc:
        _warn(path, "update_file_info_full: %s" % exc)
        return
    if result != OperationResult.IN_PROGRESS:
        return
    if _wait(handle, deadline):
        return
    _warn(path, "update_file_info_full: gave up waiting")
    _cancel(path, provider, handle)


def _update(path, provider, files, deadline):
    kind = _info_kind(provider)
    if kind is None:
        return
    for file in files:
        if kind == "plain":
            try:
                provider.update_file_info(file)
            except Exception as exc:
                _warn(path, "update_file_info: %s" % exc)
        else:
            _update_full(path, provider, file, deadline)


def _load(dirs):
    """One instance of every provider in every extension, kept for as long as the host lives."""
    loaded = []
    for path in _extensions(dirs):
        # nautilus-python puts an extension's folder on sys.path, so one file can import a
        # helper module beside it; the host does the same.
        folder = os.path.dirname(path)
        if folder not in sys.path:
            sys.path.insert(0, folder)
        try:
            loaded.append((path, _providers(path)))
        except Exception as exc:
            _warn(path, exc)
    return loaded


def _menu_list(loaded, method, argument):
    files = (
        argument
        if isinstance(argument, list)
        else [argument]
        if argument is not None
        else []
    )
    # Nautilus runs the info providers before the menu providers, so an item can read the
    # attributes they set on the files it is given.
    deadline = time.monotonic() + ASYNC_WAIT
    for path, providers in loaded:
        for provider in providers:
            if isinstance(provider, InfoProvider):
                _update(path, provider, files, deadline)
    for path, providers in loaded:
        for provider in providers:
            if not isinstance(provider, MenuProvider):
                continue
            _emit_tree(path, _items(path, provider, method, argument))


def _list(dirs, method, argument):
    _menu_list(_load(dirs), method, argument)


def _columns(dirs):
    _columns_in(_load(dirs))


def _columns_in(loaded):
    seen = set()
    for path, providers in loaded:
        for provider in providers:
            if not isinstance(provider, ColumnProvider):
                continue
            try:
                columns = provider.get_columns() or []
            except Exception as exc:
                _warn(path, "get_columns: %s" % exc)
                continue
            for column in columns:
                name = _field(column.get_name())
                attribute = _field(column.get_attribute())
                if not attribute or attribute in seen:
                    continue
                seen.add(attribute)
                sys.stdout.write(
                    "%s\t%s\t%s\t%s\n"
                    % (path, name, _field(column.get_label()) or name, attribute)
                )


def _serve(dirs):
    """Loads every extension once, then answers listing requests until the window stops the
    process. Staying alive is what lets timers and monitors announce items-updated from the
    same provider instances that answered the listing."""
    loaded = _load(dirs)
    sys.stdout.flush()
    requests = queue.Queue()

    def read():
        for line in sys.stdin:
            requests.put(line)

    threading.Thread(target=read, daemon=True).start()

    def handle(line):
        try:
            _reply(line, loaded)
        except Exception as exc:
            _warn("<host>", "request failed: %s" % exc)
            sys.stdout.write("end\n")
            sys.stdout.flush()

    try:
        # With PyGObject installed, a main loop is what runs GLib timeouts and Gio monitors.
        from gi.repository import GLib

        loop = GLib.MainLoop()

        busy = [False]

        def check():
            # Waiting for an asynchronous info provider runs the main context, which can
            # come back here; finish the request in flight before taking another one.
            if busy[0]:
                return True
            try:
                line = requests.get_nowait()
            except queue.Empty:
                return True
            busy[0] = True
            try:
                handle(line)
            finally:
                busy[0] = False
            return True

        GLib.timeout_add(10, check)
        loop.run()
    except Exception:
        pass
    while True:
        handle(requests.get())


def _reply(line, loaded):
    """Answers one request, ending with `end` so the window knows the answer is whole."""
    parts = line.rstrip("\n").split("\t")
    mode = parts[0] if parts else ""
    args = [urllib.parse.unquote(part) for part in parts[1:]]
    if mode == "files":
        _menu_list(loaded, "get_file_items", [FileInfo(path) for path in args])
    elif mode == "background":
        folder = FileInfo(args[0]) if args else None
        _menu_list(loaded, "get_background_items", folder)
    elif mode == "columns":
        _columns_in(loaded)
    elif mode == "attributes":
        count = int(args[0]) if args else 0
        _attributes_in(loaded, args[1 : 1 + count], args[1 + count :])
    else:
        _warn("<host>", "unknown request %s" % mode)
    sys.stdout.write("end\n")
    sys.stdout.flush()


def _attributes(dirs, names, paths):
    _attributes_in(_load(dirs), names, paths)


def _attributes_in(loaded, names, paths):
    files = [FileInfo(path) for path in paths]
    deadline = time.monotonic() + ASYNC_WAIT
    for path, providers in loaded:
        for provider in providers:
            if isinstance(provider, InfoProvider):
                _update(path, provider, files, deadline)
    for file in files:
        for name in names:
            value = file.get_string_attribute(name)
            if value:
                sys.stdout.write("%s\t%s\t%s\n" % (file._path, name, _field(value)))


def _flatten(found):
    for item, _depth, _label, _sensitive, children in found:
        yield item
        yield from _flatten(children)


def _activate(path, name, targets):
    try:
        providers = _providers(path)
    except Exception as exc:
        _warn(path, exc)
        return 1
    folder = targets[0] if targets else None
    for provider in providers:
        if not isinstance(provider, MenuProvider):
            continue
        for method, argument in (
            ("get_file_items", targets),
            ("get_background_items", folder),
        ):
            for item in _flatten(_items(path, provider, method, argument)):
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
    elif mode == "list-columns":
        _columns(dirs)
    elif mode == "serve":
        return _serve(dirs)
    elif mode == "attributes" and "--" in argv:
        split = argv.index("--")
        _attributes(dirs, argv[1:split], argv[split + 1 :])
    elif mode == "activate" and len(argv) >= 3:
        return _activate(argv[1], argv[2], [FileInfo(path) for path in argv[3:]])
    else:
        sys.stderr.write(
            "usage: host.py list-files|list-background|list-columns|serve|attributes|activate …\n"
        )
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
