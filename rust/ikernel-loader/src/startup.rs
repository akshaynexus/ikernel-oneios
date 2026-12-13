// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure startup planning. The caller supplies already resolved guest images and
//! a virtual layout; this module does not read paths, map pages, or execute code.

use crate::{plan, Error, ImageKind, MainEntry, Plan};
use std::ops::Range;

pub const DEFAULT_STACK_TOP: u64 = 0x170000000;
pub const DEFAULT_STACK_SIZE: u64 = 8 << 20;
const FRAME_ALIGNMENT: u64 = 16;

pub struct GuestImage<'a> {
    /// Canonical guest path established by the caller's guest-root resolver.
    /// It is never treated as a host path by this module.
    pub guest_path: &'a [u8],
    pub bytes: &'a [u8],
}

pub struct GuestLayout<'a> {
    pub page_size: u64,
    pub address_space: Range<u64>,
    pub reserved: &'a [Range<u64>],
    pub executable_slide: u64,
    pub dylinker_slide: u64,
    pub stack_top: u64,
}

pub struct ProcessStrings<'a> {
    pub arguments: &'a [&'a [u8]],
    pub environment: &'a [&'a [u8]],
    /// Trusted caller-supplied Darwin "apple" strings, after executable_path.
    /// No signing, entitlement, entropy or identity values synthesized here.
    pub apple: &'a [&'a [u8]],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupError {
    Executable(Error),
    Dylinker(Error),
    MissingDylinker,
    UnexpectedDylinker,
    InvalidExecutablePath,
    MissingDylinkerEntry,
    InvalidLayout,
    AddressCollision,
    InvalidString,
    StackOverflow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedImage {
    /// Unslid file and VM metadata for this image.
    pub image: Plan,
    /// Checked actual VM ranges, in the same order as image.segments.
    pub segments: Vec<Range<u64>>,
    pub page_zero: Option<Range<u64>>,
    pub header_address: u64,
    pub unixthread_pc: Option<u64>,
    pub main_entry: Option<MainEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialStack {
    /// Writable stack reservation; the separate guard page is left unmapped.
    pub range: Range<u64>,
    pub guard: Range<u64>,
    pub sp: u64,
    /// Bytes destined for [sp, range.end); lower stack pages are not serialized.
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupPlan {
    pub executable: PlacedImage,
    pub dylinker: PlacedImage,
    pub pc: u64,
    pub stack: InitialStack,
}

fn inside(container: &Range<u64>, extent: &Range<u64>) -> bool {
    extent.start < extent.end && extent.start >= container.start && extent.end <= container.end
}

fn overlap(left: &Range<u64>, right: &Range<u64>) -> bool {
    left.start < right.end && right.start < left.end
}

fn place(image: Plan, slide: u64, layout: &GuestLayout<'_>) -> Result<PlacedImage, StartupError> {
    let invalid = StartupError::InvalidLayout;
    if !slide.is_multiple_of(layout.page_size) {
        return Err(invalid);
    }
    let adjust = |address: u64| address.checked_add(slide).ok_or(invalid);
    let range = |extent: &Range<u64>| {
        let absolute = adjust(extent.start)?..adjust(extent.end)?;
        if !inside(&layout.address_space, &absolute) {
            return Err(invalid);
        }
        Ok(absolute)
    };
    let segments = image
        .segments
        .iter()
        .map(|s| range(&s.vm))
        .collect::<Result<Vec<_>, _>>()?;
    // Page zero is a fixed guard, not an image segment that slides.
    if image
        .page_zero
        .as_ref()
        .is_some_and(|guard| !inside(&layout.address_space, guard))
    {
        return Err(invalid);
    }
    let main_entry = image
        .main_entry
        .map(|mut entry| {
            entry.address = adjust(entry.address)?;
            Ok(entry)
        })
        .transpose()?;
    Ok(PlacedImage {
        page_zero: image.page_zero.clone(),
        header_address: adjust(image.header_address)?,
        unixthread_pc: image.unixthread_pc.map(adjust).transpose()?,
        main_entry,
        image,
        segments,
    })
}

/// Prepare the dynamic-linker startup used by iDroid's standalone dyld path.
/// The caller must resolve the dylinker path under the guest root and supply
/// the corresponding bytes, never resolve them relative to the host or CWD.
pub fn prepare_startup(
    executable: GuestImage<'_>,
    dylinker: GuestImage<'_>,
    layout: GuestLayout<'_>,
    strings: ProcessStrings<'_>,
) -> Result<StartupPlan, StartupError> {
    if !crate::valid_guest_path(executable.guest_path) {
        return Err(StartupError::InvalidExecutablePath);
    }
    let exe = plan(executable.bytes, ImageKind::Executable, layout.page_size)
        .map_err(StartupError::Executable)?;
    let expected = exe
        .dylinker_path
        .as_deref()
        .ok_or(StartupError::MissingDylinker)?;
    if expected != dylinker.guest_path {
        return Err(StartupError::UnexpectedDylinker);
    }
    let dyld = plan(dylinker.bytes, ImageKind::DynamicLinker, layout.page_size)
        .map_err(StartupError::Dylinker)?;
    let exe = place(exe, layout.executable_slide, &layout)?;
    let dyld = place(dyld, layout.dylinker_slide, &layout)?;
    let pc = dyld
        .unixthread_pc
        .ok_or(StartupError::MissingDylinkerEntry)?;
    let invalid = StartupError::InvalidLayout;
    let top = layout.stack_top;
    if !top.is_multiple_of(layout.page_size)
        || layout
            .reserved
            .iter()
            .any(|range| !inside(&layout.address_space, range))
    {
        return Err(invalid);
    }
    let lo = top.checked_sub(DEFAULT_STACK_SIZE).ok_or(invalid)?;
    let guard_lo = lo.checked_sub(layout.page_size).ok_or(invalid)?;
    let stack_reservation = guard_lo..top;
    if !inside(&layout.address_space, &stack_reservation) {
        return Err(invalid);
    }
    let mut mappings = Vec::with_capacity(exe.segments.len() + dyld.segments.len() + 3);
    mappings.extend(exe.segments.iter().chain(&dyld.segments));
    mappings.extend(exe.page_zero.iter().chain(dyld.page_zero.iter()));
    mappings.push(&stack_reservation);
    mappings.sort_unstable_by_key(|range| range.start);
    if mappings.windows(2).any(|pair| overlap(pair[0], pair[1]))
        || mappings
            .iter()
            .any(|mapping| layout.reserved.iter().any(|r| overlap(mapping, r)))
    {
        return Err(StartupError::AddressCollision);
    }
    let stack = build_stack(
        exe.header_address,
        executable.guest_path,
        lo..top,
        guard_lo..lo,
        strings,
    )?;
    Ok(StartupPlan {
        executable: exe,
        dylinker: dyld,
        pc,
        stack,
    })
}

fn build_stack(
    header: u64,
    guest_path: &[u8],
    range: Range<u64>,
    guard: Range<u64>,
    strings: ProcessStrings<'_>,
) -> Result<InitialStack, StartupError> {
    let invalid_size = StartupError::StackOverflow;
    let words = strings
        .arguments
        .len()
        .checked_add(strings.environment.len())
        .and_then(|n| n.checked_add(strings.apple.len()))
        .and_then(|n| n.checked_add(6))
        .ok_or(invalid_size)?;
    let word_bytes = words.checked_mul(8).ok_or(invalid_size)? as u64;
    if word_bytes > range.end - range.start {
        return Err(invalid_size);
    }
    let mut ptrs = Vec::with_capacity(words);
    ptrs.push(header);
    ptrs.push(strings.arguments.len() as u64);
    let mut sp = range.end;
    let mut chunks = Vec::new();
    let prefix = b"executable_path=";
    let mut exec_apple = Vec::with_capacity(prefix.len() + guest_path.len());
    exec_apple.extend_from_slice(prefix);
    exec_apple.extend_from_slice(guest_path);
    for &arg in strings.arguments {
        ptrs.push(push_string(&mut sp, range.start, &mut chunks, arg)?);
    }
    ptrs.push(0);
    for &env in strings.environment {
        ptrs.push(push_string(&mut sp, range.start, &mut chunks, env)?);
    }
    ptrs.push(0);
    ptrs.push(push_string(&mut sp, range.start, &mut chunks, &exec_apple)?);
    for &apple in strings.apple {
        if apple.starts_with(prefix) {
            return Err(StartupError::InvalidString);
        }
        ptrs.push(push_string(&mut sp, range.start, &mut chunks, apple)?);
    }
    ptrs.push(0);
    let align = |n| n & !(FRAME_ALIGNMENT - 1);
    let sp = align(align(sp).checked_sub(word_bytes).ok_or(invalid_size)?);
    if sp < range.start {
        return Err(invalid_size);
    }
    let mut bytes = vec![0; (range.end - sp) as usize];
    for (slot, value) in bytes.chunks_exact_mut(8).zip(ptrs) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (address, value) in chunks {
        let at = (address - sp) as usize;
        bytes[at..at + value.len()].copy_from_slice(value);
    }
    Ok(InitialStack {
        range,
        guard,
        sp,
        bytes,
    })
}

fn push_string<'a>(
    sp: &mut u64,
    floor: u64,
    chunks: &mut Vec<(u64, &'a [u8])>,
    value: &'a [u8],
) -> Result<u64, StartupError> {
    if value.contains(&0) {
        return Err(StartupError::InvalidString);
    }
    let length = (value.len() as u64)
        .checked_add(1)
        .ok_or(StartupError::StackOverflow)?;
    *sp = sp
        .checked_sub(length)
        .filter(|&addr| addr >= floor)
        .ok_or(StartupError::StackOverflow)?;
    chunks.push((*sp, value));
    Ok(*sp)
}
