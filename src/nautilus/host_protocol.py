# Loaded as part of the host script concatenated in src/nautilus/host/mod.rs.

# How long one info-update pass waits for asynchronous providers before it cancels them.
# Listings and attributes answers still use whatever the extensions have set by then;
# activation refuses to start when an update is unfinished. Sheath stops a host that takes
# longer than three seconds, so the host gives up first.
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


def _pump(deadline, pending):
    """Runs GLib timers and idle callbacks while pending() is true, until the deadline."""
    try:
        from gi.repository import GLib

        context = GLib.MainContext.default()
    except Exception:
        context = None
    while pending():
        if time.monotonic() >= deadline:
            return False
        if context is not None:
            try:
                while context.pending() and pending() and time.monotonic() < deadline:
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


def _updates(loaded, files, deadline):
    """Runs every provider's info updates, starting all async updates before waiting on any.

    Starting them together keeps one slow file or provider from using up the deadline that the
    rest need. Updates still unfinished at the deadline are canceled, and False is returned so
    activation can refuse to start with incomplete attributes. A provider that reports FAILED
    or raises, or a completion that lands after the deadline, also returns False; listings and
    attribute queries ignore the result and keep whatever values were set.
    """
    pending = []
    finished = True
    for path, providers in loaded:
        for provider in providers:
            if not isinstance(provider, InfoProvider):
                continue
            kind = _info_kind(provider)
            if kind == "plain":
                for file in files:
                    try:
                        provider.update_file_info(file)
                    except Exception as exc:
                        _warn(path, "update_file_info: %s" % exc)
                        finished = False
                        continue
                    if time.monotonic() > deadline:
                        finished = False
            elif kind == "full":
                for file in files:
                    handle = OperationHandle(provider)
                    closure = _Closure(handle)
                    try:
                        result = provider.update_file_info_full(provider, handle, closure, file)
                    except Exception as exc:
                        _warn(path, "update_file_info_full: %s" % exc)
                        finished = False
                        continue
                    if result == OperationResult.IN_PROGRESS:
                        pending.append((path, provider, handle))
                    elif result != OperationResult.COMPLETE:
                        finished = False
                    if time.monotonic() > deadline:
                        finished = False
    if pending:
        _pump(deadline, lambda: any(not handle._done.is_set() for _, _, handle in pending))
    for path, provider, handle in pending:
        if not handle._done.is_set():
            finished = False
            _warn(path, "update_file_info_full: gave up waiting")
            _cancel(path, provider, handle)
        elif handle._result != OperationResult.COMPLETE:
            finished = False
        elif handle._finished_at is None or handle._finished_at > deadline:
            finished = False
    return finished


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
    _updates(loaded, files, time.monotonic() + ASYNC_WAIT)
    _LISTING[0] += 1
    listing = _LISTING[0]
    free = _free_slots(listing)
    for path, providers in loaded:
        for provider_index, provider in enumerate(providers):
            if not isinstance(provider, MenuProvider):
                continue
            found = _items(path, provider, method, argument)
            _, free = _emit_tree(path, found, provider_index, 0, files, listing, free)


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
                for column in columns:
                    name = str(column.get_name() or "")
                    attribute = str(column.get_attribute() or "")
                    if not attribute or attribute in seen:
                        continue
                    label = _field(column.get_label()) or _field(name)
                    seen.add(attribute)
                    _out(
                        "%s\t%s\t%s\t%s\n"
                        % (
                            _encode(path),
                            _encode(name),
                            label,
                            _encode(attribute),
                        )
                    )
            except Exception as exc:
                _warn(path, "get_columns: %s" % exc)
                continue


def _serve(dirs):
    """Loads every extension once, then answers listing requests until stdin reaches EOF or
    the window stops the process. Staying alive is what lets timers and monitors announce
    items-updated from the same provider instances that answered the listing."""
    loaded = _load(dirs)
    # The window kills an abandoned host that never reached this line, since it cannot tell a
    # host still loading from one with accepted callbacks to finish.
    _out("ready\n")
    requests = queue.Queue()

    def read():
        for line in sys.stdin:
            if line.endswith("\n"):
                requests.put(line)
        _stdin_ended()
        requests.put(None)

    threading.Thread(target=read, daemon=True).start()

    def handle(line):
        try:
            _reply(line, loaded)
        except Exception as exc:
            _warn("<host>", "request failed: %s" % exc)
            _out("end\n")

    try:
        # With PyGObject installed, a main loop is what runs GLib timeouts and Gio monitors.
        from gi.repository import GLib

        loop = GLib.MainLoop()

        busy = [False]
        ended = [False]

        def check():
            # Waiting for an asynchronous info provider runs the main context, which can
            # come back here; finish the request in flight before taking another one.
            if busy[0]:
                return True
            if not ended[0]:
                try:
                    line = requests.get_nowait()
                except queue.Empty:
                    return True
                if line is not None:
                    busy[0] = True
                    try:
                        handle(line)
                    finally:
                        busy[0] = False
                    return True
                ended[0] = True
            # EOF stops new requests, but a callback already admitted keeps running: the loop
            # stays up so the GLib events it waits on still arrive.
            if _callbacks_active():
                return True
            loop.quit()
            return False

        GLib.timeout_add(10, check)
        loop.run()
        return 0
    except Exception:
        pass
    while True:
        line = requests.get()
        if line is None:
            break
        handle(line)
    while _callbacks_active():
        time.sleep(0.01)
    return 0


