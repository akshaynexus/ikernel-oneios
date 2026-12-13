// SPDX-License-Identifier: GPL-3.0-or-later

//! Nonblocking local message queues. The caller serializes access and supplies
//! buffers it has already checked. Wire behavior follows kernel/ipc.cpp's
//! copyin, enqueue, receive, and finish_copyout_msg for simple inline messages.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::rights::{Name, Right, Rights, Space, SpaceError};
use crate::{decode, DecodeError, HEADER};

const TRAILER_BYTES: usize = 8;
const SEND: u8 = 17;
const SEND_ONCE: u8 = 18;

pub struct QueueLimits {
    pub messages_per_port: usize,
    pub bytes_per_port: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    Decode(DecodeError),
    UnsupportedHeader,
    InvalidDestination,
    QueueFull,
    OutOfMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveError {
    InvalidName,
    Empty,
    TooLarge { required: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oversize {
    Discard,
    Preserve,
    PreserveWithIdentity,
}

struct PendingMessage {
    bytes: Vec<u8>,
    destination_right: u8,
}

struct Mailbox {
    messages: VecDeque<PendingMessage>,
    bytes: usize,
}

impl Mailbox {
    const fn new() -> Self {
        Self {
            messages: VecDeque::new(),
            bytes: 0,
        }
    }

    fn pop(&mut self) -> PendingMessage {
        let message = self.messages.pop_front().expect("checked nonempty");
        self.bytes -= message.bytes.len();
        message
    }
}

/// A single port namespace. Plain messages with a destination right and
/// inline body can travel through this namespace. Reply ports, vouchers, and
/// complex messages require rights transfer and are explicitly rejected.
pub struct LocalIpc<const SLOTS: usize> {
    space: Space<SLOTS>,
    mailboxes: [Mailbox; SLOTS],
    limits: QueueLimits,
}

impl<const SLOTS: usize> LocalIpc<SLOTS> {
    pub const fn new(limits: QueueLimits) -> Self {
        Self {
            space: Space::new(),
            mailboxes: [const { Mailbox::new() }; SLOTS],
            limits,
        }
    }

    pub fn allocate_receive(&mut self) -> Result<Name, SpaceError> {
        self.space.allocate_receive()
    }

    pub fn make_send(&mut self, receiver: Name) -> Result<(), SpaceError> {
        self.space.make_send(receiver)
    }

    pub fn make_send_once(&mut self, receiver: Name) -> Result<Name, SpaceError> {
        self.space.make_send_once(receiver)
    }

    pub fn rights(&self, name: Name) -> Result<Rights, SpaceError> {
        self.space.rights(name)
    }

    pub fn release(&mut self, name: Name, right: Right) -> Result<(), SpaceError> {
        let index = self.space.index(name)?;
        self.space.release(name, right)?;
        if right == Right::Receive {
            self.mailboxes[index] = Mailbox::new();
        }
        Ok(())
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<(), SendError> {
        let message = decode(bytes).map_err(SendError::Decode)?;
        let header = message.header;
        if header.bits & !0x1f != 0 || header.local.name != 0 || header.voucher.name != 0 {
            return Err(SendError::UnsupportedHeader);
        }
        let name = Name::from_raw(header.remote.name);
        let (destination, destination_right, consume) =
            self.destination(name, header.remote.disposition)?;
        let index = self
            .space
            .index(destination)
            .map_err(|_| SendError::InvalidDestination)?;
        let mailbox = &mut self.mailboxes[index];
        let size = header.size as usize;
        if mailbox.messages.len() >= self.limits.messages_per_port
            || size > self.limits.bytes_per_port.saturating_sub(mailbox.bytes)
            // The receive error writes the full buffer requirement as a u32.
            || size > u32::MAX as usize - TRAILER_BYTES
        {
            return Err(SendError::QueueFull);
        }

        let mut queued = Vec::new();
        queued
            .try_reserve_exact(size)
            .map_err(|_| SendError::OutOfMemory)?;
        mailbox
            .messages
            .try_reserve(1)
            .map_err(|_| SendError::OutOfMemory)?;
        queued.extend_from_slice(&bytes[..size]);
        if let Some(right) = consume {
            self.space
                .release(name, right)
                .map_err(|_| SendError::InvalidDestination)?;
        }
        mailbox.bytes += size;
        mailbox.messages.push_back(PendingMessage {
            bytes: queued,
            destination_right,
        });
        Ok(())
    }

    fn destination(
        &self,
        name: Name,
        disposition: u8,
    ) -> Result<(Name, u8, Option<Right>), SendError> {
        match (disposition, self.space.rights(name)) {
            (17, Ok(Rights::Port { send_urefs, .. })) if send_urefs > 0 => {
                Ok((name, SEND, Some(Right::Send)))
            }
            (18, Ok(Rights::SendOnce)) => {
                let destination = self
                    .space
                    .send_once_receiver(name)
                    .map_err(|_| SendError::InvalidDestination)?;
                Ok((destination, SEND_ONCE, Some(Right::SendOnce)))
            }
            (19, Ok(Rights::Port { send_urefs, .. })) if send_urefs > 0 => Ok((name, SEND, None)),
            (20, Ok(Rights::Port { receive: true, .. })) => Ok((name, SEND, None)),
            (21, Ok(Rights::Port { receive: true, .. })) => Ok((name, SEND_ONCE, None)),
            _ => Err(SendError::InvalidDestination),
        }
    }

    /// Return the number of bytes written including the format-0 minimum trailer.
    pub fn receive(
        &mut self,
        name: Name,
        buffer: &mut [u8],
        oversize: Oversize,
    ) -> Result<usize, ReceiveError> {
        if !matches!(
            self.space.rights(name),
            Ok(Rights::Port { receive: true, .. })
        ) {
            return Err(ReceiveError::InvalidName);
        }
        let index = self
            .space
            .index(name)
            .map_err(|_| ReceiveError::InvalidName)?;
        let mailbox = &mut self.mailboxes[index];
        let size = mailbox
            .messages
            .front()
            .ok_or(ReceiveError::Empty)?
            .bytes
            .len();
        let required = size + TRAILER_BYTES;
        if buffer.len() < required {
            if oversize == Oversize::Discard {
                mailbox.pop();
            } else {
                put_u32(buffer, 4, required as u32);
                if oversize == Oversize::PreserveWithIdentity {
                    put_u32(buffer, 12, name.raw());
                }
            }
            return Err(ReceiveError::TooLarge { required });
        }
        let message = mailbox.pop();
        buffer[..size].copy_from_slice(&message.bytes);
        // The sender's destination is the local port in the received header.
        // This subset has no remote reply right.
        put_u32(buffer, 0, u32::from(message.destination_right) << 8);
        put_u32(buffer, 8, 0);
        put_u32(buffer, 12, name.raw());
        debug_assert!(size >= HEADER);
        buffer[size..required].fill(0);
        put_u32(buffer, size + 4, TRAILER_BYTES as u32);
        Ok(required)
    }
}

fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    if let Some(field) = buffer.get_mut(offset..offset + 4) {
        field.copy_from_slice(&value.to_le_bytes());
    }
}
