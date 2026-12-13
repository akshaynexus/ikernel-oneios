// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const PAGE: u64 = 0x4000;
const TEXT: u64 = 0x100000000;

fn put32(buf: &mut [u8], i: usize, x: u32) {
    buf[i..i + 4].copy_from_slice(&x.to_le_bytes());
}

fn put64(buf: &mut [u8], i: usize, x: u64) {
    buf[i..i + 8].copy_from_slice(&x.to_le_bytes());
}

fn segment(name: &[u8], vm: u64, len: u64, off: u64, size: u64, prot: u32) -> Vec<u8> {
    let mut cmd = vec![0; SEGMENT];
    put32(&mut cmd, 0, LC_SEGMENT_64);
    put32(&mut cmd, 4, SEGMENT as u32);
    cmd[8..8 + name.len()].copy_from_slice(name);
    put64(&mut cmd, 24, vm);
    put64(&mut cmd, 32, len);
    put64(&mut cmd, 40, off);
    put64(&mut cmd, 48, size);
    put32(&mut cmd, 56, prot);
    put32(&mut cmd, 60, prot);
    cmd
}

fn thread(pc: u64) -> Vec<u8> {
    let mut cmd = vec![0; 16 + 34 * 8];
    let size = cmd.len() as u32;
    put32(&mut cmd, 0, LC_UNIXTHREAD);
    put32(&mut cmd, 4, size);
    put32(&mut cmd, 8, 6);
    put32(&mut cmd, 12, 68);
    put64(&mut cmd, 16 + 32 * 8, pc);
    cmd
}

fn image(kind: ImageKind, cmds: Vec<Vec<u8>>) -> Vec<u8> {
    let mut data = vec![0; 2 * PAGE as usize];
    put32(&mut data, 0, MAGIC);
    put32(&mut data, 4, ARM64);
    put32(&mut data, 8, 0x8000_0002);
    put32(&mut data, 12, kind as u32);
    put32(&mut data, 16, cmds.len() as u32);
    put32(&mut data, 20, cmds.iter().map(|c| c.len() as u32).sum());
    let mut start = HEADER;
    for cmd in cmds {
        data[start..start + cmd.len()].copy_from_slice(&cmd);
        start += cmd.len();
    }
    data
}

fn text() -> Vec<u8> {
    segment(b"__TEXT", TEXT, PAGE, 0, PAGE, 5)
}

fn exec(cmds: Vec<Vec<u8>>) -> Result<Plan, Error> {
    plan(
        &image(ImageKind::Executable, cmds),
        ImageKind::Executable,
        PAGE,
    )
}

#[test]
fn guard_and_file_backed_and_zero_fill_ranges() {
    let plan = exec(vec![
        segment(b"__PAGEZERO", 0, TEXT, 0, 0, 0),
        text(),
        segment(b"__DATA", TEXT + PAGE, 2 * PAGE, PAGE, PAGE - 1, 3),
        thread(TEXT + 0x1000),
    ])
    .unwrap();
    assert_eq!(plan.header_address, TEXT);
    assert_eq!(plan.page_zero, Some(0..TEXT));
    assert_eq!(plan.unixthread_pc, Some(TEXT + 0x1000));
    assert_eq!(plan.segments[1].file, PAGE..2 * PAGE - 1);
    assert_eq!(plan.segments[1].vm, (TEXT + PAGE)..(TEXT + 3 * PAGE));
}

#[test]
fn dyld_can_be_linked_at_zero() {
    let mut version = vec![0; 24];
    put32(&mut version, 0, LC_BUILD_VERSION);
    put32(&mut version, 4, 24);
    put32(&mut version, 8, 2);
    let data = image(
        ImageKind::DynamicLinker,
        vec![
            segment(b"__TEXT", 0, PAGE, 0, PAGE, 5),
            version,
            thread(0x1000),
        ],
    );
    let result = plan(&data, ImageKind::DynamicLinker, PAGE).unwrap();
    assert_eq!(result.header_address, 0);
    assert_eq!(result.platform, 2);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::WrongFileType)
    );
}

#[test]
fn rejects_x86_and_unsupported_subtype() {
    let mut data = image(ImageKind::Executable, vec![text()]);
    put32(&mut data, 4, 0x01000007);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::UnsupportedCpu)
    );
    put32(&mut data, 4, ARM64);
    put32(&mut data, 8, 0x80000003);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::UnsupportedCpu)
    );
}

