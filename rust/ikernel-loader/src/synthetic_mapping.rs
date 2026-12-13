// SPDX-License-Identifier: GPL-3.0-or-later
//
// Synthetic Linux x86-64 child-process proof only. Not built into the library.

#![allow(unsafe_code)]

use super::{
    dyld_command, image, material_dyld, materialize, segment, text, ImageKind, PAGE, TEXT,
};
use crate::materialize::{Materialization, Region, Source};
use std::ffi::{c_int, c_void};
use std::io;
use std::ops::Range;
use std::process::Command;

const PROT_NONE: c_int = 0;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const PROT_EXEC: c_int = 4;
const MAP_PRIVATE: c_int = 2;
const MAP_ANONYMOUS: c_int = 0x20;
const MAP_FIXED_NOREPLACE: c_int = 0x10_0000;
const CHILD_MARKER: &str = "IKERNEL_SYNTHETIC_MAPPING_CHILD";
const CHILD_TEST: &str = "tests::synthetic_mapping::mapping_isolated_child";
const SENTINEL: &str = "synthetic mapping child passed";

unsafe extern "C" {
    fn getpagesize() -> c_int;
    fn mmap(
        address: *mut c_void,
        len: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(address: *mut c_void, len: usize, prot: c_int) -> c_int;
    fn munmap(address: *mut c_void, len: usize) -> c_int;
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

struct Lease {
    address: *mut c_void,
    len: usize,
}

impl Lease {
    fn reserve(range: Range<u64>) -> io::Result<Self> {
        // SAFETY: getpagesize takes no arguments and has no preconditions.
        let page = u64::try_from(unsafe { getpagesize() })
            .ok()
            .filter(|n| n.is_power_of_two())
            .ok_or_else(|| invalid("unusable host page size"))?;
        let len = range
            .end
            .checked_sub(range.start)
            .filter(|&n| n != 0 && n.is_multiple_of(page))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or_else(|| invalid("unaligned, empty or oversized lease"))?;
        let address = usize::try_from(range.start).map_err(|_| invalid("address too large"))?;
        if range.start < page || !range.start.is_multiple_of(page) {
            return Err(invalid("unaligned or low lease address"));
        }
        let requested = address as *mut c_void;
        // SAFETY: page-aligned in our synthetic guest range, anonymous fd/offset,
        // opaque addresses only. NOREPLACE must never overwrite other pages.
        let actual = unsafe {
            mmap(
                requested,
                len,
                PROT_NONE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
                -1,
                0,
            )
        };
        if actual as usize == usize::MAX {
            return Err(io::Error::last_os_error());
        }
        let lease = Self {
            address: actual,
            len,
        };
        // Older Linux kernels can ignore unknown mmap flags and return elsewhere.
        // Reject that result and drop only the actual lease, never the requested one.
        if actual != requested {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "non-exact NOREPLACE allocation",
            ));
        }
        Ok(lease)
    }

    fn change_protection(&mut self, protection: c_int) -> io::Result<()> {
        if protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
            || protection & (PROT_WRITE | PROT_EXEC) == (PROT_WRITE | PROT_EXEC)
        {
            return Err(invalid("unsafe protection"));
        }
        // SAFETY: this lease exclusively owns the original mapped range and
        // its lifetime ends only after this borrow of the object ends.
        if unsafe { mprotect(self.address, self.len, protection) } != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn initialize(&mut self, region: &Region<'_>, fail_before_final: bool) -> io::Result<()> {
        let extent = region.vm();
        if extent.start != self.address as u64 || extent.end - extent.start != self.len as u64 {
            return Err(invalid("recipe does not match lease"));
        }
        self.change_protection(PROT_READ | PROT_WRITE)?;
        {
            // SAFETY: the exclusively owned anonymous lease is initialized by
            // Linux and was just made RW, not executable. No slice survives
            // into the following mprotect or Drop.
            let bytes = unsafe { std::slice::from_raw_parts_mut(self.address.cast(), self.len) };
            region
                .write_to(bytes)
                .map_err(|_| invalid("invalid byte recipe"))?;
        }
        if fail_before_final {
            return Err(io::Error::other("synthetic final-protection failure"));
        }
        self.change_protection(region.initial_protection().bits() as c_int)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // SAFETY: every successful mmap above transfers exactly one lease, and
        // no code remaps these pages (RAII also releases on partial failure).
        unsafe { munmap(self.address, self.len) };
    }
}

fn map_recipes(recipes: &Materialization<'_>, fail_at: Option<usize>) -> io::Result<Vec<Lease>> {
    let plan = recipes.startup();
    let stack = recipes.stack();
    let regions = recipes
        .executable()
        .iter()
        .chain(recipes.dylinker())
        .chain(std::iter::once(&stack));
    // Reserve all loadable regions and guards before making even one writable.
    let mut loadable = regions
        .clone()
        .map(|region| Lease::reserve(region.vm()))
        .collect::<io::Result<Vec<_>>>()?;
    // Linux generally cannot reserve from address zero. Do not overwrite or
    // change anything there: prove the entire guard starts out unmapped.
    for guard in plan
        .executable
        .page_zero
        .iter()
        .chain(plan.dylinker.page_zero.iter())
    {
        if guard.start == 0
            && child_maps()?
                .iter()
                .any(|(extent, _)| extent.start < guard.end && guard.start < extent.end)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "page-zero guard is occupied",
            ));
        }
    }
    let mut guards = plan
        .executable
        .page_zero
        .iter()
        .chain(plan.dylinker.page_zero.iter())
        .filter(|range| range.start != 0) // Address-zero guards stay unmapped.
        .chain(std::iter::once(&plan.stack.guard))
        .cloned()
        .map(Lease::reserve)
        .collect::<io::Result<Vec<_>>>()?;
    for (i, (region, lease)) in regions.zip(&mut loadable).enumerate() {
        lease.initialize(region, fail_at == Some(i))?;
    }
    loadable.append(&mut guards);
    Ok(loadable)
}

