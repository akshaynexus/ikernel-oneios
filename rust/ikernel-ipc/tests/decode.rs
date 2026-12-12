// SPDX-License-Identifier: GPL-3.0-or-later
use ikernel_ipc::{decode, DecodeError, Descriptor, Port};

fn message(bits: u32, payload: &[u8]) -> Vec<u8> {
    let mut raw = Vec::new();
    for word in [bits, 24 + payload.len() as u32, 1, 2, 3, (-9_i32) as u32] {
        raw.extend_from_slice(&word.to_le_bytes());
    }
    raw.extend_from_slice(payload);
    raw
}

fn wide(tag: u8, metadata: [u8; 3], tail: u32) -> [u8; 16] {
    let mut buf = [0; 16];
    buf[..8].copy_from_slice(&0x0123_4567_89ab_cdef_u64.to_le_bytes());
    buf[8..11].copy_from_slice(&metadata);
    buf[11] = tag;
    buf[12..].copy_from_slice(&tail.to_le_bytes());
    buf
}

#[test]
fn simple_and_ignore_trailer() {
    let mut raw = message(0x0091_9293, b"ABCD");
    raw.extend_from_slice(b"trailer");
    let msg = decode(&raw).unwrap();
    assert_eq!(msg.header.bits, 0x0091_9293);
    assert_eq!(msg.header.id, -9);
    assert_eq!(
        msg.header.remote,
        Port {
            name: 1,
            disposition: 19
        }
    );
    assert_eq!(
        msg.header.local,
        Port {
            name: 2,
            disposition: 18
        }
    );
    assert_eq!(
        msg.header.voucher,
        Port {
            name: 3,
            disposition: 17
        }
    );
    assert_eq!(msg.inline_body, b"ABCD");
    assert_eq!(msg.descriptors().count(), 0);
}

#[test]
fn mixed_descriptors_are_packed_on_four_byte_boundaries() {
    let mut payload = 5_u32.to_le_bytes().to_vec();
    payload.extend_from_slice(&[42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 19, 0]);
    payload.extend_from_slice(&wide(1, [1, 2, 0], 80));
    payload.extend_from_slice(&wide(3, [0, 1, 0], 81));
    payload.extend_from_slice(&wide(2, [0, 1, 17], u32::MAX));
    payload.extend_from_slice(&wide(4, [0x34, 0x12, 16], 7));
    payload.extend_from_slice(b"inline");
    let raw = message(0x8000_0000, &payload);
    let msg = decode(&raw).unwrap();
    let address = 0x0123_4567_89ab_cdef;
    assert_eq!(
        msg.descriptors().collect::<Vec<_>>(),
        [
            Descriptor::Port(Port {
                name: 42,
                disposition: 19
            }),
            Descriptor::OutOfLine {
                address,
                size: 80,
                deallocate: true,
                copy: 2,
                volatile: false
            },
            Descriptor::OutOfLine {
                address,
                size: 81,
                deallocate: false,
                copy: 1,
                volatile: true
            },
            Descriptor::OutOfLinePorts {
                address,
                count: u32::MAX,
                deallocate: false,
                copy: 1,
                disposition: 17
            },
            Descriptor::GuardedPort {
                port: Port {
                    name: 7,
                    disposition: 16
                },
                context: address,
                flags: 0x1234
            },
        ]
    );
    assert_eq!(msg.inline_body, b"inline");
}

#[test]
fn size_and_descriptor_count_are_bounded() {
    let simple = message(0, &[]);
    for end in 0..24 {
        assert_eq!(
            decode(&simple[..end]).unwrap_err(),
            DecodeError::ShortHeader
        );
    }
    for size in [0_u32, 23, 25, u32::MAX] {
        let mut raw = simple.clone();
        raw[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(decode(&raw).unwrap_err(), DecodeError::InvalidSize);
    }
    let complex = 0x8000_0000;
    assert_eq!(
        decode(&message(complex, &[0; 3])).unwrap_err(),
        DecodeError::MissingDescriptorCount
    );
    assert_eq!(
        decode(&message(complex, &1025_u32.to_le_bytes())).unwrap_err(),
        DecodeError::TooManyDescriptors
    );
    assert_eq!(
        decode(&message(complex, &[0; 4]))
            .unwrap()
            .descriptors()
            .count(),
        0
    );
    let mut max = 1024_u32.to_le_bytes().to_vec();
    max.resize(4 + 1024 * 12, 0);
    assert_eq!(
        decode(&message(complex, &max))
            .unwrap()
            .descriptors()
            .count(),
        1024
    );
}

#[test]
fn truncated_and_unknown_descriptors_are_not_exposed() {
    for tag in 0..=4 {
        let record = wide(tag, [0; 3], 0);
        let size = if tag == 0 { 12 } else { 16 };
        for end in 0..size {
            let mut payload = 2_u32.to_le_bytes().to_vec();
            payload.extend_from_slice(&[0; 12]);
            payload.extend_from_slice(&record[..end]);
            assert_eq!(
                decode(&message(0x8000_0000, &payload)).unwrap_err(),
                DecodeError::TruncatedDescriptor { index: 1 }
            );
        }
    }
    let mut payload = 1_u32.to_le_bytes().to_vec();
    payload.extend_from_slice(&wide(255, [0; 3], 0));
    assert_eq!(
        decode(&message(0x8000_0000, &payload)).unwrap_err(),
        DecodeError::UnsupportedDescriptor {
            index: 0,
            kind: 255
        }
    );
}
