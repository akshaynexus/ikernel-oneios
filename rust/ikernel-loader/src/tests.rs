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
