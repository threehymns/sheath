# Loaded as part of the host script concatenated in src/nautilus/host.rs.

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


def _add_extension_folder(path):
    """Puts an extension's folder on sys.path, as nautilus-python lets sibling imports work."""
    folder = os.path.dirname(path)
    if folder not in sys.path:
        sys.path.insert(0, folder)


def _load(dirs):
    """One instance of every provider in every extension, kept for as long as the host lives."""
    loaded = []
    for path in _extensions(dirs):
        _add_extension_folder(path)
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


def _activate(dirs, path, name, targets):
    loaded = _load(dirs)
    target = None
    for candidate, providers in loaded:
        if os.path.abspath(candidate) == os.path.abspath(path):
            target = (candidate, providers)
            break
    if target is None:
        _add_extension_folder(path)
        try:
            target = (path, _providers(path))
        except Exception as exc:
            _warn(path, exc)
            return 1
        loaded.append(target)
    # Nautilus runs every extension's info providers before the menu providers, including
    # when a menu item's callback reads attributes another extension set on the files.
    deadline = time.monotonic() + ASYNC_WAIT
    for candidate, providers in loaded:
        for provider in providers:
            if isinstance(provider, InfoProvider):
                _update(candidate, provider, targets, deadline)
    path, providers = target
    folder = targets[0] if targets else None
    for provider in providers:
        if not isinstance(provider, MenuProvider):
            continue
        for method, argument in (
            ("get_file_items", targets),
            ("get_background_items", folder),
        ):
            for item in _flatten(_items(path, provider, method, argument)):
                if _field(item.get_name()) != name:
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
        return _activate(dirs, argv[1], argv[2], [FileInfo(path) for path in argv[3:]])
    else:
        sys.stderr.write(
            "usage: host.py list-files|list-background|list-columns|serve|attributes|activate …\n"
        )
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