#[test]
fn rejects_truncated_table_and_thin_segment_data() {
    let data = image(ImageKind::Executable, vec![text()]);
    assert_eq!(
        plan(&data[..31], ImageKind::Executable, PAGE),
        Err(Error::TruncatedHeader)
    );
    assert_eq!(
        plan(&data[..40], ImageKind::Executable, PAGE),
        Err(Error::InvalidCommandTable)
    );
    assert_eq!(
        plan(&data[..PAGE as usize - 1], ImageKind::Executable, PAGE),
        Err(Error::InvalidSegment)
    );
}

#[test]
fn rejects_invalid_command_sizes_and_section_count() {
    let mut cmd = text();
    put32(&mut cmd, 4, 7);
    assert_eq!(exec(vec![cmd]), Err(Error::InvalidLoadCommand));
    let mut cmd = text();
    put32(&mut cmd, 64, u32::MAX);
    assert_eq!(exec(vec![cmd]), Err(Error::InvalidLoadCommand));
}

#[test]
fn rejects_overflow_and_out_of_bounds_segments() {
    for cmd in [
        segment(b"__DATA", u64::MAX - PAGE + 1, PAGE, 0, 0, 3),
        segment(b"__DATA", TEXT + PAGE, u64::MAX, 0, 0, 3),
        segment(b"__DATA", TEXT + PAGE, PAGE, u64::MAX - PAGE + 1, PAGE, 3),
        segment(b"__DATA", TEXT + PAGE, PAGE * 2, PAGE, PAGE + 1, 3),
        segment(b"__DATA", TEXT + PAGE, PAGE - 1, PAGE, PAGE, 3),
    ] {
        assert_eq!(exec(vec![text(), cmd]), Err(Error::InvalidSegment));
    }
}

#[test]
fn rejects_page_rounded_overlap_and_guard_overlap() {
    let longer = segment(b"__TEXT", TEXT, PAGE + 1, 0, PAGE, 5);
    let alias = segment(b"__DATA", TEXT + PAGE, PAGE, PAGE, PAGE, 3);
    assert_eq!(exec(vec![longer, alias]), Err(Error::OverlappingVm));
    let guard = segment(b"__PAGEZERO", 0, TEXT + 1, 0, 0, 0);
    assert_eq!(exec(vec![guard, text()]), Err(Error::OverlappingVm));
}

#[test]
fn rejects_file_overlap_and_bad_entry_points() {
    let alias = segment(b"__DATA", TEXT + PAGE, PAGE, 0, PAGE, 3);
    assert_eq!(exec(vec![text(), alias]), Err(Error::OverlappingFile));
    assert_eq!(
        exec(vec![text(), thread(TEXT + PAGE)]),
        Err(Error::InvalidEntry)
    );
    assert_eq!(
        exec(vec![text(), thread(TEXT + 1)]),
        Err(Error::InvalidEntry)
    );
}

#[test]
fn rejects_unmapped_header_and_unsupported_protections() {
    let data = segment(b"__DATA", TEXT, PAGE, PAGE, PAGE, 3);
    assert_eq!(exec(vec![data]), Err(Error::MissingMappedHeader));
    let mut cmd = text();
    put32(&mut cmd, 60, 7);
    assert_eq!(exec(vec![cmd]), Err(Error::InvalidSegment));
}

fn u32be(buf: &mut [u8], i: usize, x: u32) {
    buf[i..i + 4].copy_from_slice(&x.to_be_bytes());
}

fn u64be(buf: &mut [u8], i: usize, x: u64) {
    buf[i..i + 8].copy_from_slice(&x.to_be_bytes());
}

