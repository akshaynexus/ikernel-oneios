// SPDX-License-Identifier: GPL-3.0-or-later
use ikernel_ipc::rights::{Name, Right, Rights, Space, SpaceError};

#[test]
fn local_rights_are_separate_and_destruction_makes_dead_names() {
    let mut space = Space::<4>::new();
    let port = space.allocate_receive().unwrap();
    let set = space.allocate_port_set().unwrap();
    let dead = space.allocate_dead_name().unwrap();
    let once = space.make_send_once(port).unwrap();
    assert_eq!(space.make_send(set), Err(SpaceError::InvalidRight));
    assert_eq!(space.retain_send(port), Err(SpaceError::InvalidRight));
    space.make_send(port).unwrap();
    space.retain_send(port).unwrap();
    space.release(port, Right::Send).unwrap();
    assert_eq!(
        space.rights(port),
        Ok(Rights::Port {
            receive: true,
            send_urefs: 1
        })
    );
    assert_eq!(space.rights(once), Ok(Rights::SendOnce));
    space.release(port, Right::Receive).unwrap();
    assert_eq!(space.rights(port), Ok(Rights::DeadName { urefs: 1 }));
    assert_eq!(space.rights(once), Ok(Rights::DeadName { urefs: 1 }));
    assert_eq!(space.rights(dead), Ok(Rights::DeadName { urefs: 1 }));
    assert_eq!(space.rights(set), Ok(Rights::PortSet));
    assert_eq!(
        space.release(port, Right::Send),
        Err(SpaceError::InvalidRight)
    );
    space.retain_dead_name(port).unwrap();
    space.release(port, Right::DeadName).unwrap();
    assert_eq!(space.rights(port), Ok(Rights::DeadName { urefs: 1 }));
    space.release(port, Right::DeadName).unwrap();
    assert_eq!(space.rights(port), Err(SpaceError::InvalidName));
}

#[test]
fn consumed_send_once_name_cannot_be_reused() {
    let mut space = Space::<2>::default();
    let port = space.allocate_receive().unwrap();
    let old = space.make_send_once(port).unwrap();
    assert_eq!(space.make_send_once(port), Err(SpaceError::NameSpaceFull));
    assert_eq!(
        space.release(old, Right::Receive),
        Err(SpaceError::InvalidRight)
    );
    space.release(old, Right::SendOnce).unwrap();
    let current = space.make_send_once(port).unwrap();
    assert_eq!(current.raw() >> 8, old.raw() >> 8);
    assert_ne!(current, old);
    assert_eq!(
        space.release(old, Right::SendOnce),
        Err(SpaceError::InvalidName)
    );
    assert_eq!(space.rights(current), Ok(Rights::SendOnce));
}

#[test]
fn stale_name_never_aliases_even_at_generation_exhaustion() {
    let mut space = Space::<1>::new();
    let oldest = space.allocate_receive().unwrap();
    let mut current = oldest;
    for generation in 3..=255 {
        assert_eq!(current.raw() as u8, generation);
        space.release(current, Right::Receive).unwrap();
        assert_eq!(space.rights(oldest), Err(SpaceError::InvalidName));
        if generation < 255 {
            current = space.allocate_receive().unwrap();
        }
    }
    assert_eq!(space.allocate_receive(), Err(SpaceError::NameSpaceFull));
    for invalid in [0, u32::MAX, 0x1000, 0x1103] {
        assert_eq!(
            space.rights(Name::from_raw(invalid)),
            Err(SpaceError::InvalidName)
        );
    }
    assert_eq!(
        Space::<0>::new().allocate_receive(),
        Err(SpaceError::NameSpaceFull)
    );
}

#[test]
fn checked_send_overflow_leaves_rights_unchanged() {
    let mut space = Space::<1>::new();
    let port = space.allocate_receive().unwrap();
    space.make_send(port).unwrap();
    for _ in 1..u16::MAX {
        space.retain_send(port).unwrap();
    }
    assert_eq!(space.make_send(port), Err(SpaceError::RefOverflow));
    assert_eq!(
        space.rights(port),
        Ok(Rights::Port {
            receive: true,
            send_urefs: u16::MAX
        })
    );
    space.release(port, Right::Receive).unwrap();
    assert_eq!(space.retain_dead_name(port), Err(SpaceError::RefOverflow));
    assert_eq!(space.rights(port), Ok(Rights::DeadName { urefs: u16::MAX }));
}
