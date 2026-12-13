// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::Command;

const PAGE: usize = 16 * 1024;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("ikernel-cli-fixture-{}-{now}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put32(buffer: &mut [u8], at: usize, value: u32) {
    buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(buffer: &mut [u8], at: usize, value: u64) {
    buffer[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn fake_image(dylinker: bool) -> Vec<u8> {
    let mut bytes = vec![0; PAGE];
    put32(&mut bytes, 0, 0xfeedfacf);
    put32(&mut bytes, 4, 0x0100_000c);
    put32(&mut bytes, 12, if dylinker { 7 } else { 2 });
    put32(&mut bytes, 16, 2);
    let second_size = if dylinker { 288 } else { 32 };
    put32(&mut bytes, 20, 72 + second_size);
    let segment = &mut bytes[32..104];
    put32(segment, 0, 0x19);
    put32(segment, 4, 72);
    segment[8..14].copy_from_slice(b"__TEXT");
    put64(segment, 24, if dylinker { 0 } else { 0x1_0000_0000 });
    put64(segment, 32, PAGE as u64);
    put64(segment, 48, PAGE as u64);
    put32(segment, 56, 5);
    put32(segment, 60, 5);
    let command = &mut bytes[104..];
    put32(command, 4, second_size);
    if dylinker {
        put32(command, 0, 5);
        put32(command, 8, 6);
        put32(command, 12, 68);
        put64(command, 272, 0x1000);
    } else {
        put32(command, 0, 0xe);
        put32(command, 8, 12);
        command[12..25].copy_from_slice(b"/usr/lib/dyld");
    }
    bytes
}

#[test]
fn command_plans_a_real_synthetic_file_pair_but_never_runs_it() {
    let root = Temp::new();
    fs::create_dir_all(root.0.join("usr/lib")).unwrap();
    fs::create_dir(root.0.join("sbin")).unwrap();
    fs::write(root.0.join("sbin/launchd"), fake_image(false)).unwrap();
    let dyld = root.0.join("usr/lib/dyld");
    fs::write(&dyld, fake_image(true)).unwrap();
    let run = |verb| {
        Command::new(env!("CARGO_BIN_EXE_ikernel-loader"))
            .arg(verb)
            .arg(&root.0)
            .arg("/sbin/launchd")
            .output()
            .unwrap()
    };
    let plan = run("plan");
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let report = String::from_utf8(plan.stdout).unwrap();
    assert!(report.starts_with("NOT READY: guest not started; "));
    assert!(report.contains("executable_segments=1 dylinker_segments=1 mapped_bytes=8421376"));
    assert!(report.contains("arm64_pc=0x104001000"));
    let run_attempt = run("run");
    assert_eq!(run_attempt.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&run_attempt.stderr).contains("No guest run mode"));
    fs::remove_file(dyld).unwrap();
    let missing = run("plan");
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("NOT READY: guest not started"));
}

#[test]
fn staged_image_cannot_overlap_either_commpage() {
    use ikernel_loader::commpage::RESERVED;

    let root = Temp::new();
    fs::create_dir_all(root.0.join("usr/lib")).unwrap();
    fs::create_dir(root.0.join("sbin")).unwrap();
    fs::write(root.0.join("usr/lib/dyld"), fake_image(true)).unwrap();
    for page in RESERVED {
        let mut image = fake_image(false);
        put64(&mut image, 32 + 24, page.start);
        fs::write(root.0.join("sbin/launchd"), image).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_ikernel-loader"))
            .args(["plan"])
            .arg(&root.0)
            .arg("/sbin/launchd")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains("AddressCollision"));
    }
}