fn universal(wide: bool) -> Vec<u8> {
    let width = if wide { 32 } else { 20 };
    let mut out = vec![0; 5 * PAGE as usize];
    u32be(&mut out, 0, if wide { 0xcafebabf } else { 0xcafebabe });
    u32be(&mut out, 4, 2);
    for (i, subtype) in [0, 0x8000_0002].into_iter().enumerate() {
        let at = 8 + i * width;
        let address = (1 + i as u64 * 2) * PAGE;
        u32be(&mut out, at, ARM64);
        u32be(&mut out, at + 4, subtype);
        if wide {
            u64be(&mut out, at + 8, address);
            u64be(&mut out, at + 16, 2 * PAGE);
            u32be(&mut out, at + 24, 14);
        } else {
            u32be(&mut out, at + 8, address as u32);
            u32be(&mut out, at + 12, 2 * PAGE as u32);
            u32be(&mut out, at + 16, 14);
        }
        let mut slice = image(ImageKind::Executable, vec![text()]);
        put32(&mut slice, 8, subtype);
        out[address as usize..(address + 2 * PAGE) as usize].copy_from_slice(&slice);
    }
    out
}

#[test]
fn universal_slice_order_and_arm64e_preference_for_both_widths() {
    for wide in [false, true] {
        let data = universal(wide);
        let first = plan(&data, ImageKind::Executable, PAGE).unwrap();
        assert_eq!(first.slice, PAGE..3 * PAGE);
        assert_eq!(first.segments[0].file, 0..PAGE);
        let second = plan_with_selection(
            &data,
            ImageKind::Executable,
            PAGE,
            SliceSelection::PreferArm64e,
        )
        .unwrap();
        assert_eq!(second.slice, 3 * PAGE..5 * PAGE);
    }
}

#[test]
fn rejects_universal_overlap_mismatched_cpu_and_whole_file_bleed() {
    let mut data = universal(false);
    u32be(&mut data, 20, 3 * PAGE as u32);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::OverlappingFatSlices)
    );
    let mut data = universal(false);
    put32(&mut data, PAGE as usize + 4, 7);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::InvalidFatSlice)
    );
    let mut data = universal(false);
    u32be(&mut data, 20, PAGE as u32 / 2);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::InvalidSegment)
    );
}

#[test]
fn rejects_universal_table_alignment_and_overflow() {
    let data = universal(false);
    assert_eq!(
        plan(&data[..20], ImageKind::Executable, PAGE),
        Err(Error::InvalidFatTable)
    );
    let mut data = universal(false);
    u32be(&mut data, 16, PAGE as u32 + 1);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::InvalidFatSlice)
    );
    let mut data = universal(true);
    u64be(&mut data, 16, u64::MAX);
    assert_eq!(
        plan(&data, ImageKind::Executable, PAGE),
        Err(Error::InvalidFatSlice)
    );
}

fn dyld_command(path: &[u8]) -> Vec<u8> {
    let size = (13 + path.len()).next_multiple_of(8);
    let mut cmd = vec![0; size];
    put32(&mut cmd, 0, LC_LOAD_DYLINKER);
    put32(&mut cmd, 4, size as u32);
    put32(&mut cmd, 8, 12);
    cmd[12..12 + path.len()].copy_from_slice(path);
    cmd
}

fn main_command(entry: u64, stack: u64) -> Vec<u8> {
    let mut cmd = vec![0; 24];
    put32(&mut cmd, 0, LC_MAIN);
    put32(&mut cmd, 4, 24);
    put64(&mut cmd, 8, entry);
    put64(&mut cmd, 16, stack);
    cmd
}

#[test]
fn extracts_main_entry_and_guest_dylinker_bytes() {
    let p = exec(vec![
        text(),
        main_command(0x1000, 0x80000),
        dyld_command(b"/usr/lib/dyld"),
    ])
    .unwrap();
    assert_eq!(
        p.main_entry,
        Some(MainEntry {
            file_offset: 0x1000,
            address: TEXT + 0x1000,
            stack_size: 0x80000
        })
    );
    assert_eq!(
        p.dylinker_path.as_deref(),
        Some(b"/usr/lib/dyld".as_slice())
    );
    assert_eq!(p.slice, 0..2 * PAGE);
}

#[test]
fn rejects_bad_main_entry_and_duplicate_entry_command() {
    for pc in [0, 0x1001, PAGE, u64::MAX] {
        assert_eq!(
            exec(vec![text(), main_command(pc, 0)]),
            Err(Error::InvalidEntry)
        );
    }
    assert_eq!(
        exec(vec![text(), main_command(0x1000, 0), thread(TEXT + 0x1000)]),
        Err(Error::DuplicateEntry)
    );
    let nonexec = segment(b"__TEXT", TEXT, PAGE, 0, PAGE, 1);
    assert_eq!(
        exec(vec![nonexec, main_command(0x1000, 0)]),
        Err(Error::InvalidEntry)
    );
}

