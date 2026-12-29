"""Loads the user's GNOME Files extensions and prints the menu items they offer.

Sheath cannot load a Nautilus extension into its own process: the Python ones are written for
nautilus-python and are normally imported by it inside GNOME Files. This script stands in for
that loader. It imports each extension from the nautilus-python extension folders, asks it for
its items, and prints them one per line as

    <extension path> TAB <depth> TAB <item name> TAB <label> TAB <sensitive> TAB
    <provider> TAB <position> TAB <action>

Submenus follow their parent with a larger depth; columns, attributes and activation failures
use their own lines. Paths and identifiers are percent-encoded so a name with a tab or newline
stays one field.
With ``serve`` it loads the extensions once and answers requests from stdin, keeping provider
instances alive so timers and monitors keep working and activation reaches the state that
listed the item. Extension output goes to stderr, never to the protocol lines on stdout.
GObject, Gio and the other namespaces come from the system's PyGObject when it is installed, as
it is wherever nautilus-python is; only Nautilus itself is a stand-in, made of the small
objects extensions call. An extension that needs a real GTK window (property pages, dialogs)
fails while loading or while listing its items, is reported on stderr, and is skipped without
taking the other extensions down.
"""

import os
import sys

# The host starts Python in isolated mode, so the launch directory and PYTHONPATH are not on
# sys.path when site customization runs. Drop any copy of the launch directory added later,
# before the host's own modules load, so files there cannot stand in for them.
_LAUNCH_DIR = os.path.realpath(os.getcwd())
sys.path[:] = [
    entry for entry in sys.path if entry and os.path.realpath(entry) != _LAUNCH_DIR
]

import importlib.util
import inspect
import mimetypes
import queue
import stat
import threading
import time
import types
import urllib.parse

_PROTOCOL = sys.stdout
_OUT_LOCK = threading.Lock()
_HOST_SESSION = os.urandom(8).hex()
_ACTION_SEQ = 0
_ACTIONS = {}
_ACTIONS_LIMIT = 1024
_LISTING = [0]
_CALLBACK_LOCK = threading.Lock()
_ACTIVE_CALLBACKS = [0]
_STDIN_CLOSED = threading.Event()
# The action's FileInfo copies live on the activation thread and on threads and timers it
# starts. Workers that already existed, or callbacks run on the GLib loop, carry no action
# context and still read the listing objects they were given.
_ACTION_SCOPES = threading.local()


def _out(text):
    """Writes a protocol line to the window, never to an extension's stdout."""
    with _OUT_LOCK:
        _PROTOCOL.write(text)
        _PROTOCOL.flush()


def _encode(text):
    """One protocol token: reversible, with no tabs or line breaks."""
    return urllib.parse.quote(str(text), safe="-._~/", errors="surrogateescape")


def _field(text):
    """One display field: valid UTF-8, with no tabs or line breaks to forge a column."""
    text = str(text or "").encode("utf-8", "replace").decode("utf-8")
    return " ".join(text.split())


def _uri(path):
    """A file URI for a path whose undecodable bytes are surrogate escapes."""
    return "file://" + urllib.parse.quote(path, errors="surrogateescape")


def _offer(path, provider, position, item, files, listing):
    """Keeps the offered item and returns the opaque token activation sends back.

    Tokens from earlier listings are dropped first when the table is full. None means the
    limit is reached, so the caller stops emitting rows and the menu never offers an action
    whose token is already gone.
    """
    global _ACTION_SEQ
    while len(_ACTIONS) >= _ACTIONS_LIMIT:
        stale = next(
            (token for token, action in _ACTIONS.items() if action[-1] != listing), None
        )
        if stale is None:
            return None
        del _ACTIONS[stale]
    _ACTION_SEQ += 1
    token = "%s-%d" % (_HOST_SESSION, _ACTION_SEQ)
    _ACTIONS[token] = (path, provider, position, item, files, listing)
    return token


def _callbacks_active():
    with _CALLBACK_LOCK:
        return _ACTIVE_CALLBACKS[0] > 0


