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

## Standalone dyld startup plan

`startup::prepare_startup` combines the executable and its standalone linker,
checks page-aligned slides against a caller-provided guest address range and
reservations, and rejects collisions with the fixed page-zero guard or stack.
It reports dyld's slid thread PC separately from the executable's main entry.
The serialized little-endian stack follows iDroid's dynamic entry layout:
Mach header, argc, argv, envp and apple vectors with null terminators, string
bytes above the vectors, and a 16-byte-aligned initial stack pointer. Like
iDroid, it reserves an 8 MiB stack and one guard page; `DEFAULT_STACK_TOP`
provides the reference placement.

The caller resolves both images inside the guest root before passing their
bytes to this planner. It must provide legitimate auxiliary metadata where
needed; the planner does not invent file identities, signatures or entropy.
It does not map pages, start dyld, resolve symlinks, implement the Darwin
shared cache or native traps, or enforce code signing. This path has no
phone boot or performance verification.

## Byte materialization recipes

`materialize::prepare_materialization` creates a checked startup plan from the
same immutable image bytes it borrows. Each segment recipe carries its exact
guest VM extent, absolute container file range (including any FAT slice base),
initial and maximum permissions, and explicit zero fill. The stack recipe places
the serialized startup data at the top of a zero-filled writable stack. Guards
are ranges in the startup plan, not writable recipes. A session limit covers
every non-guard segment and the complete stack, including zero-filled pages.

`Region::write_to` works only on an ordinary caller-provided byte buffer and
requires its exact extent; it does not map pages, call mprotect, or execute any
bytes. The recipe refuses write-plus-execute in either permission set, even if
a particular dyld image might never request its advertised maximum. This is an
intentional fail-closed difference, not a claim of iDroid or iOS image parity.

## Staged guest-root input

On Linux and Android (x86-64 and AArch64), `input::GuestRoot` accepts an already
opened trusted root directory. It walks one validated guest pathname component
at a time from a pinned directory descriptor. It rejects all symlinks (even
in-root links) and refuses non-regular files before opening for data I/O.
`read_pair` obtains the dyld name from the executable and opens it in the same
root. Snapshots are bounded by the caller's limit and a 128 MiB hard limit.

The implementation requires genuine, accessible `/proc/self/fd`, and fails
closed if it cannot open an entry there. It assumes a staged root whose directory
ancestry, files and mounts are trusted and stable; it is not a confinement
mechanism for concurrent hostile renames, injected mounts or hard-linked host
files. A symlink-based guest image requires an explicit staged regular-file
path before this reader can use it. Only the Linux host implementation was
exercised; there is no Android/phone verification.

## Isolated Linux mapping proof

The Linux x86-64 test suite launches a disposable child with only synthetic
input. The child consumes the byte recipe: it first reserves exact
`MAP_FIXED_NOREPLACE` ranges with no permissions, keeps the stack guard
inaccessible, initializes writable non-executable pages, then sets the final
per-region protection. All leases are dropped if any step fails. Tests inspect
the actual child mappings and verify the initialized bytes, refusal to replace
an occupied page, and cleanup after a simulated final-protection failure.

This consumer is test-only and cannot be linked into the production crate.
It does not execute a guest instruction or parse Apple files. There is no
Android mapping verification, seccomp/trap setup, signing change or phone boot.

## Single staged startup inspection entry

Run `ikernel-loader plan STAGED_ROOT /sbin/launchd [PAGE_SIZE]` to inspect a
trusted staged root. The host and Android builds use the same entry. A successful
plan reports segment counts, byte budget, and the planned ARM64 PC/SP. Like the
reference's standalone dyld entry, the remaining general registers start at
zero. A zero exit status means the plan is valid; the output still says
`NOT READY: guest not started`. There is no run subcommand.

The command does not inherit the host's environment into the guest or read
untrusted executable paths outside the staged root. It does not reserve live
mappings, enter an ARM64 context, start a guest, or certify image signatures.
To reach a real Android boot the remaining work includes a confined production
mapping process, signature and policy enforcement, shared cache and live commpage mapping,
and a Darwin trap/IPC path wired into process execution. This CLI is not wired
into a OneiOS build, APK, switch, or release.

## ARM64 commpage

The staged planner reserves the two fixed 16 KiB commpage ranges from
`kernel/vm.h` and rejects code or stacks that overlap either range. The
`commpage` module encodes the bytes from `kernel/commpage.cpp` and converts
host counter ticks to the 24 MHz Darwin timebase. It advertises direct counter
access only when the host counter runs at 24 MHz. The future ARM64 runner
supplies the host capabilities and clock samples and installs both pages with
guest read-only protection.