#[test]
fn rejects_bad_dylinker_paths_offsets_and_duplicates() {
    for path in [b"relative".as_slice(), b"/../dyld", b"/", b"/usr//dyld"] {
        assert_eq!(
            exec(vec![text(), dyld_command(path)]),
            Err(Error::InvalidDylinker)
        );
    }
    let mut cmd = dyld_command(b"/usr/lib/dyld");
    put32(&mut cmd, 8, u32::MAX);
    assert_eq!(exec(vec![text(), cmd]), Err(Error::InvalidDylinker));
    let mut cmd = dyld_command(b"/usr/lib/dyld");
    cmd[12..]
        .iter_mut()
        .filter(|byte| **byte == 0)
        .for_each(|byte| *byte = b'x');
    assert_eq!(exec(vec![text(), cmd]), Err(Error::InvalidDylinker));
    assert_eq!(
        exec(vec![text(), dyld_command(b"/a"), dyld_command(b"/b")]),
        Err(Error::DuplicateDylinker)
    );
}

fn startup(
    dyld_path: &[u8],
    dyld_pc: Option<u64>,
    exe_slide: u64,
    dyld_slide: u64,
    reserved: &[Range<u64>],
    strings: crate::startup::ProcessStrings<'_>,
) -> Result<crate::startup::StartupPlan, crate::startup::StartupError> {
    use crate::startup::{prepare_startup, GuestImage, GuestLayout, DEFAULT_STACK_TOP};
    let exe = image(
        ImageKind::Executable,
        vec![
            segment(b"__PAGEZERO", 0, TEXT, 0, 0, 0),
            text(),
            dyld_command(b"/usr/lib/dyld"),
            main_command(0x1000, 0),
        ],
    );
    let mut dyld_commands = vec![segment(b"__TEXT", 0, PAGE, 0, PAGE, 5)];
    if let Some(pc) = dyld_pc {
        dyld_commands.push(thread(pc));
    }
    let dyld = image(ImageKind::DynamicLinker, dyld_commands);
    prepare_startup(
        GuestImage {
            guest_path: b"/sbin/launchd",
            bytes: &exe,
        },
        GuestImage {
            guest_path: dyld_path,
            bytes: &dyld,
        },
        GuestLayout {
            page_size: PAGE,
            address_space: 0..0x200000000,
            reserved,
            executable_slide: exe_slide,
            dylinker_slide: dyld_slide,
            stack_top: DEFAULT_STACK_TOP,
        },
        strings,
    )
}

fn empty_strings() -> crate::startup::ProcessStrings<'static> {
    crate::startup::ProcessStrings {
        arguments: &[],
        environment: &[],
        apple: &[],
    }
}

#[test]
fn computes_slid_dyld_entry_and_a_darwin_initial_stack() {
    use crate::startup::{ProcessStrings, DEFAULT_STACK_SIZE, DEFAULT_STACK_TOP};
    let image = startup(
        b"/usr/lib/dyld",
        Some(0x1000),
        PAGE,
        TEXT + 4 * PAGE,
        &[],
        ProcessStrings {
            arguments: &[b"launchd", b"arg2"],
            environment: &[b"KEY=value"],
            apple: &[b"fixture=yes"],
        },
    )
    .unwrap();
    assert_eq!(image.pc, TEXT + 4 * PAGE + 0x1000);
    assert_eq!(
        image.executable.main_entry.unwrap().address,
        TEXT + PAGE + 0x1000
    );
    assert_eq!(image.executable.page_zero, Some(0..TEXT));
    let stack = image.stack;
    let lo = DEFAULT_STACK_TOP - DEFAULT_STACK_SIZE;
    assert_eq!(stack.range, lo..DEFAULT_STACK_TOP);
    assert_eq!(stack.guard, lo - PAGE..lo);
    assert_eq!(stack.sp % 16, 0);
    assert_eq!(stack.bytes.len() as u64 + stack.sp, DEFAULT_STACK_TOP);
    let pointer = |i: usize| u64le(&stack.bytes, i * 8);
    let string = |i| {
        let offset = (pointer(i) - stack.sp) as usize;
        let bytes = &stack.bytes[offset..];
        &bytes[..bytes.iter().position(|&b| b == 0).unwrap()]
    };
    assert_eq!(pointer(0), TEXT + PAGE);
    assert_eq!(pointer(1), 2);
    assert_eq!(string(2), b"launchd");
    assert_eq!(string(3), b"arg2");
    assert_eq!(pointer(4), 0);
    assert_eq!(string(5), b"KEY=value");
    assert_eq!(pointer(6), 0);
    assert_eq!(string(7), b"executable_path=/sbin/launchd");
    assert_eq!(string(8), b"fixture=yes");
    assert_eq!(pointer(9), 0);
}

