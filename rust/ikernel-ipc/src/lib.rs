// SPDX-License-Identifier: GPL-3.0-or-later
//! Structural decoder for little-endian LP64 user Mach messages.
//! Layouts: XNU osfmk/mach/message.h. Descriptor count limit: iDroid kernel/ipc.cpp.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod queue;
pub mod rights;

const HEADER: usize = 24;
const PORT: usize = 12;
const WIDE: usize = 16;
const COMPLEX: u32 = 1 << 31;
const MAX_DESCRIPTORS: u32 = 1024;

/// Port name and raw disposition. Neither implies authority over a port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: u32,
    pub disposition: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub bits: u32,
    pub size: u32,
    pub remote: Port,
    pub local: Port,
    pub voucher: Port,
    pub id: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descriptor {
    Port(Port),
    GuardedPort {
        port: Port,
        context: u64,
        flags: u16,
    },
    OutOfLine {
        address: u64,
        size: u32,
        deallocate: bool,
        copy: u8,
        volatile: bool,
    },
    OutOfLinePorts {
        address: u64,
        count: u32,
        deallocate: bool,
        copy: u8,
        disposition: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    ShortHeader,
    InvalidSize,
    MissingDescriptorCount,
    TooManyDescriptors,
    TruncatedDescriptor { index: u32 },
    UnsupportedDescriptor { index: u32, kind: u8 },
}

#[derive(Debug)]
pub struct Message<'a> {
    pub header: Header,
    pub inline_body: &'a [u8],
    descriptor_bytes: &'a [u8],
}

impl Message<'_> {
    /// Iterates over the descriptors validated during decoding, without allocating.
    pub fn descriptors(&self) -> impl Iterator<Item = Descriptor> + '_ {
        let mut cursor = self.descriptor_bytes;
        core::iter::from_fn(move || {
            if cursor.is_empty() {
                return None;
            }
            // Only decode() constructs Message; descriptor_bytes was scanned in full.
            let len = descriptor_len(cursor[11]).expect("validated descriptor type");
            let (bytes, rest) = cursor.split_at(len);
            cursor = rest;
            Some(match bytes[11] {
                0 => Descriptor::Port(Port {
                    name: word(bytes, 0),
                    disposition: bytes[10],
                }),
                1 | 3 => Descriptor::OutOfLine {
                    address: wide(bytes),
                    size: word(bytes, 12),
                    deallocate: bytes[8] != 0,
                    copy: bytes[9],
                    volatile: bytes[11] == 3,
                },
                2 => Descriptor::OutOfLinePorts {
                    address: wide(bytes),
                    count: word(bytes, 12),
                    deallocate: bytes[8] != 0,
                    copy: bytes[9],
                    disposition: bytes[10],
                },
                4 => Descriptor::GuardedPort {
                    port: Port {
                        name: word(bytes, 12),
                        disposition: bytes[10],
                    },
                    context: wide(bytes),
                    flags: u16::from_le_bytes([bytes[8], bytes[9]]),
                },
                _ => unreachable!("validated descriptor type"),
            })
        })
    }
}

/// Decode an already copied byte slice. Bytes after msgh_size (e.g. a receive
/// trailer) are ignored. This validates shape only: rights, OOL ranges, quotas,
/// direction-specific flags and dispatch all belong to a later layer.
pub fn decode(bytes: &[u8]) -> Result<Message<'_>, DecodeError> {
    let raw = bytes.get(..HEADER).ok_or(DecodeError::ShortHeader)?;
    let bits = word(raw, 0);
    let size = word(raw, 4);
    let mut body = bytes
        .get(HEADER..size as usize)
        .ok_or(DecodeError::InvalidSize)?;
    let header = Header {
        bits,
        size,
        remote: Port {
            name: word(raw, 8),
            disposition: (bits & 0x1f) as u8,
        },
        local: Port {
            name: word(raw, 12),
            disposition: ((bits >> 8) & 0x1f) as u8,
        },
        voucher: Port {
            name: word(raw, 16),
            disposition: ((bits >> 16) & 0x1f) as u8,
        },
        id: word(raw, 20) as i32,
    };
    if bits & COMPLEX == 0 {
        return Ok(Message {
            header,
            inline_body: body,
            descriptor_bytes: &[],
        });
    }
    let count = word(body.get(..4).ok_or(DecodeError::MissingDescriptorCount)?, 0);
    if count > MAX_DESCRIPTORS {
        return Err(DecodeError::TooManyDescriptors);
    }
    body = &body[4..];
    let mut rest = body;
    for index in 0..count {
        let kind = *rest
            .get(11)
            .ok_or(DecodeError::TruncatedDescriptor { index })?;
        let len = descriptor_len(kind).ok_or(DecodeError::UnsupportedDescriptor { index, kind })?;
        rest = rest
            .get(len..)
            .ok_or(DecodeError::TruncatedDescriptor { index })?;
    }
    Ok(Message {
        header,
        inline_body: rest,
        descriptor_bytes: &body[..body.len() - rest.len()],
    })
}

fn descriptor_len(kind: u8) -> Option<usize> {
    match kind {
        0 => Some(PORT),
        1..=4 => Some(WIDE),
        _ => None,
    }
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("checked field bounds"),
    )
}

fn wide(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("checked field bounds"))
}
