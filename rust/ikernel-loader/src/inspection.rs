// SPDX-License-Identifier: GPL-3.0-or-later

//! Host/Android staged startup inspection. This has no execution or mapping path.

use crate::commpage;
use crate::input::{GuestRoot, InputError, MAX_INPUT_BYTES};
use crate::materialize::{prepare_materialization, MaterializeError};
use crate::startup::{GuestLayout, ProcessStrings, DEFAULT_STACK_TOP};

const GUEST_FLOOR: u64 = 0x1_0000_0000;
const GUEST_END: u64 = 0x18_0000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectOptions {
    pub page_size: u64,
    pub dylinker_slide: u64,
    pub max_input_bytes: u64,
    pub max_mapped_bytes: u64,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            page_size: 16 * 1024,
            dylinker_slide: 0x1_0400_0000,
            max_input_bytes: MAX_INPUT_BYTES,
            max_mapped_bytes: 512 << 20,
        }
    }
}

#[derive(Debug)]
pub enum InspectError {
    Input(InputError),
    Materialize(MaterializeError),
    OutsideGuestRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRegisters {
    /// Ordinary x0..x30 values; not yet loaded into a CPU or child context.
    pub x: [u64; 31],
    pub pc: u64,
    pub sp: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub executable_segments: usize,
    pub dylinker_segments: usize,
    pub mapped_bytes: u64,
    pub stack_payload_bytes: usize,
    pub arm64: PlannedRegisters,
}

impl Inspection {
    pub const STATUS: &str = "NOT READY: guest not started";
}

/// Inspect a staged image pair, using standalone dyld and the reference iOS VM
/// window. The caller supplies a trusted staged directory, not a live sandbox.
/// Only metadata is returned; no leases or mappings are made here.
pub fn inspect(
    root: &GuestRoot,
    guest_path: &[u8],
    options: InspectOptions,
) -> Result<Inspection, InspectError> {
    let inputs = root
        .read_pair(guest_path, options.page_size, options.max_input_bytes)
        .map_err(InspectError::Input)?;
    let material = prepare_materialization(
        inputs.executable(),
        inputs.dylinker(),
        GuestLayout {
            page_size: options.page_size,
            address_space: 0..GUEST_END, // Only a no-access page-zero guard may use the low region.
            reserved: &commpage::RESERVED,
            executable_slide: 0,
            dylinker_slide: options.dylinker_slide,
            stack_top: DEFAULT_STACK_TOP,
        },
        ProcessStrings {
            arguments: &[guest_path],
            environment: &[],
            apple: &[],
        },
        options.max_mapped_bytes,
    )
    .map_err(InspectError::Materialize)?;
    if material
        .executable()
        .iter()
        .chain(material.dylinker())
        .any(|region| region.vm().start < GUEST_FLOOR)
    {
        return Err(InspectError::OutsideGuestRange);
    }
    let plan = material.startup();
    // The standalone dyld path uses an initial zeroed general register set.
    // The stack already holds the Mach header and startup vectors.
    Ok(Inspection {
        executable_segments: material.executable().len(),
        dylinker_segments: material.dylinker().len(),
        mapped_bytes: material.committed_bytes(),
        stack_payload_bytes: plan.stack.bytes.len(),
        arm64: PlannedRegisters {
            x: [0; 31],
            pc: plan.pc,
            sp: plan.stack.sp,
        },
    })
}