#[test]
fn startup_rejects_dyld_mismatch_and_missing_pc() {
    use crate::startup::StartupError;
    assert_eq!(
        startup(
            b"/usr/lib/not-dyld",
            Some(0x1000),
            0,
            TEXT + PAGE,
            &[],
            empty_strings()
        ),
        Err(StartupError::UnexpectedDylinker)
    );
    assert_eq!(
        startup(b"/usr/lib/dyld", None, 0, TEXT + PAGE, &[], empty_strings()),
        Err(StartupError::MissingDylinkerEntry)
    );
}

#[test]
fn startup_rejects_collisions_and_slide_errors() {
    use crate::startup::{StartupError, DEFAULT_STACK_SIZE, DEFAULT_STACK_TOP};
    let run = |slide, reserved: &[Range<u64>]| {
        startup(
            b"/usr/lib/dyld",
            Some(0x1000),
            0,
            slide,
            reserved,
            empty_strings(),
        )
    };
    assert_eq!(run(TEXT, &[]), Err(StartupError::AddressCollision));
    assert_eq!(run(TEXT - PAGE, &[]), Err(StartupError::AddressCollision));
    let guard_lo = DEFAULT_STACK_TOP - DEFAULT_STACK_SIZE - PAGE;
    assert_eq!(run(guard_lo, &[]), Err(StartupError::AddressCollision));
    let reserved = guard_lo..guard_lo + PAGE;
    assert_eq!(
        run(TEXT + PAGE, std::slice::from_ref(&reserved)),
        Err(StartupError::AddressCollision)
    );
    assert_eq!(run(TEXT + 1, &[]), Err(StartupError::InvalidLayout));
    assert_eq!(run(0x200000000, &[]), Err(StartupError::InvalidLayout));
    assert_eq!(
        run(u64::MAX - PAGE + 1, &[]),
        Err(StartupError::InvalidLayout)
    );
}

#[test]
fn startup_rejects_embedded_nuls_reserved_keys_and_stack_overflow() {
    use crate::startup::{ProcessStrings, StartupError, DEFAULT_STACK_SIZE};
    let run = |arguments: &[&[u8]], apple: &[&[u8]]| {
        startup(
            b"/usr/lib/dyld",
            Some(0x1000),
            0,
            TEXT + PAGE,
            &[],
            ProcessStrings {
                arguments,
                environment: &[],
                apple,
            },
        )
    };
    assert_eq!(
        run(&[b"bad\0arg".as_slice()], &[]),
        Err(StartupError::InvalidString)
    );
    assert_eq!(
        run(&[], &[b"executable_path=/other".as_slice()]),
        Err(StartupError::InvalidString)
    );
    let huge = vec![b'x'; DEFAULT_STACK_SIZE as usize];
    assert_eq!(run(&[&huge], &[]), Err(StartupError::StackOverflow));
}

fn materialize<'a>(
    executable: &'a [u8],
    dyld: &'a [u8],
    limit: u64,
) -> Result<crate::materialize::Materialization<'a>, crate::materialize::MaterializeError> {
    use crate::materialize::prepare_materialization;
    use crate::startup::{GuestImage, GuestLayout, DEFAULT_STACK_TOP};
    prepare_materialization(
        GuestImage {
            guest_path: b"/sbin/launchd",
            bytes: executable,
        },
        GuestImage {
            guest_path: b"/usr/lib/dyld",
            bytes: dyld,
        },
        GuestLayout {
            page_size: PAGE,
            address_space: 0..0x200000000,
            reserved: &[],
            executable_slide: 0,
            dylinker_slide: TEXT + 8 * PAGE,
            stack_top: DEFAULT_STACK_TOP,
        },
        empty_strings(),
        limit,
    )
}

