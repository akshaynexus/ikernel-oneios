# Rust ikernel loader

This GPL-3.0-or-later crate is the first slice of the Rust ikernel port. It accepts
a thin little-endian AArch64 executable or dynamic linker, or a FAT32/FAT64
container with such a slice and returns its
link-time mapping plan. It verifies the load-command table and segment ranges
before returning a plan, checks overlap at the requested host page size, and
rejects out-of-image ranges even for a thin file. The plan keeps the page-zero
guard separate from mappable segments and records file bytes, zero-fill extent,
protection flags, the header address, platform, and optional ARM64 thread PC.
It also extracts LC_MAIN and LC_LOAD_DYLINKER as data, never host paths or run
requests. The default FAT selection matches the first compatible ARM64 slice
in iDroid iOS mode; callers can explicitly prefer ARM64e. Both policies reject
truncated, overlapping, misaligned, or inconsistent slice tables. Segment file
offsets are relative to the reported slice, not to the full file.

The behavior reference is [iDroid's loader at 23408440](https://github.com/tiann/iDroid/blob/23408440acd7d2b1155d2ba399cb14f0999a1724/kernel/loader.cpp);
the wire formats follow [Apple's open Mach-O headers](https://github.com/apple-oss-distributions/xnu/blob/main/EXTERNAL_HEADERS/mach-o/loader.h) and [FAT headers](https://github.com/apple-oss-distributions/xnu/blob/main/EXTERNAL_HEADERS/mach-o/fat.h).

This is a planner, not a sandbox, an input-signature verifier, or a runnable
runtime. It ignores unhandled commands and validates section table size, not
individual sections. A mapper must apply any slide, validate the resulting
addresses, create mappings safely, and implement zero-fill.
Shared cache mapping, dyld startup, iOS ABI and syscall handling,
code-signing enforcement, GPU, and OneiOS hardware transport are not implemented.
Neither One UI nor the hosted OneiOS backend is changed.

Run `cargo test --offline` from this directory with Rust 1.87 or newer. Tests
use synthetic inputs only. No phone boot was attempted.
