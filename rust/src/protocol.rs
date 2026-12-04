//! The Soehnle Web Connect bridge protocol.
//!
//! The bridge sends `GET /devicedataservice/dataservice?data=<68 hex chars>`: 33 bytes of
//! payload followed by their CRC32. Every reply is a 24-byte hex string followed by its own
//! CRC32. The bridge firmware cannot be changed, so replies must stay byte-identical to what
//! the original Soehnle service (and the Kotlin phoehnlix) sent.

use chrono::{DateTime, TimeDelta, Utc};
use thiserror::Error;

/// Length of the `data` query parameter, in hex characters.
pub const REQUEST_HEX_LEN: usize = 68;

/// Request type 0x24: a measurement, or a scale registration (see [`REGISTRATION_MARKER`]).
const TYPE_MEASUREMENT: u8 = 0x24;
/// Byte 13 of a type 0x24 request is the number of readings still queued on the scale, or
/// this marker if the record is a scale registration instead of a measurement.
const REGISTRATION_MARKER: u8 = 0xfa;

/// Timestamps in the protocol are seconds since this instant.
///
/// The original Soehnle service counted from 2010-01-01 00:00 CET, one hour earlier: its
/// time replies were 3600 larger than ours. phoehnlix has always used UTC, both for setting
/// the bridge clock (0x21) and for decoding measurements, so the stored times are correct.
/// Changing this would shift every new measurement by an hour.
pub fn epoch() -> DateTime<Utc> {
    DateTime::from_timestamp(1_262_304_000, 0).expect("valid epoch") // 2010-01-01T00:00:00Z
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("invalid data length {0} (must be {REQUEST_HEX_LEN})")]
    BadLength(usize),
    #[error("data is not a hex string")]
    NotHex,
    #[error("checksum mismatch (expected {expected:08x}, was {actual:08x})")]
    ChecksumMismatch { expected: u32, actual: u32 },
    #[error("unknown request type 0x{0:02x}")]
    UnknownType(u8),
}

/// Bridge id (6 bytes) followed by scale id (6 bytes). Stored as `Scales.serial`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SenderId(pub [u8; 12]);

