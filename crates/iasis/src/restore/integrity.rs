//! Notice an archive replaced or written after it was checked.

use std::{
    fs::{File, Metadata},
    io,
};

#[cfg(unix)]
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct FileStamp {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    changed: SystemTime,
    #[cfg(windows)]
    #[serde(default)]
    revision: Option<Revision>,
}

#[cfg(windows)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
enum Revision {
    Journal { file: u64, usn: i64 },
    Sha256([u8; 32]),
}

impl FileStamp {
    pub(super) fn matches(
        &self,
        file: &File,
        metadata: &Metadata,
        _full: bool,
    ) -> io::Result<bool> {
        // Polling the store must never hash a multi-GB archive.
        #[cfg(windows)]
        if !_full {
            return Ok(match &self.revision {
                Some(Revision::Sha256(_)) => true,
                Some(revision) => journal_revision(file).as_ref() == Some(revision),
                None => false,
            });
        }
        Ok(*self == Self::read(file, metadata)?)
    }

    #[cfg(unix)]
    pub(super) fn read(_: &File, metadata: &Metadata) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let changed = SystemTime::UNIX_EPOCH
            .checked_add(Duration::new(
                metadata.ctime() as u64,
                metadata.ctime_nsec() as u32,
            ))
            .ok_or_else(|| io::Error::other("invalid file change time"))?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            changed,
        })
    }

    #[cfg(windows)]
    pub(super) fn read(mut file: &File, _: &Metadata) -> io::Result<Self> {
        use sha2::{Digest, Sha256};
        let revision = match journal_revision(file) {
            Some(revision) => revision,
            None => {
                let mut digest = Sha256::new();
                io::copy(&mut file, &mut digest)?;
                Revision::Sha256(digest.finalize().into())
            }
        };
        Ok(Self {
            revision: Some(revision),
        })
    }
}

/// The file's last journal record distinguishes writes within one NTFS clock tick.
/// Filesystems without a usable record fall back to hashing the archive.
#[cfg(windows)]
fn journal_revision(file: &File) -> Option<Revision> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        IO::DeviceIoControl,
        Ioctl::{FSCTL_READ_FILE_USN_DATA, READ_FILE_USN_DATA, USN_RECORD_V2},
    };
    let versions = READ_FILE_USN_DATA {
        MinMajorVersion: 2,
        MaxMajorVersion: 2,
    };
    // A record can include the filename. Keep the buffer aligned for the header.
    let mut buffer = [0u64; 128];
    let mut bytes = 0;
    // SAFETY: all buffers remain valid until this synchronous request returns.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_READ_FILE_USN_DATA,
            (&raw const versions).cast(),
            std::mem::size_of_val(&versions) as u32,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || (bytes as usize) < std::mem::offset_of!(USN_RECORD_V2, FileName) {
        return None;
    }
    // SAFETY: the initialized, aligned buffer is larger than the record header.
    let record = unsafe { &*buffer.as_ptr().cast::<USN_RECORD_V2>() };
    (record.MajorVersion == 2 && record.Usn > 0).then_some(Revision::Journal {
        file: record.FileReferenceNumber,
        usn: record.Usn,
    })
}

/// A changed file stamp invalidates the archive's cached verification.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Integrity {
    pub stamp: FileStamp,
}
