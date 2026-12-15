//! Thin wrappers around the Windows calls AgentJ makes, apart from the
//! virtual desktop ones, which the `winvd` crate makes for `desktops`.
//! Nothing here knows about agents or keys, and every `unsafe` block of the
//! plugin is in here.

pub mod file;
pub mod input;
pub mod time;
pub mod uia;
pub mod window;
