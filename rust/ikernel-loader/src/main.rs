// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

use std::process::ExitCode;

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn main() -> ExitCode {
    use ikernel_loader::input::GuestRoot;
    use ikernel_loader::inspection::{inspect, InspectOptions, Inspection};
    use std::fs::File;
    use std::os::unix::ffi::OsStrExt;

    const USAGE: &str =
        "Usage: ikernel-loader plan STAGED_ROOT /absolute/guest/executable [PAGE_SIZE]";
    let mut args = std::env::args_os().skip(1);
    let Some(command) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if command == "--help" || command == "-h" {
        println!("{USAGE}\nPlan only. Does not map or start a guest.");
        return ExitCode::SUCCESS;
    }
    let (Some(root), Some(program)) = (args.next(), args.next()) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if command != "plan" {
        eprintln!("{USAGE}\nNo guest run mode is available.");
        return ExitCode::from(2);
    }
    let mut options = InspectOptions::default();
    if let Some(page_size) = args.next() {
        let page_size = page_size.to_str().and_then(|value| value.parse().ok());
        let Some(page_size) = page_size else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        options.page_size = page_size;
    }
    if args.next().is_some() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let root = match File::open(root)
        .map_err(Into::into)
        .and_then(GuestRoot::from_directory)
    {
        Ok(root) => root,
        Err(error) => {
            eprintln!("{}: staged root rejected: {error:?}", Inspection::STATUS);
            return ExitCode::FAILURE;
        }
    };
    match inspect(&root, program.as_os_str().as_bytes(), options) {
        Ok(report) => {
            println!(
                "{}; executable_segments={} dylinker_segments={} mapped_bytes={} stack_bytes={} arm64_pc={:#x} arm64_sp={:#x}",
                Inspection::STATUS, report.executable_segments, report.dylinker_segments,
                report.mapped_bytes, report.stack_payload_bytes, report.arm64.pc, report.arm64.sp,
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}: staged image rejected: {error:?}", Inspection::STATUS);
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn main() -> ExitCode {
    eprintln!("NOT READY: staged root input is unsupported on this platform");
    ExitCode::FAILURE
}
