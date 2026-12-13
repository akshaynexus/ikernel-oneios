// SPDX-License-Identifier: GPL-3.0-or-later
//! Process-local name bookkeeping only; no dispatch, notifications or transfers.

/// Opaque identity in a single port space. Names never wrap into a previous
/// generation during the lifetime of the space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Name(u32);

impl Name {
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rights {
    Port { receive: bool, send_urefs: u16 },
    SendOnce,
    PortSet,
    DeadName { urefs: u16 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Right {
    Receive,
    Send,
    SendOnce,
    PortSet,
    DeadName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpaceError {
    InvalidName,
    InvalidRight,
    RefOverflow,
    NameSpaceFull,
}

#[derive(Clone, Copy)]
enum Entry {
    Port { send_urefs: u16 },
    SendOnce { receive: Name },
    PortSet,
    DeadName { urefs: u16 },
}

#[derive(Clone, Copy)]
struct Slot {
    generation: u8,
    entry: Option<Entry>,
}

const FIRST_INDEX: usize = 0x10;
const INITIAL_GENERATION: u8 = 3;
// Exclude the last index altogether so MACH_PORT_DEAD can never be allocated.
const INDEX_END: usize = 0xff_ffff;

pub struct Space<const SLOTS: usize> {
    slots: [Slot; SLOTS],
    next: usize,
}

impl<const SLOTS: usize> Default for Space<SLOTS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const SLOTS: usize> Space<SLOTS> {
    pub const fn new() -> Self {
        Self {
            slots: [Slot {
                generation: INITIAL_GENERATION,
                entry: None,
            }; SLOTS],
            next: 0,
        }
    }

    pub fn allocate_receive(&mut self) -> Result<Name, SpaceError> {
        self.allocate(Entry::Port { send_urefs: 0 })
    }

    pub fn allocate_port_set(&mut self) -> Result<Name, SpaceError> {
        self.allocate(Entry::PortSet)
    }

    pub fn allocate_dead_name(&mut self) -> Result<Name, SpaceError> {
        self.allocate(Entry::DeadName { urefs: 1 })
    }

    /// Create a local send user reference from the receive right.
    pub fn make_send(&mut self, name: Name) -> Result<(), SpaceError> {
        match self.entry_mut(name)? {
            Entry::Port { send_urefs } => increment(send_urefs),
            _ => Err(SpaceError::InvalidRight),
        }
    }

    /// Add a reference to an already-held send right.
    pub fn retain_send(&mut self, name: Name) -> Result<(), SpaceError> {
        match self.entry_mut(name)? {
            Entry::Port { send_urefs } if *send_urefs != 0 => increment(send_urefs),
            _ => Err(SpaceError::InvalidRight),
        }
    }

    /// Create a distinct, single-use local name from an existing receive right.
    pub fn make_send_once(&mut self, receive: Name) -> Result<Name, SpaceError> {
        if !matches!(self.entry_mut(receive)?, Entry::Port { .. }) {
            return Err(SpaceError::InvalidRight);
        }
        self.allocate(Entry::SendOnce { receive })
    }

    pub fn retain_dead_name(&mut self, name: Name) -> Result<(), SpaceError> {
        match self.entry_mut(name)? {
            Entry::DeadName { urefs } => increment(urefs),
            _ => Err(SpaceError::InvalidRight),
        }
    }

    pub fn rights(&self, name: Name) -> Result<Rights, SpaceError> {
        let index = self.index(name)?;
        Ok(
            match self.slots[index].entry.ok_or(SpaceError::InvalidName)? {
                Entry::Port { send_urefs } => Rights::Port {
                    receive: true,
                    send_urefs,
                },
                Entry::SendOnce { .. } => Rights::SendOnce,
                Entry::PortSet => Rights::PortSet,
                Entry::DeadName { urefs } => Rights::DeadName { urefs },
            },
        )
    }

    /// Drop one named reference. Destroying the receive right converts its
    /// surviving send references and distinct send-once names to dead names.
    pub fn release(&mut self, name: Name, right: Right) -> Result<(), SpaceError> {
        let index = self.index(name)?;
        let entry = self.slots[index].entry.ok_or(SpaceError::InvalidName)?;
        match (entry, right) {
            (Entry::Port { send_urefs }, Right::Send) if send_urefs > 0 => {
                self.slots[index].entry = Some(Entry::Port {
                    send_urefs: send_urefs - 1,
                });
            }
            (Entry::Port { send_urefs }, Right::Receive) => {
                for slot in &mut self.slots {
                    if matches!(slot.entry, Some(Entry::SendOnce { receive }) if receive == name) {
                        slot.entry = Some(Entry::DeadName { urefs: 1 });
                    }
                }
                if send_urefs == 0 {
                    self.free(index);
                } else {
                    self.slots[index].entry = Some(Entry::DeadName { urefs: send_urefs });
                }
            }
            (Entry::DeadName { urefs }, Right::DeadName) if urefs > 1 => {
                self.slots[index].entry = Some(Entry::DeadName { urefs: urefs - 1 });
            }
            (Entry::DeadName { .. }, Right::DeadName)
            | (Entry::SendOnce { .. }, Right::SendOnce)
            | (Entry::PortSet, Right::PortSet) => self.free(index),
            _ => return Err(SpaceError::InvalidRight),
        }
        Ok(())
    }

    pub(crate) fn send_once_receiver(&self, name: Name) -> Result<Name, SpaceError> {
        match self.slots[self.index(name)?].entry {
            Some(Entry::SendOnce { receive }) => Ok(receive),
            _ => Err(SpaceError::InvalidRight),
        }
    }

    fn allocate(&mut self, entry: Entry) -> Result<Name, SpaceError> {
        let capacity = SLOTS.min(INDEX_END - FIRST_INDEX);
        for _ in 0..capacity {
            let index = self.next;
            self.next = (index + 1) % capacity;
            let slot = &mut self.slots[index];
            // Zero denotes a permanently retired slot, never a live generation.
            if slot.entry.is_none() && slot.generation != 0 {
                slot.entry = Some(entry);
                return Ok(Name(
                    (((index + FIRST_INDEX) as u32) << 8) | u32::from(slot.generation),
                ));
            }
        }
        Err(SpaceError::NameSpaceFull)
    }

    pub(crate) fn index(&self, name: Name) -> Result<usize, SpaceError> {
        let index = (name.0 >> 8) as usize;
        let generation = name.0 as u8;
        if generation == 0 || !(FIRST_INDEX..INDEX_END).contains(&index) {
            return Err(SpaceError::InvalidName);
        }
        let index = index - FIRST_INDEX;
        match self.slots.get(index) {
            Some(slot) if slot.generation == generation => Ok(index),
            _ => Err(SpaceError::InvalidName),
        }
    }

    fn entry_mut(&mut self, name: Name) -> Result<&mut Entry, SpaceError> {
        let index = self.index(name)?;
        self.slots[index]
            .entry
            .as_mut()
            .ok_or(SpaceError::InvalidName)
    }

    fn free(&mut self, index: usize) {
        self.slots[index].entry = None;
        self.slots[index].generation = self.slots[index].generation.checked_add(1).unwrap_or(0);
    }
}

fn increment(urefs: &mut u16) -> Result<(), SpaceError> {
    *urefs = urefs.checked_add(1).ok_or(SpaceError::RefOverflow)?;
    Ok(())
}
