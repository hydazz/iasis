//! Access to the agent's private files and its client socket.

#[cfg(unix)]
#[path = "permissions/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "permissions/windows.rs"]
mod platform;

use std::{fs, path::Path};

use anyhow::Result;

#[cfg(windows)]
pub(crate) use platform::open_to_administrators;
pub(crate) use platform::{open_to_clients, private_file};

pub(crate) fn private_directory(directory: &Path) -> Result<()> {
    fs::create_dir_all(directory)?;
    platform::private_directory(directory)
}
