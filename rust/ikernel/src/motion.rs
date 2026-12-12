// SPDX-License-Identifier: GPL-3.0-or-later

//! Client for the OneiOS version 1 raw motion stream. The session passes this
//! endpoint to the engine separately from the lifecycle control stream.

use std::io::{self, Read, Write};
use std::num::NonZeroU64;

const REQUEST: [u8; 8] = *b"ONMO\x01\x00\x01\x00";
const SNAPSHOT: [u8; 7] = *b"ONMO\x01\x00\x02";
const RECORD_SIZE: usize = 24;
const SNAPSHOT_SIZE: usize = 8 + 3 * RECORD_SIZE;

/// The capture clock is part of the reading. SSC ticks and host monotonic
/// nanoseconds cannot be compared without a clock conversion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SampleTime {
    Unknown,
    SscTicks(NonZeroU64),
    HostMonotonicNs(NonZeroU64),
}

/// Physical axes in the units of the containing snapshot field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub xyz: [f32; 3],
    pub time: SampleTime,
}

/// Fresh readings drained from the three host channels. A missing reading
/// means this snapshot had no pending sample for that channel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub accelerometer_g: Option<Reading>,
    pub gyroscope_radians_per_second: Option<Reading>,
    pub magnetometer_microteslas: Option<Reading>,
}

