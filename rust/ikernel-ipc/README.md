# Rust Mach IPC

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
This crate is independent of the C++ kernel. Trap return codes, quotas on
out-of-line data, and device behavior remain integration work.

## Local port space

The `rights` module is standalone process-local bookkeeping. Receive rights,
send user reference counts, distinct send-once names, port sets and dead names
are tracked independently. Releasing a receiver converts existing local send
and send-once rights to dead names. Reusing a slot increments the name's
generation; rather than wrap a stale name into a valid one, the prototype
retires the slot at exhaustion. It follows iDroid's name layout (24-bit index,
8-bit low field, dynamic indices starting at 0x10) but deliberately does not
keep the low field constant on reuse. This is not yet a parity implementation:
no shared objects or rights transfer, requested names, port-set membership,
notifications, or C++/guest integration.

## Local message delivery

The `queue::LocalIpc` API routes plain inline messages through the local port
space. Each receiver has a FIFO bounded by message count and queued bytes.
Sending validates the destination and allocates storage before consuming any
moving send or send-once right. Releasing a receive right drops its messages
and capacity accounting before its slot can be reused.

Receive rewrites the header and writes the eight-byte format-0 trailer using
the layout from iDroid's `kernel/ipc.cpp`. An oversized message stays queued
when the caller requests large-message handling, with the required size and
optional receiving name copied out where they fit. A normal short receive
discards the head. The bounded queue can reject a send where iDroid's
current queue would accept it. The runner still needs to define its queue
policy and translate this result to the guest ABI.

Cross-process shared ports, transferred reply and descriptor rights, vouchers,
port-set delivery, blocking waits and futex wakeups, MIG, and audit trailers
are beyond this local delivery path. Callers serialize access and provide
copied or validated host slices. No guest runs through this crate yet.
