// SPDX-License-Identifier: GPL-3.0-or-later
//! Validation and link-time mapping plans for ARM64 Mach-O images.
//! This module never maps memory, alters protection, or runs an image.

#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

use std::ops::Range;

pub mod commpage;
mod fat;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub mod input;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub mod inspection;
pub mod materialize;
pub mod startup;
pub use fat::SliceSelection;

const HEADER: usize = 32;
const COMMAND: usize = 8;
const SEGMENT: usize = 72;
const SECTION: usize = 80;
const MAX_COMMAND_BYTES: usize = 1 << 20;
const MAGIC: u32 = 0xfeedfacf;
const ARM64: u32 = 0x0100000c;
const LC_SEGMENT_64: u32 = 0x19;
const LC_BUILD_VERSION: u32 = 0x32;
const LC_UNIXTHREAD: u32 = 5;
const LC_LOAD_DYLINKER: u32 = 0xe;
const LC_MAIN: u32 = 0x8000_0028;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ImageKind {
    Executable = 2,
    DynamicLinker = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TruncatedHeader,
    UnsupportedMagic,
    UnsupportedCpu,
    WrongFileType,
    InvalidCommandTable,
    InvalidLoadCommand,
    InvalidSegment,
    InvalidPageSize,
    InvalidPageZero,
    DuplicatePageZero,
    OverlappingVm,
    OverlappingFile,
    MissingMappedHeader,
    DuplicateEntry,
    InvalidEntry,
    InvalidFatTable,
    InvalidFatSlice,
    OverlappingFatSlices,
    DuplicateDylinker,
    InvalidDylinker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Raw fixed-width name; it need not be valid UTF-8.
    pub name: [u8; 16],
    /// Page-rounded VM extent; overlaps are checked on this extent.
    pub vm: Range<u64>,
    /// Byte range relative to the selected slice, not the outer file.
    pub file: Range<u64>,
    pub initial_protection: u32,
    pub maximum_protection: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainEntry {
    pub file_offset: u64,
    pub address: u64,
    /// Zero requests the guest's default stack size; not allocated here.
    pub stack_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Range in the container. Add its start to segment file offsets.
    pub slice: Range<u64>,
    pub segments: Vec<Segment>,
    /// Unmapped guard reservation in the image's link-time address space.
    pub page_zero: Option<Range<u64>>,
    pub header_address: u64,
    /// Optional ARM_THREAD_STATE64 PC. LC_MAIN is interpreted by dyld, not here.
    pub unixthread_pc: Option<u64>,
    pub main_entry: Option<MainEntry>,
    /// NUL-free guest path. Do not use directly as a host path.
    pub dylinker_path: Option<Vec<u8>>,
    pub platform: u32,
}

fn u32le(bytes: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(
        bytes[i..i + 4]
            .try_into()
            .expect("validated command header"),
    )
}

fn u64le(bytes: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(
        bytes[i..i + 8]
            .try_into()
            .expect("validated command header"),
    )
}

fn rounded(size: u64, page_size: u64) -> Option<u64> {
    size.checked_add(page_size - 1)
        .map(|sum| sum & !(page_size - 1))
}

/// Build a plan for the given host mapping granularity. Addresses are unslid;
/// the eventual mapper must validate the slid ranges against the guest address
/// space, reserve them without replacing other mappings, and zero both the
/// partial file-backed page and the anonymous tail.
pub fn plan(data: &[u8], kind: ImageKind, page_size: u64) -> Result<Plan, Error> {
    plan_with_selection(data, kind, page_size, SliceSelection::FirstArm64)
}

/// Like [plan], with an explicit policy for choosing among universal slices.
pub fn plan_with_selection(
    data: &[u8],
    kind: ImageKind,
    page_size: u64,
    selection: SliceSelection,
) -> Result<Plan, Error> {
    if !(4096..=65536).contains(&page_size) || !page_size.is_power_of_two() {
        return Err(Error::InvalidPageSize);
    }
    let slice = fat::select(data, selection)?;
    if !slice.start.is_multiple_of(page_size) {
        return Err(Error::InvalidFatSlice);
    }
    let data = &data[slice.start as usize..slice.end as usize];
    let header = data.get(..HEADER).ok_or(Error::TruncatedHeader)?;
    if u32le(header, 0) != MAGIC {
        return Err(Error::UnsupportedMagic);
    }
    if u32le(header, 4) != ARM64 || !matches!(u32le(header, 8) & 0x00ff_ffff, 0..=2) {
        return Err(Error::UnsupportedCpu);
    }
    if u32le(header, 12) != kind as u32 {
        return Err(Error::WrongFileType);
    }
    let count = u32le(header, 16) as usize;
    let table_size = u32le(header, 20) as usize;
    if table_size > MAX_COMMAND_BYTES || count > table_size / COMMAND {
        return Err(Error::InvalidCommandTable);
    }
    let table_end = HEADER + table_size;
    let mut table = data
        .get(HEADER..table_end)
        .ok_or(Error::InvalidCommandTable)?;
    let mut segments = Vec::new();
    let mut page_zero = None;
    let mut header_address = None;
    let mut entry = None;
    let mut platform = None;
    let mut main = None;
    let mut dylinker_path = None;
    for _ in 0..count {
        let prefix = table.get(..COMMAND).ok_or(Error::InvalidLoadCommand)?;
        let size = u32le(prefix, 4) as usize;
        if size < COMMAND || !size.is_multiple_of(8) {
            return Err(Error::InvalidLoadCommand);
        }
        let cmd = table.get(..size).ok_or(Error::InvalidLoadCommand)?;
        match u32le(prefix, 0) {
            LC_SEGMENT_64 => {
                if size < SEGMENT
                    || u32le(cmd, 64) as usize != (size - SEGMENT) / SECTION
                    || !(size - SEGMENT).is_multiple_of(SECTION)
                {
                    return Err(Error::InvalidLoadCommand);
                }
                let name: [u8; 16] = cmd[8..24].try_into().expect("validated segment");
                let address = u64le(cmd, 24);
                let length = u64le(cmd, 32);
                let offset = u64le(cmd, 40);
                let bytes = u64le(cmd, 48);
                let max = u32le(cmd, 56);
                let initial = u32le(cmd, 60);
                let flags = u32le(cmd, 68);
                // SG_HIGHVM puts file bytes at the *end* of the region, unlike
                // the normal user image layout this planner supports.
                if flags & 1 != 0
                    || (max | initial) & !7 != 0
                    || initial & !max != 0
                    || !address.is_multiple_of(page_size)
                    || bytes > length
                    || (bytes > 0 && !offset.is_multiple_of(page_size))
                {
                    return Err(Error::InvalidSegment);
                }
                let vm_end = rounded(length, page_size)
                    .and_then(|len| address.checked_add(len))
                    .ok_or(Error::InvalidSegment)?;
                let file_end = offset.checked_add(bytes).ok_or(Error::InvalidSegment)?;
                if file_end > data.len() as u64 {
                    return Err(Error::InvalidSegment);
                }
                if &name == b"__PAGEZERO\0\0\0\0\0\0" {
                    if address != 0
                        || offset != 0
                        || length == 0
                        || bytes != 0
                        || max != 0
                        || initial != 0
                        || size != SEGMENT
                    {
                        return Err(Error::InvalidPageZero);
                    }
                    if page_zero.replace(0..vm_end).is_some() {
                        return Err(Error::DuplicatePageZero);
                    }
                } else if length != 0 {
                    if offset == 0
                        && bytes >= table_end as u64
                        && header_address.replace(address).is_some()
                    {
                        return Err(Error::OverlappingFile);
                    }
                    segments.push(Segment {
                        name,
                        vm: address..vm_end,
                        file: offset..file_end,
                        maximum_protection: max,
                        initial_protection: initial,
                    });
                }
            }
            LC_BUILD_VERSION => {
                if size < 24
                    || (size - 24) / 8 != u32le(cmd, 20) as usize
                    || platform.replace(u32le(cmd, 8)).is_some()
                {
                    return Err(Error::InvalidLoadCommand);
                }
            }
            LC_LOAD_DYLINKER => {
                if dylinker_path.is_some() {
                    return Err(Error::DuplicateDylinker);
                }
                if kind != ImageKind::Executable || size < 16 {
                    return Err(Error::InvalidDylinker);
                }
                let offset = u32le(cmd, 8) as usize;
                let string = cmd.get(offset..).ok_or(Error::InvalidDylinker)?;
                let end = string
                    .iter()
                    .position(|&byte| byte == 0)
                    .ok_or(Error::InvalidDylinker)?;
                let path = &string[..end];
                if offset < 12 || !valid_guest_path(path) {
                    return Err(Error::InvalidDylinker);
                }
                dylinker_path = Some(path.to_vec());
            }
            LC_MAIN => {
                if kind != ImageKind::Executable || size != 24 {
                    return Err(Error::InvalidLoadCommand);
                }
                if main.replace((u64le(cmd, 8), u64le(cmd, 16))).is_some() {
                    return Err(Error::DuplicateEntry);
                }
            }
            LC_UNIXTHREAD => {
                let mut state = &cmd[COMMAND..];
                if state.is_empty() {
                    return Err(Error::InvalidLoadCommand);
                }
                while !state.is_empty() {
                    let head = state.get(..8).ok_or(Error::InvalidLoadCommand)?;
                    let length = (u32le(head, 4) as usize)
                        .checked_mul(4)
                        .and_then(|n| n.checked_add(8))
                        .ok_or(Error::InvalidLoadCommand)?;
                    let fields = state.get(..length).ok_or(Error::InvalidLoadCommand)?;
                    if u32le(head, 0) == 6 {
                        if length != 8 + 34 * 8 {
                            return Err(Error::InvalidLoadCommand);
                        }
                        if entry.replace(u64le(fields, 8 + 32 * 8)).is_some() {
                            return Err(Error::DuplicateEntry);
                        }
                    }
                    state = &state[length..];
                }
            }
            _ => {}
        }
        table = &table[size..];
    }
    if !table.is_empty() {
        return Err(Error::InvalidCommandTable);
    }
    segments.sort_unstable_by_key(|s| s.vm.start);
    if segments
        .windows(2)
        .any(|pair| pair[0].vm.end > pair[1].vm.start)
        || page_zero
            .as_ref()
            .is_some_and(|guard| segments.first().is_some_and(|s| s.vm.start < guard.end))
    {
        return Err(Error::OverlappingVm);
    }
    let mut files: Vec<_> = segments.iter().filter(|s| !s.file.is_empty()).collect();
    files.sort_unstable_by_key(|s| s.file.start);
    if files
        .windows(2)
        .any(|pair| pair[0].file.end > pair[1].file.start)
    {
        return Err(Error::OverlappingFile);
    }
    if entry.is_some_and(|pc| {
        pc % 4 != 0
            || !segments.iter().any(|s| {
                s.initial_protection & 4 != 0
                    && pc >= s.vm.start
                    && pc - s.vm.start < s.file.end - s.file.start
            })
    }) {
        return Err(Error::InvalidEntry);
    }
    let header_address = header_address.ok_or(Error::MissingMappedHeader)?;
    let main_entry = match main {
        None => None,
        Some((file_offset, stack_size)) => {
            if entry.is_some() {
                return Err(Error::DuplicateEntry);
            }
            // LC_MAIN is relative to the header-bearing __TEXT segment.
            let instruction_end = file_offset.checked_add(4).ok_or(Error::InvalidEntry)?;
            if file_offset < table_end as u64
                || !file_offset.is_multiple_of(4)
                || !segments.iter().any(|s| {
                    &s.name == b"__TEXT\0\0\0\0\0\0\0\0\0\0"
                        && s.file.start == 0
                        && s.initial_protection & 4 != 0
                        && instruction_end <= s.file.end
                })
            {
                return Err(Error::InvalidEntry);
            }
            Some(MainEntry {
                file_offset,
                address: header_address
                    .checked_add(file_offset)
                    .ok_or(Error::InvalidEntry)?,
                stack_size,
            })
        }
    };
    Ok(Plan {
        slice,
        segments,
        page_zero,
        header_address,
        unixthread_pc: entry,
        main_entry,
        dylinker_path,
        platform: platform.unwrap_or(2),
    })
}

fn valid_guest_path(path: &[u8]) -> bool {
    path.first() == Some(&b'/')
        && path.len() <= 1023
        && !path.contains(&0)
        && !path[1..]
            .split(|&byte| byte == b'/')
            .any(|part| part.is_empty() || part == b"." || part == b"..")
}

#[cfg(test)]
mod tests;
