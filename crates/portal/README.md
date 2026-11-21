# portal

The `org.freedesktop.impl.portal.FileChooser` backend: the piece that lets Sheath answer the
file dialogs other applications ask their desktop for.

`xdg-desktop-portal` activates the service, and each `OpenFile`, `SaveFile` or `SaveFiles` call
gets one `sheath --pick` child window. The child prints the chosen paths on stdout, and the
backend answers the call with the portal's response code and a `uris` results map. The daemon
itself never draws anything. It stays on the bus after its last dialog, because leaving right
after answering would race the reply and make the next dialog pay the startup again.

## Scope

**`portal` speaks the portal protocol, and nothing else.**

* It knows no application vocabulary: no `App`, no actions, no settings, no keybinds.
* It runs the same binary it was built into (`std::env::current_exe`), so it never guesses where
  the app lives.
* Every translation between a portal request and the picker's command line lives in `spec`, as a
  pure function with tests. `service` holds the D-Bus registration and the child processes.
* Installing the `.portal` and D-Bus service files is the app's job (`sheath portal install`),
  not this crate's.

## How the rule is enforced

`tests/scope.rs` fails when `crates/portal/src` names a workspace crate, or when this README
loses its `## Scope` section.
