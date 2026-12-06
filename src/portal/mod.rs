//! `sheath portal install` and `sheath portal uninstall`: see `install`.
//!
//! The backend that answers the D-Bus calls lives in the `crates/portal` package, not here: this
//! module only owns the user-local files that point the session at it.

pub mod install;
