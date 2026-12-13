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

The Linux and Android arena module provides the first shared storage for the
process model. Trusted engine processes map the same size-sealed memfd and use
checked atomic slot indices. Their virtual addresses can differ. A host test
passes the descriptor to a separate process and verifies visibility both ways.
Port objects, rights tables and blocking notification still need to move onto
shared storage before cross-process Mach messages can run.

## OneiOS physical motion endpoint

`motion::request_snapshot` exchanges one eight-byte ONMO request and one
80-byte ONMO reply on a private motion stream opened by the session. The
reply has fixed accelerometer, gyroscope and magnetometer slots in g, rad/s
and µT. A presence mask identifies samples currently available. Each reading
retains its capture clock as unknown, SSC ticks or host monotonic nanoseconds.
The caller owns the stream deadline and closes it after an incomplete or
malformed exchange.

This client decodes physical readings for the future IOKit sensor provider.
The host fixture tests cover framing, fragmented replies, timestamp
provenance and rejection of invalid data. The native runner has yet to pass
the endpoint to a guest service or validate sensor delivery on a phone.