fn material_exe(text: Vec<u8>) -> Vec<u8> {
    image(
        ImageKind::Executable,
        vec![
            text,
            dyld_command(b"/usr/lib/dyld"),
            segment(b"__DATA", TEXT + PAGE, 2 * PAGE, PAGE, PAGE / 2, 3),
        ],
    )
}

fn material_dyld() -> Vec<u8> {
    let mut data = image(
        ImageKind::DynamicLinker,
        vec![segment(b"__TEXT", 0, PAGE, 0, PAGE - 16, 5), thread(0x1000)],
    );
    data[0x1000] = 0x42;
    data[PAGE as usize - 16] = 0xb0;
    data
}

#[test]
fn materializes_file_payload_and_clears_zero_tails_from_fat_exe_and_dyld() {
    use crate::materialize::Source;
    use crate::startup::DEFAULT_STACK_SIZE;
    let mut thin = material_exe(text());
    thin[PAGE as usize..].fill(0x77);
    put32(&mut thin, 8, 0);
    let mut fat = universal(false);
    fat[PAGE as usize..(3 * PAGE) as usize].copy_from_slice(&thin);
    let dyld = material_dyld();
    let state = materialize(&fat, &dyld, DEFAULT_STACK_SIZE + 4 * PAGE).unwrap();
    assert_eq!(state.committed_bytes(), DEFAULT_STACK_SIZE + 4 * PAGE);
    let data = &state.executable()[1];
    assert_eq!(data.vm(), TEXT + PAGE..TEXT + 3 * PAGE);
    assert_eq!(
        data.source(),
        &Source::Executable(2 * PAGE..2 * PAGE + PAGE / 2)
    );
    assert_eq!(data.initial_protection().bits(), 3);
    assert_eq!(data.maximum_protection().bits(), 3);
    assert_eq!(data.zero_prefix(), 0);
    assert_eq!(data.zero_suffix(), 3 * PAGE as usize / 2);
    let mut buffer = vec![0xab; (2 * PAGE) as usize];
    data.write_to(&mut buffer).unwrap();
    assert!(buffer[..PAGE as usize / 2].iter().all(|&byte| byte == 0x77));
    assert!(buffer[PAGE as usize / 2..].iter().all(|&byte| byte == 0));
    let dyld = &state.dylinker()[0];
    assert_eq!(dyld.source(), &Source::DynamicLinker(0..PAGE - 16));
    assert_eq!(dyld.initial_protection().bits(), 5);
    let mut bytes = vec![0xab; PAGE as usize];
    dyld.write_to(&mut bytes).unwrap();
    assert_eq!(bytes[0x1000], 0x42);
    assert!(bytes[PAGE as usize - 16..].iter().all(|&byte| byte == 0));
}

#[test]
fn materializes_stack_at_top_of_zeroed_writable_range() {
    use crate::materialize::Source;
    let exe = material_exe(text());
    let dyld = material_dyld();
    let state = materialize(&exe, &dyld, u64::MAX).unwrap();
    let stack = state.stack();
    assert_eq!(stack.source(), &Source::Stack);
    assert_eq!(stack.initial_protection().bits(), 3);
    assert_eq!(stack.zero_suffix(), 0);
    let mut buffer = vec![0xab; crate::startup::DEFAULT_STACK_SIZE as usize];
    stack.write_to(&mut buffer).unwrap();
    assert!(buffer[..stack.zero_prefix()].iter().all(|&byte| byte == 0));
    assert_eq!(&buffer[stack.zero_prefix()..], &state.startup().stack.bytes);
}

#[test]
fn materialization_refuses_initial_or_maximum_wx_and_enforces_budget() {
    use crate::materialize::MaterializeError;
    let dyld = material_dyld();
    let exe = material_exe(text());
    assert_eq!(
        materialize(&exe, &dyld, 128).unwrap_err(),
        MaterializeError::MappingLimit
    );
    let mut wx = text();
    put32(&mut wx, 56, 7);
    assert_eq!(
        materialize(&material_exe(wx.clone()), &dyld, u64::MAX).unwrap_err(),
        MaterializeError::WritableExecutable
    );
    put32(&mut wx, 60, 7);
    assert_eq!(
        materialize(&material_exe(wx), &dyld, u64::MAX).unwrap_err(),
        MaterializeError::WritableExecutable
    );
}

