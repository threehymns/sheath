# Loaded as part of the host script concatenated in src/nautilus/host/mod.rs.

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
    sys.stderr.write("%s: %s\n" % (_field(os.path.basename(path)), _field(message)))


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
        except Exception as exc:
            _warn(path, "%s: %s" % (name, exc))
            return []
        return found
    return []


def _walk(item, depth, found):
    """One menu entry and its submenu, with the depth the tree is rebuilt from."""
    if not item.get_visible():
        return
    raw_name = item.get_name()
    label = _field(item.get_label()) or _field(raw_name)
    children = []
    submenu = item.get_submenu()
    if submenu is not None:
        for child in submenu.get_items():
            _walk(child, depth + 1, children)
    found.append(
        (item, depth, label, _encode(raw_name), item.get_sensitive(), children)
    )


def _emit(path, depth, name, label, sensitive, provider, position, token):
    _out(
        "%s\t%d\t%s\t%s\t%s\t%d\t%d\t%s\n"
        % (
            _encode(path),
            depth,
            name,
            label,
            "1" if sensitive else "0",
            provider,
            position,
            _encode(token),
        )
    )


def _first_leaf_slots(entry):
    """How many offered entries the path to a submenu's first visible leaf needs."""
    children = entry[5]
    if not children:
        return 1
    return 1 + _first_leaf_slots(children[0])


def _free_slots(listing):
    """How many new actions this listing can add without evicting its own."""
    used = sum(1 for action in _ACTIONS.values() if action[-1] == listing)
    return _ACTIONS_LIMIT - used


def _emit_tree(path, found, provider, start, files, listing, free):
    position = start
    for entry in found:
        if free <= 0:
            return position, free
        item, depth, label, name, sensitive, children = entry
        if children and free < _first_leaf_slots(entry):
            # A submenu without room for its first leaf would dangle. Leave the remaining
            # slots for ordinary leaves and later submenus that fit.
            continue
        token = _offer(path, provider, position, item, files, listing)
        if token is None:
            return position, free
        _emit(path, depth, name, label, sensitive, provider, position, token)
        position += 1
        free -= 1
        position, free = _emit_tree(
            path, children, provider, position, files, listing, free
        )
    return position, free