def _callback_start():
    """Admits a callback unless stdin already reached EOF, under the same lock."""
    with _CALLBACK_LOCK:
        if _STDIN_CLOSED.is_set():
            return False
        _ACTIVE_CALLBACKS[0] += 1
        return True


def _callback_end():
    with _CALLBACK_LOCK:
        _ACTIVE_CALLBACKS[0] -= 1
        exit_now = _STDIN_CLOSED.is_set() and _ACTIVE_CALLBACKS[0] == 0
    if exit_now:
        os._exit(0)


def _exit_if_idle():
    with _CALLBACK_LOCK:
        idle = _ACTIVE_CALLBACKS[0] == 0
    if idle:
        os._exit(0)


def _stdin_ended():
    """Lets an abandoned host exit once any callback it already started is done."""
    with _CALLBACK_LOCK:
        _STDIN_CLOSED.set()
    timer = threading.Timer(3.0, _exit_if_idle)
    timer.daemon = True
    timer.start()


def _parent_path(path):
    """The parent path, or None at a root or when the computed parent is the path itself."""
    path = os.path.normpath(path)
    parent = os.path.dirname(path)
    return parent if parent and parent != path else None


class File:
    """The Gio.File a FileInfo hands out, with the calls extensions make on it."""

    def __init__(self, path):
        self._path = path

    def get_path(self):
        return self._path

    def get_uri(self):
        return _uri(self._path)

    def get_basename(self):
        return os.path.basename(self._path)

    def is_native(self):
        return True

    def get_parent(self):
        parent = _parent_path(self._path)
        return File(parent) if parent is not None else None


def _scoped_file(file):
    """The action-local copy of a listed FileInfo on the current callback thread."""
    scope = getattr(_ACTION_SCOPES, "files", None)
    return scope.get(file) if scope is not None else None


_THREAD_START = threading.Thread.start
_THREAD_START_LOCK = threading.Lock()


def _start_thread_in_scope(thread):
    """Lets threads and timers started during an action read that action's attributes."""
    with _THREAD_START_LOCK:
        scope = getattr(_ACTION_SCOPES, "files", None)
        if scope is not None:
            run = thread.run

            def run_in_scope():
                _ACTION_SCOPES.files = scope
                try:
                    run()
                finally:
                    _ACTION_SCOPES.files = None
                    _callback_end()

            thread.run = run_in_scope
            with _CALLBACK_LOCK:
                _ACTIVE_CALLBACKS[0] += 1
            try:
                return _THREAD_START(thread)
            except Exception:
                thread.run = run
                _callback_end()
                raise
        return _THREAD_START(thread)


threading.Thread.start = _start_thread_in_scope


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
        return _uri(self._path)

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
        parent = _parent_path(self._path)
        return FileInfo(parent) if parent is not None else None

    def get_parent_location(self):
        parent = _parent_path(self._path)
        return File(parent) if parent is not None else None

    def get_parent_uri(self):
        parent = _parent_path(self._path)
        return File(parent).get_uri() if parent is not None else None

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

    def _extension_info(self):
        return _scoped_file(self) or self

    def get_string_attribute(self, name):
        return self._extension_info()._attributes.get(name, "")

    def add_string_attribute(self, name, value):
        info = self._extension_info()
        info._attributes[name] = str(value)

    def add_emblem(self, name):
        self._extension_info()._emblems.append(str(name))

    def _empty_copy(self):
        return FileInfo(self._path)

    def get_emblems(self):
        return list(self._extension_info()._emblems)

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
        _out("updated\n")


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
        self._finished_at = None

    def complete(self):
        self._finish(OperationResult.COMPLETE)

    def fail(self):
        self._finish(OperationResult.FAILED)

    def _finish(self, result):
        self._result = result
        self._finished_at = time.monotonic()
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


def _isolate_output():
    """Keeps extension output off the protocol stream the window reads."""
    global _PROTOCOL
    sys.stdout.flush()
    _PROTOCOL = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
    os.dup2(2, 1)
    sys.stdout = sys.stderr
