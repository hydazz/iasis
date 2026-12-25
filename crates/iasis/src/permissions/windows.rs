use std::{io, os::windows::ffi::OsStrExt, path::Path, ptr};

use anyhow::{Context, Result, anyhow};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(crate) fn private_file(file: &Path) -> Result<()> {
    restrict(file, "")
}

pub(super) fn private_directory(directory: &Path) -> Result<()> {
    restrict(directory, "OICI")
}

/// Administrators and the console user can use the service's socket but cannot replace it.
pub(crate) fn open_to_clients(socket: &Path) -> Result<()> {
    set(
        socket,
        "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FRFW;;;BA)(A;;FRFW;;;IU)",
    )
}

/// A UAC-filtered token holds Administrators for denial only, so only an elevated
/// administrator can use this socket.
pub(crate) fn open_to_administrators(socket: &Path) -> Result<()> {
    set(socket, "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FRFW;;;BA)")
}

/// Replace inherited access with full control for the agent account and Administrators.
fn restrict(path: &Path, inherit: &str) -> Result<()> {
    let failed = || anyhow!(io::Error::last_os_error());
    let sid = unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(failed());
        }
        let mut size = 0;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size);
        // Keep the buffer aligned for TOKEN_USER.
        let mut user = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
        let read = GetTokenInformation(token, TokenUser, user.as_mut_ptr().cast(), size, &mut size);
        CloseHandle(token);
        if read == 0 {
            return Err(failed());
        }
        let user = &*user.as_ptr().cast::<TOKEN_USER>();
        let mut text = ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(failed());
        }
        let length = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        sid
    };
    set(
        path,
        &format!("D:P(A;{inherit};FA;;;{sid})(A;{inherit};FA;;;BA)"),
    )
}

/// Replace inherited permissions with the ACL described by `sddl`.
fn set(path: &Path, sddl: &str) -> Result<()> {
    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: both strings end in NUL, and the descriptor is freed once.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(sddl.as_ref()).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let set = SetFileSecurityW(
            wide(path.as_os_str()).as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        LocalFree(descriptor);
        if set == 0 {
            return Err(io::Error::last_os_error())
                .with_context(|| format!("restricting {}", path.display()));
        }
    }
    Ok(())
}
