//! Shared library for the `wetype-paste` CLI and its background daemon.
//!
//! The crate is split so the same clipboard-sync engine runs on Linux, macOS
//! and Windows: platform specifics live under [`platform`] and [`ipc`], the
//! WeType cloud group sync loop lives in [`sync`], and the optional phone
//! bridge lives in [`bridge`].

pub mod bridge;
pub mod daemon;
pub mod ipc;
pub mod logging;
pub mod platform;
pub mod session_env;
pub mod sync;
