// SPDX-License-Identifier: GPL-3.0-or-later

//! Fixed-size process-shared atomic slots, backed by a size-sealed memfd.
//! Inspired by the common arena in kernel/shm.cpp. Handles are word indices,
//! so each trusted engine process can map the backing at a different address.

use std::fs::File;
use std::io;
use std::num::NonZeroUsize;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::AtomicU64;

const WORD_BYTES: usize = std::mem::size_of::<AtomicU64>();
const SIZE_SEALS: libc::c_int = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

pub struct Arena {
    backing: OwnedFd,
    base: NonNull<AtomicU64>,
    words: usize,
}

fn size(words: NonZeroUsize) -> io::Result<usize> {
    words
        .get()
        .checked_mul(WORD_BYTES)
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid shared arena size"))
}

impl Arena {
    /// Creates zeroed shared storage. The backing pages are charged on use.
    pub fn create(words: NonZeroUsize) -> io::Result<Self> {
        let bytes = size(words)?;
        // SAFETY: the name is NUL terminated and flags are valid for memfd_create.
        let fd = unsafe {
            libc::memfd_create(
                c"ikernel-arena".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: memfd_create returned a new descriptor owned by this process.
        let backing = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: this descriptor is a fresh memfd and bytes fits off_t on supported LP64 targets.
        if unsafe { libc::ftruncate(fd, bytes as libc::off_t) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: F_ADD_SEALS takes the integer mask and the file supports sealing.
        if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, SIZE_SEALS) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Self::map(backing, words, bytes)
    }

    /// Pass a duplicate only to an engine process trusted to obey the slot ABI.
    pub fn duplicate_backing(&self) -> io::Result<OwnedFd> {
        self.backing.try_clone()
    }

    /// Map an arena provided by another trusted instance of this runtime.
    ///
    /// # Safety
    ///
    /// The descriptor must originate from `Arena::create` for this ABI. All
    /// writable aliases in all processes must access each word as AtomicU64.
    pub unsafe fn attach(backing: OwnedFd, words: NonZeroUsize) -> io::Result<Self> {
        let bytes = size(words)?;
        // SAFETY: F_GET_SEALS has no third argument and backing remains owned.
        let seals = unsafe { libc::fcntl(backing.as_raw_fd(), libc::F_GET_SEALS) };
        if seals < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = File::from(backing);
        if seals & SIZE_SEALS != SIZE_SEALS || file.metadata()?.len() != bytes as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "shared arena seals or size do not match",
            ));
        }
        Self::map(file.into(), words, bytes)
    }

    fn map(backing: OwnedFd, words: NonZeroUsize, bytes: usize) -> io::Result<Self> {
        // SAFETY: bytes fits isize, the file has this size, and no fixed address is requested.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                backing.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let Some(base) = NonNull::new(ptr.cast::<AtomicU64>()) else {
            // SAFETY: a null preferred address can still produce a valid mapping on Linux.
            unsafe { libc::munmap(ptr, bytes) };
            return Err(io::Error::other("shared arena mapped at address zero"));
        };
        Ok(Self {
            backing,
            base,
            words: words.get(),
        })
    }

    pub fn slot(&self, index: usize) -> Option<&AtomicU64> {
        if index >= self.words {
            return None;
        }
        // SAFETY: mmap aligns the zero-initialized backing. The checked index
        // fits the live mapping and the attach contract permits only atomic access.
        Some(unsafe { &*self.base.as_ptr().add(index) })
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: this instance exclusively owns its mapping. Slot borrows have ended.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.words * WORD_BYTES) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering::{Acquire, Release};

    fn words(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    #[test]
    fn bounds_and_attachment_size_are_checked() {
        let arena = Arena::create(words(4)).unwrap();
        assert!(arena.slot(4).is_none());
        assert_eq!(arena.slot(3).unwrap().load(Acquire), 0);
        let backing = arena.duplicate_backing().unwrap();
        // SAFETY: the descriptor is ours. A mismatched size must fail before mmap.
        let result = unsafe { Arena::attach(backing, words(5)) };
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
    }

    #[test]
    fn shared_child() {
        if std::env::var_os("IKERNEL_TEST_ARENA_CHILD").is_none() {
            return;
        }
        let backing = std::io::stdin().as_fd().try_clone_to_owned().unwrap();
        // SAFETY: the parent creates the arena and passes it as the child's stdin.
        let arena = unsafe { Arena::attach(backing, words(2)) }.unwrap();
        assert_eq!(arena.slot(0).unwrap().load(Acquire), 17);
        arena.slot(1).unwrap().store(42, Release);
    }

    #[test]
    fn another_process_can_access_the_same_slots() {
        let arena = Arena::create(words(2)).unwrap();
        arena.slot(0).unwrap().store(17, Release);
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "arena::tests::shared_child"])
            .env("IKERNEL_TEST_ARENA_CHILD", "1")
            .stdin(Stdio::from(arena.duplicate_backing().unwrap()))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(arena.slot(1).unwrap().load(Acquire), 42);
    }
}