/// Request a single snapshot from an open, private motion endpoint.
/// The caller owns the timeout and should close the stream after an error,
/// since an interrupted exchange may have written or read a partial frame.
pub fn request_snapshot(stream: &mut (impl Read + Write)) -> io::Result<Snapshot> {
    stream.write_all(&REQUEST)?;
    stream.flush()?;
    let mut frame = [0; SNAPSHOT_SIZE];
    stream.read_exact(&mut frame)?;
    decode_snapshot(&frame)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn decode_snapshot(frame: &[u8; SNAPSHOT_SIZE]) -> io::Result<Snapshot> {
    let present = frame[7];
    if frame[..7] != SNAPSHOT || present & !0b111 != 0 {
        return Err(invalid("invalid native motion snapshot header"));
    }
    let mut records = frame[8..].chunks_exact(RECORD_SIZE).enumerate();
    let mut next_reading = || {
        let (index, record) = records.next().expect("three snapshot records");
        if present & (1 << index) != 0 {
            decode_reading(record).map(Some)
        } else if record.iter().any(|&byte| byte != 0) {
            Err(invalid("native motion reading in an absent channel"))
        } else {
            Ok(None)
        }
    };
    Ok(Snapshot {
        accelerometer_g: next_reading()?,
        gyroscope_radians_per_second: next_reading()?,
        magnetometer_microteslas: next_reading()?,
    })
}

fn decode_reading(record: &[u8]) -> io::Result<Reading> {
    let ticks = u64::from_le_bytes(record[..8].try_into().expect("timestamp length"));
    let time = match (record[20], NonZeroU64::new(ticks)) {
        (0, None) => SampleTime::Unknown,
        (1, Some(ticks)) => SampleTime::SscTicks(ticks),
        (2, Some(ns)) => SampleTime::HostMonotonicNs(ns),
        _ => return Err(invalid("invalid native motion timestamp")),
    };
    if record[21..] != [0; 3] {
        return Err(invalid("nonzero reserved native motion bytes"));
    }
    let xyz = std::array::from_fn(|axis| {
        let offset = 8 + 4 * axis;
        f32::from_le_bytes(record[offset..offset + 4].try_into().expect("axis length"))
    });
    if !xyz.into_iter().all(f32::is_finite) {
        return Err(invalid("nonfinite native motion reading"));
    }
    Ok(Reading { xyz, time })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Default)]
    struct Endpoint {
        reply: Cursor<Vec<u8>>,
        requests: Vec<u8>,
        flushes: usize,
    }

    impl Read for Endpoint {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            // Exercise read_exact when the transport fragments a frame.
            let chunk = output.len().min(3);
            self.reply.read(&mut output[..chunk])
        }
    }

    impl Write for Endpoint {
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            self.requests.write(input)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    fn frame(mask: u8) -> [u8; SNAPSHOT_SIZE] {
        let mut bytes = [0; SNAPSHOT_SIZE];
        bytes[..8].copy_from_slice(b"ONMO\x01\x00\x02\x00");
        bytes[7] = mask;
        bytes
    }

    fn record(bytes: &mut [u8; SNAPSHOT_SIZE], slot: usize, xyz: [f32; 3], kind: u8, ticks: u64) {
        let offset = 8 + slot * RECORD_SIZE;
        bytes[offset..offset + 8].copy_from_slice(&ticks.to_le_bytes());
        for (axis, value) in xyz.into_iter().enumerate() {
            let pos = offset + 8 + axis * 4;
            bytes[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[offset + 20] = kind;
    }

    #[test]
    fn requests_and_decodes_consecutive_snapshots() {
        let mut bytes = frame(0b111);
        record(&mut bytes, 0, [0.0, 0.0, -1.0], 1, 42);
        record(&mut bytes, 1, [0.25, -0.5, 0.125], 2, 1000);
        record(&mut bytes, 2, [37.5, 41.0, -12.25], 0, 0);
        let mut stream = Endpoint {
            reply: Cursor::new([bytes, frame(0)].concat()),
            ..Endpoint::default()
        };
        let first = request_snapshot(&mut stream).unwrap();
        assert_eq!(
            first,
            Snapshot {
                accelerometer_g: Some(Reading {
                    xyz: [0.0, 0.0, -1.0],
                    time: SampleTime::SscTicks(NonZeroU64::new(42).unwrap()),
                }),
                gyroscope_radians_per_second: Some(Reading {
                    xyz: [0.25, -0.5, 0.125],
                    time: SampleTime::HostMonotonicNs(NonZeroU64::new(1000).unwrap()),
                }),
                magnetometer_microteslas: Some(Reading {
                    xyz: [37.5, 41.0, -12.25],
                    time: SampleTime::Unknown,
                }),
            }
        );
        assert_eq!(request_snapshot(&mut stream).unwrap(), Snapshot::default());
        assert_eq!(stream.requests, b"ONMO\x01\x00\x01\x00ONMO\x01\x00\x01\x00");
        assert_eq!(stream.flushes, 2);
    }

    #[test]
    fn masks_and_fixed_slots_preserve_sensor_identity() {
        let mut bytes = frame(0b100);
        record(&mut bytes, 2, [7.0, 8.0, 9.0], 0, 0);
        assert_eq!(
            decode_snapshot(&bytes).unwrap(),
            Snapshot {
                magnetometer_microteslas: Some(Reading {
                    xyz: [7.0, 8.0, 9.0],
                    time: SampleTime::Unknown,
                }),
                ..Snapshot::default()
            }
        );
        bytes[8] = 1;
        assert_eq!(
            decode_snapshot(&bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn malformed_headers_timestamps_and_values_fail() {
        for (byte, value) in [(0, b'X'), (4, 2), (6, 1), (7, 0b1000)] {
            let mut bytes = frame(1);
            bytes[byte] = value;
            assert_eq!(
                decode_snapshot(&bytes).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        for (kind, ticks) in [(0, 1), (1, 0), (2, 0), (3, 1)] {
            let mut bytes = frame(1);
            record(&mut bytes, 0, [0.0; 3], kind, ticks);
            assert_eq!(
                decode_snapshot(&bytes).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bytes = frame(1);
            record(&mut bytes, 0, [0.0, value, 0.0], 0, 0);
            assert_eq!(
                decode_snapshot(&bytes).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        let mut bytes = frame(1);
        bytes[8 + 21] = 1;
        assert_eq!(
            decode_snapshot(&bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn short_snapshot_reports_end_of_stream() {
        let mut stream = Endpoint {
            reply: Cursor::new(frame(0)[..SNAPSHOT_SIZE - 1].to_vec()),
            ..Endpoint::default()
        };
        assert_eq!(
            request_snapshot(&mut stream).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