impl std::fmt::Display for SenderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex_encode(&self.0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementData {
    pub sender: SenderId,
    pub timestamp: DateTime<Utc>,
    /// kg
    pub weight: f64,
    /// Impedance at 50 kHz in ohms, `None` if the scale did not measure it.
    pub imp50: Option<f64>,
    /// Impedance at 5 kHz in ohms, `None` if the scale did not measure it.
    pub imp5: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Measurement(MeasurementData),
    /// A scale announcing itself to a bridge. How the original service confirmed this is
    /// unknown; we acknowledge it like a measurement, which does not complete the pairing.
    Registration {
        sender: SenderId,
    },
    /// All other request types carry no data we use; they only need the right reply.
    Other(u8),
}

impl Request {
    pub fn request_type(&self) -> u8 {
        match self {
            Request::Measurement(_) | Request::Registration { .. } => TYPE_MEASUREMENT,
            Request::Other(t) => *t,
        }
    }
}

/// Validates and decodes the `data` query parameter.
pub fn parse_request(data: &str) -> Result<Request, ProtocolError> {
    if data.len() != REQUEST_HEX_LEN {
        return Err(ProtocolError::BadLength(data.len()));
    }
    let bytes = hex_decode(data).ok_or(ProtocolError::NotHex)?;
    let (payload, crc) = bytes.split_at(bytes.len() - 4);
    let expected = u32::from_be_bytes(crc.try_into().expect("4 bytes"));
    let actual = crc32fast::hash(payload);
    if expected != actual {
        return Err(ProtocolError::ChecksumMismatch { expected, actual });
    }

    let request_type = payload[0];
    match request_type {
        TYPE_MEASUREMENT => {
            let sender = SenderId(payload[1..13].try_into().expect("12 bytes"));
            if payload[13] == REGISTRATION_MARKER {
                return Ok(Request::Registration { sender });
            }
            // payload[13..15]: queued reading count and an unknown flag byte
            let u16_at = |i: usize| u16::from_be_bytes([payload[i], payload[i + 1]]);
            let seconds = u32::from_be_bytes(payload[15..19].try_into().expect("4 bytes"));
            let impedance = |i: usize| match u16_at(i) {
                0 => None,
                v => Some(f64::from(v) / 10.0),
            };
            Ok(Request::Measurement(MeasurementData {
                sender,
                timestamp: epoch() + TimeDelta::seconds(i64::from(seconds)),
                weight: f64::from(u16_at(19)) / 100.0,
                imp50: impedance(21),
                imp5: impedance(23),
            }))
        }
        0x20 | 0x21 | 0x22 | 0x23 | 0x25 | 0x28 | 0x29 => Ok(Request::Other(request_type)),
        other => Err(ProtocolError::UnknownType(other)),
    }
}

/// The reply body for a request, including the trailing newline, or `None` for an empty body.
/// `now` is only used by the time request (0x21).
pub fn response(request: &Request, now: DateTime<Utc>) -> Option<String> {
    const ACK: &str = "A00000000000000001000000000000000000000000000000";
    let body = match request.request_type() {
        0x24 | 0x25 | 0x23 | 0x20 => ACK.to_owned(),
        0x22 => "A20000000000000000000000000000000000000000000000".to_owned(),
        0x28 => "A50000000000000001000000000000000000000000000000".to_owned(),
        0x21 => format!(
            "A100000000000000{}000000000000000000000000",
            serialize_timestamp(now)
        ),
        0x29 => return None,
        other => unreachable!("parse_request rejects request type 0x{other:02x}"),
    };
    Some(sign(&body) + "\n")
}

/// Seconds since [`epoch`], as 8 lowercase hex characters.
pub fn serialize_timestamp(instant: DateTime<Utc>) -> String {
    let seconds = (instant - epoch()).num_seconds();
    format!("{seconds:08x}")
}

/// Appends the CRC32 of the bytes `hex` encodes, as 8 lowercase hex characters.
pub fn sign(hex: &str) -> String {
    let bytes = hex_decode(hex).expect("replies are valid hex");
    format!("{hex}{:08x}", crc32fast::hash(&bytes))
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .with_timezone(&Utc)
    }

    /// Requests and the replies the original Soehnle server sent for them, from the 2020
    /// upstream log in rawdata/multiscaletest.txt.
    const UPSTREAM: &[(&str, &str)] = &[
        (
            "24e4e40906737c9e020200d9c901b8132af24223b40ee3109f0000000000dcc2d83d",
            "A00000000000000001000000000000000000000000000000bec650a1",
        ),
        (
            "25e4e4090884f800000000000000000000413a4104000000000000000000a6c65369",
            "A00000000000000001000000000000000000000000000000bec650a1",
        ),
        (
            "22e4e4090884f8000000000000000000000000000000000000000000000093cc0a4f",
            "A20000000000000000000000000000000000000000000000c9950d3f",
        ),
        (
            "28e4e4090884f8000000000000da90c6dc1354adde000000000000000000ce9ce0b8",
            "A5000000000000000100000000000000000000000000000056e5abd9",
        ),
    ];

    #[test]
    fn replies_match_original_service() {
        for (request, reply) in UPSTREAM {
            let parsed = parse_request(request).unwrap();
            assert_eq!(
                response(&parsed, Utc::now()).unwrap(),
                format!("{reply}\n"),
                "{request}"
            );
        }
    }

    #[test]
    fn time_reply_matches_original_service() {
        // the real server answered this 0x21 request at 2020-04-11 15:57:20 UTC with 1354ade0
        let request =
            parse_request("21e4e4090884f80000000000000000000000000000000000000000000000d76d2f57")
                .unwrap();
        let now = epoch() + TimeDelta::seconds(0x1354_bbf0);
        assert_eq!(
            response(&request, now).unwrap(),
            "A1000000000000001354bbf000000000000000000000000027826602\n"
        );
    }

    #[test]
    fn quit_has_empty_reply() {
        let request =
            parse_request("29e4e4090884f80000000000000000000000000000000000000000000000ef1b3156")
                .unwrap();
        assert_eq!(response(&request, Utc::now()), None);
    }

    #[test]
    fn parses_measurement() {
        let request =
            parse_request("24e4e40906737c9e020200d9c901b8132af24223b40ee3109f0000000000dcc2d83d")
                .unwrap();
        assert_eq!(
            request,
            Request::Measurement(MeasurementData {
                sender: SenderId(
                    hex_decode("e4e40906737c9e020200d9c9")
                        .unwrap()
                        .try_into()
                        .unwrap()
                ),
                timestamp: at("2020-03-11T00:13:54Z"),
                weight: 91.4,
                imp50: Some(381.1),
                imp5: Some(425.5),
            })
        );
    }

    #[test]
    fn missing_impedance_is_none() {
        let request =
            parse_request("24e4e40906737c9e020200d9c901b8132ac68b23b4000000000000000000987c7c4d")
                .unwrap();
        let Request::Measurement(m) = request else {
            panic!("{request:?}")
        };
        assert_eq!((m.weight, m.imp50, m.imp5), (91.4, None, None));
    }

    #[test]
    fn detects_registration() {
        let payload = "24e4e40906737cba020200ddd9fa072011060741014101ba020200ddd900";
        let request = parse_request(&sign(payload)).unwrap();
        assert!(
            matches!(request, Request::Registration { .. }),
            "{request:?}"
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse_request("24"), Err(ProtocolError::BadLength(2)));
        let bad_crc = "24e4e40906737c9e020200d9c901b8132af24223b40ee3109f0000000000dcc2d83e";
        assert!(matches!(
            parse_request(bad_crc),
            Err(ProtocolError::ChecksumMismatch { .. })
        ));
        let not_hex = "zz".repeat(34);
        assert_eq!(parse_request(&not_hex), Err(ProtocolError::NotHex));
        let unknown = sign(&format!("30e4e4090884f8{}", "0".repeat(46)));
        assert_eq!(
            parse_request(&unknown),
            Err(ProtocolError::UnknownType(0x30))
        );
    }
}
