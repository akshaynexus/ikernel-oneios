// SPDX-License-Identifier: GPL-3.0-or-later

//! ARM64 commpage layout and time conversion from iDroid's kernel/commpage.cpp.
//! The caller supplies host measurements and owns mapping and protections.

use std::num::NonZeroU64;
use std::ops::Range;

pub const PAGE_BYTES: usize = 0x4000;
pub const WRITABLE_ADDRESS: u64 = 0xf_ffff_c000;
pub const READ_ONLY_ADDRESS: u64 = 0xf_ffff_4000;
pub const RESERVED: [Range<u64>; 2] = [
    READ_ONLY_ADDRESS..READ_ONLY_ADDRESS + PAGE_BYTES as u64,
    WRITABLE_ADDRESS..WRITABLE_ADDRESS + PAGE_BYTES as u64,
];
pub const FREQUENCY: u64 = 24_000_000;
pub const TIMEBASE_NUMERATOR: u32 = 125;
pub const TIMEBASE_DENOMINATOR: u32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct Counter {
    pub frequency: NonZeroU64,
    pub at_boot: u64,
}

impl Counter {
    pub fn absolute_time(self, now: u64) -> u64 {
        let elapsed = u128::from(now.wrapping_sub(self.at_boot));
        let ticks = elapsed * u128::from(FREQUENCY) / u128::from(self.frequency.get());
        FREQUENCY.wrapping_add(ticks as u64)
    }

    fn direct(self) -> bool {
        self.frequency.get() == FREQUENCY
    }
}

/// Capabilities supplied by the eventual ARM64 host adapter use Darwin's bit positions.
/// The CPU count and uniprocessor bit are derived from the same topology as the page fields.
pub struct Fields {
    pub cpu_capabilities: u64,
    pub cpu_count: u8,
    pub memory_bytes: u64,
    pub counter: Counter,
    pub counter_now: u64,
    pub wall_time_us: u64,
}

pub struct Pages {
    /// The guest sees both pages as read-only. This one contains the clock fields
    /// the runtime can later update.
    pub writable: [u8; PAGE_BYTES],
    pub read_only: [u8; PAGE_BYTES],
}

fn put<const N: usize>(page: &mut [u8], offset: usize, bytes: [u8; N]) {
    page[offset..offset + N].copy_from_slice(&bytes);
}

pub fn encode(fields: Fields) -> Pages {
    let mut common = [0; PAGE_BYTES];
    let cpus = fields.cpu_count;
    let caps = (fields.cpu_capabilities & !0x00ff_8000)
        | (u64::from(cpus) << 16)
        | if cpus == 1 { 0x8000 } else { 0 };
    put(&mut common, 0x000, *b"commpage 64-bit\0");
    put(&mut common, 0x010, caps.to_le_bytes());
    put(&mut common, 0x01e, 3u16.to_le_bytes());
    put(&mut common, 0x020, (caps as u32).to_le_bytes());
    common[0x022] = cpus;
    common[0x024..0x026].fill(14);
    put(&mut common, 0x026, 64u16.to_le_bytes());
    common[0x02f] = 1;
    common[0x034..0x037].fill(cpus);
    common[0x037] = 14;
    put(&mut common, 0x038, fields.memory_bytes.to_le_bytes());
    put(&mut common, 0x080, 0xda33_d83du32.to_le_bytes());

    let mut writable = common;
    if fields.counter.direct() {
        let offset = FREQUENCY.wrapping_sub(fields.counter.at_boot);
        put(&mut writable, 0x088, offset.to_le_bytes());
        writable[0x090] = 1;
    }
    let uptime_us = fields.counter.absolute_time(fields.counter_now) / (FREQUENCY / 1_000_000);
    put(
        &mut writable,
        0x0a0,
        fields.wall_time_us.wrapping_sub(uptime_us).to_le_bytes(),
    );
    Pages {
        writable,
        read_only: common,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(frequency: u64) -> Fields {
        Fields {
            cpu_capabilities: 0x0100_8000,
            cpu_count: 8,
            memory_bytes: 5 << 30,
            counter: Counter {
                frequency: NonZeroU64::new(frequency).unwrap(),
                at_boot: 100_000_000,
            },
            counter_now: 100_000_000 + frequency / 2,
            wall_time_us: 10_000_000,
        }
    }

    #[test]
    fn identical_guest_time_across_host_frequencies() {
        for frequency in [FREQUENCY, 19_200_000] {
            let input = fields(frequency);
            assert_eq!(input.counter.absolute_time(input.counter_now), 36_000_000);
            let pages = encode(input);
            assert_eq!(pages.writable[0x090], u8::from(frequency == FREQUENCY));
            assert_eq!(&pages.writable[0x0a0..0x0a8], &8_500_000u64.to_le_bytes());
            assert_eq!(&pages.read_only[0x088..0x0a8], &[0; 32]);
        }
    }

    #[test]
    fn common_fields_and_direct_offset_match_the_reference() {
        let pages = encode(fields(FREQUENCY));
        assert_eq!(&pages.read_only[..16], b"commpage 64-bit\0");
        assert_eq!(
            &pages.read_only[0x010..0x018],
            &0x0108_0000u64.to_le_bytes()
        );
        assert_eq!(&pages.read_only[0x01e..0x020], &3u16.to_le_bytes());
        assert_eq!(&pages.read_only[0x034..0x038], &[8, 8, 8, 14]);
        assert_eq!(&pages.read_only[0x038..0x040], &(5u64 << 30).to_le_bytes());
        assert_eq!(
            &pages.writable[0x088..0x090],
            &FREQUENCY.wrapping_sub(100_000_000).to_le_bytes()
        );
    }
}