#[test]
fn materialization_does_not_touch_wrong_size_destination() {
    use crate::materialize::MaterializeError;
    let exe = material_exe(text());
    let dyld = material_dyld();
    let state = materialize(&exe, &dyld, u64::MAX).unwrap();
    let mut wrong = [0xdb; 32];
    assert_eq!(
        state.executable()[0].write_to(&mut wrong),
        Err(MaterializeError::WrongOutputLength)
    );
    assert_eq!(wrong, [0xdb; 32]);
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod rooted_input {
    use super::*;
    use crate::input::{GuestRoot, InputError};
    use std::fs::{self, DirBuilder, File};
    use std::os::unix::fs::{symlink, DirBuilderExt};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "ikernel-rooted-input-{}-{now}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }

        fn reader(&self) -> GuestRoot {
            GuestRoot::from_directory(File::open(&self.0).unwrap()).unwrap()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rooted_pair_yields_the_actual_materialized_dyld_file_bytes() {
        let root = Temp::new();
        fs::create_dir_all(root.0.join("usr/lib")).unwrap();
        fs::create_dir(root.0.join("sbin")).unwrap();
        let exe = material_exe(text());
        let dyld = material_dyld();
        fs::write(root.0.join("sbin/launchd"), &exe).unwrap();
        fs::write(root.0.join("usr/lib/dyld"), &dyld).unwrap();
        let exact = (exe.len() + dyld.len()) as u64;
        let inputs = root
            .reader()
            .read_pair(b"/sbin/launchd", PAGE, exact)
            .unwrap();
        assert_eq!(inputs.executable().bytes, exe);
        assert_eq!(inputs.dylinker().guest_path, b"/usr/lib/dyld");
        assert_eq!(inputs.dylinker().bytes, dyld);
        let ready =
            materialize(inputs.executable().bytes, inputs.dylinker().bytes, u64::MAX).unwrap();
        let mut buffer = vec![0; PAGE as usize];
        ready.dylinker()[0].write_to(&mut buffer).unwrap();
        assert_eq!(buffer[0x1000], 0x42);
        assert!(matches!(
            root.reader().read_pair(b"/sbin/launchd", PAGE, exact - 1),
            Err(InputError::TooLarge)
        ));
    }

    #[test]
    fn rooted_reader_refuses_leaf_and_directory_symlinks() {
        let root = Temp::new();
        let outside = Temp::new();
        fs::write(outside.0.join("data"), b"outside").unwrap();
        symlink(outside.0.join("data"), root.0.join("leaf")).unwrap();
        symlink(&outside.0, root.0.join("dir")).unwrap();
        assert!(matches!(
            root.reader().read(b"/leaf", 64),
            Err(InputError::Symlink)
        ));
        assert!(matches!(
            root.reader().read(b"/dir/data", 64),
            Err(InputError::Symlink)
        ));
    }

    #[test]
    fn rooted_reader_refuses_unsafe_paths_and_nonregular_storage() {
        let root = Temp::new();
        fs::write(root.0.join("file"), b"inside").unwrap();
        fs::create_dir(root.0.join("dir")).unwrap();
        let reader = root.reader();
        for path in [
            b"file".as_slice(),
            b"/../file",
            b"/dir//file",
            b"/dir/./file",
            b"/file\0ignored",
        ] {
            assert!(matches!(
                reader.read(path, 64),
                Err(InputError::InvalidGuestPath)
            ));
        }
        assert!(matches!(
            reader.read(b"/dir", 64),
            Err(InputError::NotRegularFile)
        ));
        assert!(matches!(
            reader.read(b"/file/data", 64),
            Err(InputError::NotDirectory)
        ));
        assert!(matches!(
            reader.read(b"/file", 4),
            Err(InputError::TooLarge)
        ));
        assert_eq!(reader.read(b"/file", 6).unwrap(), b"inside");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "synthetic_mapping.rs"]
mod synthetic_mapping;
