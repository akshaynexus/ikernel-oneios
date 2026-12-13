// SPDX-License-Identifier: GPL-3.0-or-later

//! Byte recipes for the checked startup plan. These functions never allocate a
//! guest mapping, set permissions, apply fixups, or execute the resulting bytes.

use crate::startup::{
    prepare_startup, GuestImage, GuestLayout, PlacedImage, ProcessStrings, StartupError,
    StartupPlan,
};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterializeError {
    Startup(StartupError),
    InvalidRange,
    MappingLimit,
    WritableExecutable,
    WrongOutputLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protection(u32);

impl Protection {
    fn validate(bits: u32) -> Result<Self, MaterializeError> {
        // Reject W+X, with or without R, whether requested initially or as the
        // maximum. This planner never widens the image's permissions.
        if bits & 6 == 6 {
            Err(MaterializeError::WritableExecutable)
        } else if bits & !7 != 0 {
            Err(MaterializeError::InvalidRange)
        } else {
            Ok(Self(bits))
        }
    }

    pub fn bits(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Absolute byte range within the full executable file, including any FAT slice offset.
    Executable(Range<u64>),
    /// Absolute byte range within the full dylinker file.
    DynamicLinker(Range<u64>),
    /// The serialized initial stack; no file is opened for this source.
    Stack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region<'a> {
    vm: Range<u64>,
    initial: Protection,
    maximum: Protection,
    source: Source,
    position: usize,
    bytes: &'a [u8],
}

impl Region<'_> {
    pub fn vm(&self) -> Range<u64> {
        self.vm.clone()
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn initial_protection(&self) -> Protection {
        self.initial
    }

    pub fn maximum_protection(&self) -> Protection {
        self.maximum
    }

    pub fn zero_prefix(&self) -> usize {
        self.position
    }

    pub fn zero_suffix(&self) -> usize {
        self.size() - self.position - self.bytes.len()
    }

    fn size(&self) -> usize {
        // Constructor checks this conversion and the position/payload bounds.
        (self.vm.end - self.vm.start) as usize
    }

    /// Initialize exactly this region's bytes into ordinary caller-owned memory.
    /// A wrong destination length is rejected before modifying anything.
    pub fn write_to(&self, destination: &mut [u8]) -> Result<(), MaterializeError> {
        if destination.len() != self.size() {
            return Err(MaterializeError::WrongOutputLength);
        }
        let data_end = self.position + self.bytes.len();
        destination[..self.position].fill(0);
        destination[self.position..data_end].copy_from_slice(self.bytes);
        destination[data_end..].fill(0);
        Ok(())
    }
}

#[derive(Debug)]
pub struct Materialization<'a> {
    startup: StartupPlan,
    executable: Vec<Region<'a>>,
    dylinker: Vec<Region<'a>>,
    committed_bytes: u64,
}

impl<'a> Materialization<'a> {
    pub fn startup(&self) -> &StartupPlan {
        &self.startup
    }

    pub fn executable(&self) -> &[Region<'a>] {
        &self.executable
    }

    pub fn dylinker(&self) -> &[Region<'a>] {
        &self.dylinker
    }

    /// Bytes reserved for loadable segments and writable stack, even where
    /// the recipe specifies zero fill. No-access guards do not count.
    pub fn committed_bytes(&self) -> u64 {
        self.committed_bytes
    }

    pub fn stack(&self) -> Region<'_> {
        let stack = &self.startup.stack;
        Region {
            vm: stack.range.clone(),
            initial: Protection(3),
            maximum: Protection(3),
            source: Source::Stack,
            position: (stack.sp - stack.range.start) as usize,
            bytes: &stack.bytes,
        }
    }
}

/// Validate exact input snapshots and produce a byte recipe. The fresh plan is
/// built here rather than trusting caller-edited VM ranges or source offsets.
pub fn prepare_materialization<'a>(
    executable: GuestImage<'a>,
    dylinker: GuestImage<'a>,
    layout: GuestLayout<'_>,
    strings: ProcessStrings<'_>,
    max_mapped_bytes: u64,
) -> Result<Materialization<'a>, MaterializeError> {
    let exe_bytes = executable.bytes;
    let dyld_bytes = dylinker.bytes;
    let startup = prepare_startup(executable, dylinker, layout, strings)
        .map_err(MaterializeError::Startup)?;
    let initial = startup.stack.range.end - startup.stack.range.start;
    let committed_bytes = startup
        .executable
        .segments
        .iter()
        .chain(&startup.dylinker.segments)
        .try_fold(initial, |total, extent| {
            total.checked_add(extent.end - extent.start)
        })
        .filter(|total| *total <= max_mapped_bytes)
        .ok_or(MaterializeError::MappingLimit)?;
    let executable = regions(&startup.executable, exe_bytes, Source::Executable)?;
    let dylinker = regions(&startup.dylinker, dyld_bytes, Source::DynamicLinker)?;
    Ok(Materialization {
        startup,
        executable,
        dylinker,
        committed_bytes,
    })
}

fn regions<'a>(
    image: &PlacedImage,
    bytes: &'a [u8],
    source: impl Fn(Range<u64>) -> Source,
) -> Result<Vec<Region<'a>>, MaterializeError> {
    let invalid_range = MaterializeError::InvalidRange;
    image
        .segments
        .iter()
        .zip(&image.image.segments)
        .map(|(vm, segment)| {
            let slice_start = image.image.slice.start;
            let start = slice_start
                .checked_add(segment.file.start)
                .ok_or(invalid_range)?;
            let end = slice_start
                .checked_add(segment.file.end)
                .ok_or(invalid_range)?;
            if end > image.image.slice.end {
                return Err(invalid_range);
            }
            let from = usize::try_from(start).map_err(|_| invalid_range)?;
            let to = usize::try_from(end).map_err(|_| invalid_range)?;
            let payload = bytes.get(from..to).ok_or(invalid_range)?;
            let length = usize::try_from(vm.end - vm.start).map_err(|_| invalid_range)?;
            if payload.len() > length {
                return Err(invalid_range);
            }
            Ok(Region {
                vm: vm.clone(),
                initial: Protection::validate(segment.initial_protection)?,
                maximum: Protection::validate(segment.maximum_protection)?,
                source: source(start..end),
                position: 0,
                bytes: payload,
            })
        })
        .collect()
}
