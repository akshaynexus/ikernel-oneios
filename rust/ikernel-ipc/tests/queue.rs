// SPDX-License-Identifier: GPL-3.0-or-later

use ikernel_ipc::queue::{LocalIpc, Oversize, QueueLimits, ReceiveError, SendError};
use ikernel_ipc::rights::{Name, Right, Rights, SpaceError};
use ikernel_ipc::{decode, DecodeError};

fn machine<const SLOTS: usize>(messages_per_port: usize, bytes_per_port: usize) -> LocalIpc<SLOTS> {
    LocalIpc::new(QueueLimits {
        messages_per_port,
        bytes_per_port,
    })
}

fn send_buffer(destination: Name, disposition: u32, id: i32) -> [u8; 32] {
    let mut buf = [0x99; 32];
    buf[..24].fill(0);
    buf[..4].copy_from_slice(&disposition.to_le_bytes());
    buf[4..8].copy_from_slice(&28u32.to_le_bytes());
    buf[8..12].copy_from_slice(&destination.raw().to_le_bytes());
    buf[20..24].copy_from_slice(&id.to_le_bytes());
    buf[24..28].copy_from_slice(b"data");
    buf
}

#[test]
fn fifo_routes_to_the_requested_port_and_emits_the_receive_header_and_trailer() {
    let mut ipc = machine::<2>(2, 128);
    let first = ipc.allocate_receive().unwrap();
    let second = ipc.allocate_receive().unwrap();
    ipc.make_send(first).unwrap();
    ipc.send(&send_buffer(first, 19, 1)).unwrap();
    ipc.send(&send_buffer(second, 20, 99)).unwrap();
    ipc.send(&send_buffer(first, 17, 2)).unwrap();
    assert_eq!(
        ipc.rights(first),
        Ok(Rights::Port {
            receive: true,
            send_urefs: 0
        })
    );
    for (port, id) in [(first, 1), (first, 2), (second, 99)] {
        let mut buffer = [0xff; 40];
        assert_eq!(ipc.receive(port, &mut buffer, Oversize::Discard), Ok(36));
        let received = decode(&buffer).unwrap();
        assert_eq!(received.header.id, id);
        assert_eq!(received.header.remote.name, 0);
        assert_eq!(received.header.local.name, port.raw());
        assert_eq!(received.header.local.disposition, 17);
        assert_eq!(received.inline_body, b"data");
        assert_eq!(&buffer[28..36], &[0, 0, 0, 0, 8, 0, 0, 0]);
        assert_eq!(&buffer[36..], &[0xff; 4]);
    }
    assert_eq!(
        ipc.receive(first, &mut [], Oversize::Discard),
        Err(ReceiveError::Empty)
    );
}

#[test]
fn both_limits_leave_moving_rights_intact_until_enqueue() {
    for (messages, bytes) in [(1, 128), (3, 55)] {
        let mut ipc = machine::<2>(messages, bytes);
        let receiver = ipc.allocate_receive().unwrap();
        let once = ipc.make_send_once(receiver).unwrap();
        ipc.make_send(receiver).unwrap();
        ipc.send(&send_buffer(receiver, 19, 11)).unwrap();

        assert_eq!(
            ipc.send(&send_buffer(once, 18, 12)),
            Err(SendError::QueueFull)
        );
        assert_eq!(
            ipc.send(&send_buffer(receiver, 17, 13)),
            Err(SendError::QueueFull)
        );
        assert_eq!(ipc.rights(once), Ok(Rights::SendOnce));
        assert_eq!(
            ipc.rights(receiver),
            Ok(Rights::Port {
                receive: true,
                send_urefs: 1
            })
        );

        let mut buffer = [0; 36];
        ipc.receive(receiver, &mut buffer, Oversize::Discard)
            .unwrap();
        assert_eq!(decode(&buffer).unwrap().header.id, 11);
        ipc.send(&send_buffer(once, 18, 12)).unwrap();
        assert_eq!(ipc.rights(once), Err(SpaceError::InvalidName));
        assert_eq!(
            ipc.send(&send_buffer(once, 18, 12)),
            Err(SendError::InvalidDestination)
        );
        ipc.receive(receiver, &mut buffer, Oversize::Discard)
            .unwrap();
        let message = decode(&buffer).unwrap();
        assert_eq!(message.header.id, 12);
        assert_eq!(message.header.local.disposition, 18);
    }
}

