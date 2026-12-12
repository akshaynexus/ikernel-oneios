# Rust Mach message decoder

An allocation-free, slice-only structural decoder for LP64 little-endian Mach
messages, including mixed-size descriptor arrays. It exposes port names, wire
dispositions and out-of-line metadata as data, not as rights. It never reads an
out-of-line address. Bytes past the header's declared size are not interpreted.

The layout comes from the public
[XNU Mach message interface](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/message.h).
Descriptor coverage and the 1,024-entry limit follow
[`kernel/ipc.cpp` at 8ef4993](https://github.com/akshaynexus/ikernel-oneios/blob/8ef4993ca195a1fe4889aa9bb4bfd239985fbf22/kernel/ipc.cpp).
The implementation uses the layouts only and does not copy APSL source.

Run `cargo test --locked --manifest-path rust/ikernel-ipc/Cargo.toml`.
This crate isn't wired into the C++ kernel. Send/receive policy, port-space
validation, translation of errors to Mach return codes, quotas on out-of-line
data, and device behavior aren't implemented or verified here.