fn child_maps() -> io::Result<Vec<(Range<u64>, String)>> {
    let maps = std::fs::read_to_string("/proc/self/maps")?;
    maps.lines()
        .map(|line| {
            let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid process mapping");
            let (range, remainder) = line.split_once(' ').ok_or_else(bad)?;
            let (start, end) = range.split_once('-').ok_or_else(bad)?;
            let start = u64::from_str_radix(start, 16).map_err(|_| bad())?;
            let end = u64::from_str_radix(end, 16).map_err(|_| bad())?;
            let protection = remainder.get(..4).ok_or_else(bad)?;
            Ok((start..end, protection.into()))
        })
        .collect()
}

fn map_flags(address: u64) -> Option<String> {
    child_maps()
        .unwrap()
        .into_iter()
        .find_map(|(extent, flags)| extent.contains(&address).then_some(flags))
}

#[test]
fn mapping_test_runs_only_in_an_isolated_child() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD_TEST, "--nocapture"])
        .env(CHILD_MARKER, "yes")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains(SENTINEL),
        "mapping child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn mapping_isolated_child() {
    if std::env::var_os(CHILD_MARKER).as_deref() != Some(std::ffi::OsStr::new("yes")) {
        return;
    }
    let executable = image(
        ImageKind::Executable,
        vec![
            segment(b"__PAGEZERO", 0, TEXT, 0, 0, 0),
            text(),
            dyld_command(b"/usr/lib/dyld"),
            segment(b"__DATA", TEXT + PAGE, PAGE, PAGE, PAGE, 3),
        ],
    );
    let dylinker = material_dyld();
    let recipes = materialize(&executable, &dylinker, u64::MAX).unwrap();
    let text = recipes.executable()[0].vm();
    let data = recipes.executable()[1].vm();
    let dyld = &recipes.dylinker()[0];
    let dyld_vm = dyld.vm();
    let stack = recipes.stack();
    let guard = recipes.startup().stack.guard.clone();
    assert!(matches!(dyld.source(), Source::DynamicLinker(_)));

    // A pre-existing page later in the plan blocks reservations and survives
    // untouched. Every lease acquired earlier in this attempt must be undone.
    {
        let mut marker = Lease::reserve(dyld_vm.start..dyld_vm.start + PAGE).unwrap();
        marker.change_protection(PROT_READ | PROT_WRITE).unwrap();
        assert!(marker.change_protection(PROT_WRITE | PROT_EXEC).is_err());
        // SAFETY: writer and subsequent reader refer to an owned writable page.
        unsafe { marker.address.cast::<u8>().write(0xd7) };
        assert!(map_recipes(&recipes, None).is_err());
        assert_eq!(map_flags(text.start), None);
        assert_eq!(map_flags(data.start), None);
        assert_eq!(unsafe { marker.address.cast::<u8>().read() }, 0xd7);
    }

    // Inject failure after several regions were initialized and at least one
    // got RX protection. A fresh successful mapping below also proves cleanup.
    let Err(error) = map_recipes(&recipes, Some(2)) else {
        panic!("injected failure was not observed");
    };
    assert_eq!(error.to_string(), "synthetic final-protection failure");
    assert_eq!(map_flags(text.start), None);
    assert_eq!(map_flags(dyld_vm.start), None);
    assert_eq!(map_flags(guard.start), None);

    {
        let _leases = map_recipes(&recipes, None).unwrap();
        assert_eq!(map_flags(text.start).as_deref(), Some("r-xp"));
        assert_eq!(map_flags(data.start).as_deref(), Some("rw-p"));
        assert_eq!(map_flags(dyld_vm.start).as_deref(), Some("r-xp"));
        assert_eq!(map_flags(stack.vm().start).as_deref(), Some("rw-p"));
        assert_eq!(map_flags(guard.start).as_deref(), Some("---p"));
        assert_eq!(map_flags(PAGE), None);
        // SAFETY: these addresses were verified as readable range interiors
        // above, within live leases; no function pointer is ever constructed.
        let byte_at = |address: u64| unsafe { (address as *const u8).read() };
        assert_eq!(byte_at(dyld_vm.start + 0x1000), 0x42);
        assert_eq!(byte_at(dyld_vm.end - 1), 0);
        assert_eq!(byte_at(stack.vm().start), 0);
        let sp = recipes.startup().stack.sp;
        assert_eq!(byte_at(sp), recipes.startup().stack.bytes[0]);
    }
    assert_eq!(map_flags(stack.vm().start), None);
    assert_eq!(map_flags(guard.start), None);
    println!("{SENTINEL}");
}