def _reply(line, loaded):
    """Answers one request, ending with `end` so the window knows the answer is whole."""
    parts = line.rstrip("\n").split("\t")
    mode = parts[0] if parts else ""
    args = [urllib.parse.unquote(part, errors="surrogateescape") for part in parts[1:]]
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
    elif mode == "activate" and len(args) >= 6:
        try:
            error = _activate_in(
                loaded, args[0], args[1], args[2], args[3], args[4], args[5], args[6:]
            )
        except Exception as exc:
            _warn("<host>", "activate failed: %s" % exc)
            error = "Couldn’t start the extension action: %s" % exc
        if error:
            _out("fail\t%s\n" % _encode(_field(error)))
    else:
        _warn("<host>", "unknown request %s" % mode)
    _out("end\n")


def _attributes(dirs, names, paths):
    _attributes_in(_load(dirs), names, paths)


def _attributes_in(loaded, names, paths):
    files = [FileInfo(path) for path in paths]
    _updates(loaded, files, time.monotonic() + ASYNC_WAIT)
    # Answer under the path the request named, not the normalized one FileInfo stores, so the
    # list can match the row it asked about even if the folder path was not normalized.
    for original, file in zip(paths, files):
        for name in names:
            value = file.get_string_attribute(name)
            if value:
                _out("%s\t%s\t%s\n" % (_encode(original), _encode(name), _field(value)))


def _run_handlers(path, label, item, handlers, scope):
    """Runs an item's activate callbacks off the protocol thread and reports any failure."""
    _ACTION_SCOPES.files = scope
    try:
        for callback, extra in handlers:
            try:
                callback(item, *extra)
            except BaseException as exc:
                _warn(path, "activate %s: %s" % (label, exc))
                _out("notice\t%s\n" % _encode(_field("Couldn’t run %s: %s" % (label, exc))))
                return
    finally:
        _ACTION_SCOPES.files = None
        _callback_end()


def _activate_in(loaded, mode, path, provider_index, position, name, token, targets):
    """Runs the callback of the exact item the menu offered under `token`.

    Returns an error message when the click cannot be honored, or None once the callback
    thread has started; a callback that throws is reported later as a notice.
    """
    try:
        wanted_provider = int(provider_index)
        wanted_position = int(position)
    except (TypeError, ValueError):
        return "The extension no longer offers this action."
    action = _ACTIONS.get(token)
    if action is None:
        return "The extension no longer offers this action."
    action_path, action_provider, action_position, item, offered_files, _listing = action
    if (
        action_provider != wanted_provider
        or action_position != wanted_position
        or str(item.get_name()) != name
        or os.path.abspath(action_path) != os.path.abspath(path)
    ):
        return "The extension no longer offers this action."
    # Nautilus runs every extension's info providers before the menu providers, including
    # when a menu item's callback reads attributes another extension set on the files. Refresh
    # private copies, then let the callback read them through the FileInfo objects it was
    # handed at listing time. Concurrent actions therefore never clear or change each other's
    # attributes.
    files = offered_files or [FileInfo(target_path) for target_path in targets]
    info_files = files[:1] if mode == "background" else files
    refreshed = [info_file._empty_copy() for info_file in info_files]
    if not _updates(loaded, refreshed, time.monotonic() + ASYNC_WAIT):
        return "The extension did not finish preparing this action. Try again."
    scope = dict(zip(info_files, refreshed))
    if not item.get_sensitive():
        return "This action is disabled."
    handlers = item._handlers.get("activate", [])
    if not handlers:
        _warn(path, "item %s has no activate callback" % _field(name))
        return "This action has no callback."
    label = _field(item.get_label()) or _field(name)
    if not _callback_start():
        return "The extension host stopped before this action could run."
    try:
        threading.Thread(
            target=_run_handlers,
            args=(path, label, item, handlers, scope),
            daemon=True,
        ).start()
    except Exception:
        _callback_end()
        raise
    return None


def _extension_dirs():
    dirs = []
    for encoded in os.environ.get("SHEATH_NAUTILUS_DIRS", "").split(os.pathsep):
        if encoded:
            dirs.append(urllib.parse.unquote(encoded, errors="surrogateescape"))
    return dirs


def main(argv):
    if not argv:
        return 2
    _isolate_output()
    _install_gi()
    dirs = _extension_dirs()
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
    else:
        sys.stderr.write(
            "usage: host.py list-files|list-background|list-columns|serve|attributes …\n"
        )
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
