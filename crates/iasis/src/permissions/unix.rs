use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use anyhow::Result;

pub(crate) fn private_file(file: &Path) -> Result<()> {
    set(file, 0o600)
}

pub(super) fn private_directory(directory: &Path) -> Result<()> {
    set(directory, 0o700)
}

/// The Linux agent authorises each client after accepting its connection.
pub(crate) fn open_to_clients(socket: &Path) -> Result<()> {
    let mode = if cfg!(target_os = "linux") {
        0o666
    } else {
        0o600
    };
    set(socket, mode)
}

fn set(path: &Path, mode: u32) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}