#[test]
fn oversized_receive_can_preserve_identify_or_discard_the_head() {
    let mut ipc = machine::<1>(2, 128);
    let receiver = ipc.allocate_receive().unwrap();
    ipc.send(&send_buffer(receiver, 21, 10)).unwrap();
    ipc.send(&send_buffer(receiver, 20, 20)).unwrap();

    let mut buffer = [0xff; 36];
    let too_large = Err(ReceiveError::TooLarge { required: 36 });
    assert_eq!(
        ipc.receive(receiver, &mut buffer[..15], Oversize::PreserveWithIdentity),
        too_large
    );
    assert_eq!(&buffer[4..8], &36u32.to_le_bytes());
    assert_eq!(&buffer[12..16], &[0xff; 4]);
    assert_eq!(
        ipc.receive(receiver, &mut buffer[..16], Oversize::Preserve),
        too_large
    );
    assert_eq!(&buffer[12..16], &[0xff; 4]);
    assert_eq!(
        ipc.receive(receiver, &mut buffer[..16], Oversize::PreserveWithIdentity),
        too_large
    );
    assert_eq!(&buffer[12..16], &receiver.raw().to_le_bytes());

    assert_eq!(
        ipc.receive(receiver, &mut buffer[..24], Oversize::Discard),
        too_large
    );
    ipc.receive(receiver, &mut buffer, Oversize::Discard)
        .unwrap();
    assert_eq!(decode(&buffer).unwrap().header.id, 20);
    assert_eq!(
        ipc.receive(receiver, &mut [], Oversize::Discard),
        Err(ReceiveError::Empty)
    );
}

#[test]
fn destroying_a_receiver_discards_its_messages_and_clears_quota_before_name_reuse() {
    let mut ipc = machine::<1>(1, 28);
    let old = ipc.allocate_receive().unwrap();
    ipc.send(&send_buffer(old, 20, 10)).unwrap();
    ipc.release(old, Right::Receive).unwrap();

    let new = ipc.allocate_receive().unwrap();
    assert_ne!(old, new);
    assert_eq!(
        ipc.receive(old, &mut [], Oversize::Discard),
        Err(ReceiveError::InvalidName)
    );
    assert_eq!(
        ipc.send(&send_buffer(old, 20, 10)),
        Err(SendError::InvalidDestination)
    );
    assert_eq!(
        ipc.receive(new, &mut [], Oversize::Discard),
        Err(ReceiveError::Empty)
    );
    ipc.send(&send_buffer(new, 20, 20)).unwrap();
    let mut buffer = [0; 36];
    ipc.receive(new, &mut buffer, Oversize::Discard).unwrap();
    assert_eq!(decode(&buffer).unwrap().header.id, 20);
}

#[test]
fn malformed_and_unsupported_messages_and_unowned_rights_fail_closed() {
    let mut ipc = machine::<2>(4, 128);
    let receiver = ipc.allocate_receive().unwrap();
    let once = ipc.make_send_once(receiver).unwrap();
    assert_eq!(
        ipc.send(&send_buffer(receiver, 19, 1)),
        Err(SendError::InvalidDestination)
    );
    assert_eq!(
        ipc.send(&send_buffer(receiver, 16, 1)),
        Err(SendError::InvalidDestination)
    );
    assert_eq!(
        ipc.send(&send_buffer(once, 18, 1)[..27]),
        Err(SendError::Decode(DecodeError::InvalidSize))
    );
    for offset in [12, 16] {
        let mut buffer = send_buffer(once, 18, 1);
        buffer[offset] = 1;
        assert_eq!(ipc.send(&buffer), Err(SendError::UnsupportedHeader));
    }
    let mut complex = send_buffer(once, 18, 1);
    complex[3] = 0x80;
    complex[24..28].fill(0);
    assert_eq!(ipc.send(&complex), Err(SendError::UnsupportedHeader));
    assert_eq!(ipc.rights(once), Ok(Rights::SendOnce));
    assert_eq!(
        ipc.receive(once, &mut [], Oversize::Discard),
        Err(ReceiveError::InvalidName)
    );
    assert_eq!(
        ipc.receive(receiver, &mut [], Oversize::Discard),
        Err(ReceiveError::Empty)
    );
}
