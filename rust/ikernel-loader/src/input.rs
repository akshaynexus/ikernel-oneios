// SPDX-License-Identifier: GPL-3.0-or-later

//! Descriptor-rooted, symlink-free input for staged images on Linux/Android.
//! Requires trusted procfs and a guest root whose directories and mounts are
//! not writable by untrusted processes during preparation.

use crate::startup::GuestImage;
use crate::{plan, valid_guest_path, Error, ImageKind};
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

// Linux public fcntl UAPI. ARM64 uses the AArch32-compatible bit assignment.
const O_PATH: i32 = 1 << 21;
#[cfg(target_arch = "x86_64")]
const O_NOFOLLOW: i32 = 1 << 17;
#[cfg(target_arch = "aarch64")]
const O_NOFOLLOW: i32 = 1 << 15;
pub const MAX_INPUT_BYTES: u64 = 128 << 20;

#[derive(Debug)]
pub enum InputError {
    InvalidGuestPath,
    NotDirectory,
    NotRegularFile,
    Symlink,
    TooLarge,
    SnapshotChanged,
    InvalidExecutable(Error),
    MissingDylinker,
    Io(io::Error),
}

impl From<io::Error> for InputError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct GuestRoot {
    directory: File,
}

pub struct RootedInputs {
    executable_path: Vec<u8>,
    executable_bytes: Vec<u8>,
    dylinker_path: Vec<u8>,
    dylinker_bytes: Vec<u8>,
}

impl RootedInputs {
    pub fn executable(&self) -> GuestImage<'_> {
        GuestImage {
            guest_path: &self.executable_path,
            bytes: &self.executable_bytes,
        }
    }

    pub fn dylinker(&self) -> GuestImage<'_> {
        GuestImage {
            guest_path: &self.dylinker_path,
            bytes: &self.dylinker_bytes,
        }
    }
}

fn fd_path(fd: BorrowedFd<'_>) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

fn identity(metadata: &Metadata) -> (u64, u64, u64, i64, i64, i64, i64) {
    (
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

impl GuestRoot {
    /// Take ownership of a trusted, already opened guest-root directory.
    pub fn from_directory(directory: File) -> Result<Self, InputError> {
        if !directory.metadata()?.is_dir() {
            return Err(InputError::NotDirectory);
        }
        Ok(Self { directory })
    }

    /// Return a bounded snapshot of a guest-root-relative regular file.
    /// The pathname is absolute within the guest, never within the host.
    pub fn read(&self, guest_path: &[u8], max_bytes: u64) -> Result<Vec<u8>, InputError> {
        if !valid_guest_path(guest_path) {
            return Err(InputError::InvalidGuestPath);
        }
        use std::os::fd::AsFd;
        let limit = max_bytes.min(MAX_INPUT_BYTES);
        let mut parts = guest_path[1..].split(|&byte| byte == b'/').peekable();
        let mut parent = self.directory.try_clone()?;
        while let Some(component) = parts.next() {
            let mut path = fd_path(parent.as_fd());
            path.push(OsStr::from_bytes(component));
            // O_PATH lets us refuse devices/FIFOs before opening them for I/O.
            // NOFOLLOW returns a pinned link object instead of following it.
            let handle = OpenOptions::new()
                .read(true)
                .custom_flags(O_PATH | O_NOFOLLOW)
                .open(path)?;
            let meta = handle.metadata()?;
            if meta.file_type().is_symlink() {
                return Err(InputError::Symlink);
            }
            if parts.peek().is_some() && !meta.is_dir() {
                return Err(InputError::NotDirectory);
            }
            parent = handle;
        }
        let pinned = parent.metadata()?;
        if !pinned.is_file() {
            return Err(InputError::NotRegularFile);
        }
        if pinned.len() > limit {
            return Err(InputError::TooLarge);
        }
        // Follow only our trusted /proc fd link to the pinned regular object,
        // not the pathname under the guest root, which can have changed.
        let mut file = File::open(fd_path(parent.as_fd()))?;
        if identity(&file.metadata()?) != identity(&pinned) {
            return Err(InputError::SnapshotChanged);
        }
        let mut bytes = Vec::new();
        file.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(InputError::TooLarge);
        }
        if bytes.len() as u64 != pinned.len() || identity(&file.metadata()?) != identity(&pinned) {
            return Err(InputError::SnapshotChanged);
        }
        Ok(bytes)
    }

    /// Parse the executable's guest dylinker path and read both snapshots from
    /// this root. These input reads intentionally do not map or start either.
    pub fn read_pair(
        &self,
        executable_path: &[u8],
        page_size: u64,
        max_total_bytes: u64,
    ) -> Result<RootedInputs, InputError> {
        let limit = max_total_bytes.min(MAX_INPUT_BYTES);
        let executable_bytes = self.read(executable_path, limit)?;
        let executable = plan(&executable_bytes, ImageKind::Executable, page_size)
            .map_err(InputError::InvalidExecutable)?;
        let dylinker_path = executable
            .dylinker_path
            .ok_or(InputError::MissingDylinker)?;
        let dylinker_bytes = self.read(&dylinker_path, limit - executable_bytes.len() as u64)?;
        Ok(RootedInputs {
            executable_path: executable_path.to_vec(),
            executable_bytes,
            dylinker_path,
            dylinker_bytes,
        })
    }
}
