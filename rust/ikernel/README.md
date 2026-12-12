# Rust ikernel

This crate starts the shared ABI that the Rust implementations of Mach, BSD,
VM, threads, and process startup will use. The ARM64 register contract in
`src/trap.rs` follows `kernel/trap.{h,cpp}`. It decodes direct and indirect BSD
calls, Mach calls, the two ARM clock selectors, and the platform thread-data
calls. It encodes BSD results and the carry flag and preserves the registers
outside each result's ABI.

The dispatcher rejects out-of-range selectors before routing. The port
accepts both zero-extended and sign-extended clock selectors from the
reference. Unknown platform selectors return a typed error.

Run `cargo test --locked --offline` in this crate for host ABI tests.
The staged loader and Mach IPC libraries in the neighboring crates continue
to be tested separately. A confined Android runner still needs to validate
the entry context and dispatch these calls to handlers.
