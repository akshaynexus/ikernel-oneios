// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{u32le, Error, ARM64, HEADER, MAGIC};
use std::ops::Range;

const FAT32: u32 = 0xcafebabe;
const FAT64: u32 = 0xcafebabf;
const MAX_ARCHES: usize = 4096;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SliceSelection {
    /// Matches iDroid's iOS ordering: use the first supported ARM64 slice.
    #[default]
    FirstArm64,
    /// Prefer arm64e; use the first supported ARM64 slice otherwise.
    PreferArm64e,
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().expect("validated fat header"))
}

fn be64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes[..8].try_into().expect("validated fat entry"))
}

pub(crate) fn select(data: &[u8], selection: SliceSelection) -> Result<Range<u64>, Error> {
    let Some(prefix) = data.get(..4) else {
        return Err(Error::TruncatedHeader);
    };
    let width = match be32(prefix) {
        FAT32 => 20,
        FAT64 => 32,
        _ => return Ok(0..data.len() as u64),
    };
    let count = be32(data.get(4..8).ok_or(Error::InvalidFatTable)?) as usize;
    if count == 0 || count > MAX_ARCHES {
        return Err(Error::InvalidFatTable);
    }
    let end = 8 + count * width;
    let table = data.get(8..end).ok_or(Error::InvalidFatTable)?;
    let mut ranges = Vec::with_capacity(count);
    let mut first = None;
    let mut arm64e = None;
    for entry in table.chunks_exact(width) {
        let cpu = be32(entry);
        let subtype = be32(&entry[4..]);
        let (start, size, shift) = if width == 32 {
            if be32(&entry[28..]) != 0 {
                return Err(Error::InvalidFatSlice);
            }
            (be64(&entry[8..]), be64(&entry[16..]), be32(&entry[24..]))
        } else {
            (
                u64::from(be32(&entry[8..])),
                u64::from(be32(&entry[12..])),
                be32(&entry[16..]),
            )
        };
        let finish = start.checked_add(size).ok_or(Error::InvalidFatSlice)?;
        let alignment = 1u64.checked_shl(shift).ok_or(Error::InvalidFatSlice)?;
        if start < end as u64
            || size == 0
            || finish > data.len() as u64
            || !start.is_multiple_of(alignment)
        {
            return Err(Error::InvalidFatSlice);
        }
        let range = start..finish;
        ranges.push(range.clone());
        if cpu == ARM64 && matches!(subtype & 0x00ff_ffff, 0..=2) {
            let header = data
                .get(start as usize..finish as usize)
                .and_then(|bytes| bytes.get(..HEADER))
                .ok_or(Error::InvalidFatSlice)?;
            if u32le(header, 0) != MAGIC || u32le(header, 4) != cpu || u32le(header, 8) != subtype {
                return Err(Error::InvalidFatSlice);
            }
            first.get_or_insert_with(|| range.clone());
            if subtype & 0x00ff_ffff == 2 {
                arm64e.get_or_insert(range);
            }
        }
    }
    ranges.sort_unstable_by_key(|range| range.start);
    if ranges.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Err(Error::OverlappingFatSlices);
    }
    if selection == SliceSelection::PreferArm64e {
        arm64e.or(first)
    } else {
        first
    }
    .ok_or(Error::UnsupportedCpu)
}
