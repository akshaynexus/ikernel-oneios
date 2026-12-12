// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared Rust kernel personality for the iDroid port.

#![deny(unsafe_code)]

pub mod motion;
pub mod trap;

#[cfg(all(
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "android")
))]
#[allow(unsafe_code)]
pub mod arena;
