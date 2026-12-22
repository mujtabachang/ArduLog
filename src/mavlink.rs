//! The small part of MAVLink needed to list, download and erase logs.
//!
//! `Request` is the complete set of messages this program can send. There is deliberately no way
//! to write a parameter, arm or change mode.

/// Our system id. Not 255, which the vehicle would take for its controlling ground station and
/// could then raise a ground-station failsafe for when we disconnect.
const OUR_SYSTEM: u8 = 250;
const OUR_COMPONENT: u8 = 190;
pub const LOG_CHUNK: usize = 90;

const MSG_HEARTBEAT: u32 = 0;
const MSG_COMMAND_LONG: u32 = 76;
const MSG_LOG_REQUEST_LIST: u32 = 117;
const MSG_LOG_ENTRY: u32 = 118;
const MSG_LOG_REQUEST_DATA: u32 = 119;
const MSG_LOG_DATA: u32 = 120;
const MSG_LOG_ERASE: u32 = 121;
const MSG_LOG_REQUEST_END: u32 = 122;
const MSG_AUTOPILOT_VERSION: u32 = 148;

/// (checksum seed, full payload length)
fn message_info(id: u32) -> Option<(u8, usize)> {
    Some(match id {
        MSG_HEARTBEAT => (50, 9),
        MSG_COMMAND_LONG => (152, 33),
        MSG_LOG_REQUEST_LIST => (128, 6),
        MSG_LOG_ENTRY => (56, 14),
        MSG_LOG_REQUEST_DATA => (116, 12),
        MSG_LOG_DATA => (134, 97),
        MSG_LOG_ERASE => (237, 2),
        MSG_LOG_REQUEST_END => (203, 2),
        MSG_AUTOPILOT_VERSION => (178, 78),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Heartbeat,
    /// Asks for AUTOPILOT_VERSION.
    Version,
    LogList { first: u16, last: u16 },
    LogData { id: u16, offset: u32, count: u32 },
    /// Permanently deletes every log on the vehicle; the protocol has no way to pick some.
    /// Sent only by `Session::erase_logs`.
    EraseAllLogs,
    /// Ends a transfer so the vehicle resumes normal logging.
    LogEnd,
}

impl Request {
    pub fn encode(self, target: (u8, u8), seq: u8) -> Vec<u8> {
        let mut p = Vec::new();
        let id = match self {
            Request::Heartbeat => {
                p.extend(0u32.to_le_bytes());
                p.extend([6, 8, 0, 0, 3]); // ground station, no autopilot
                MSG_HEARTBEAT
            }
            Request::Version => {
                p.extend((MSG_AUTOPILOT_VERSION as f32).to_le_bytes());
                p.extend([0; 24]);
                p.extend(512u16.to_le_bytes()); // MAV_CMD_REQUEST_MESSAGE
                p.extend([target.0, target.1, 0]);
                MSG_COMMAND_LONG
            }
            Request::LogList { first, last } => {
                p.extend(first.to_le_bytes());
                p.extend(last.to_le_bytes());
                p.extend([target.0, target.1]);
                MSG_LOG_REQUEST_LIST
            }
            Request::LogData { id, offset, count } => {
                p.extend(offset.to_le_bytes());
                p.extend(count.to_le_bytes());
                p.extend(id.to_le_bytes());
                p.extend([target.0, target.1]);
                MSG_LOG_REQUEST_DATA
            }
            Request::EraseAllLogs => {
                p.extend([target.0, target.1]);
                MSG_LOG_ERASE
            }
            Request::LogEnd => {
                p.extend([target.0, target.1]);
                MSG_LOG_REQUEST_END
            }
        };
        frame_v1(id, &p, (OUR_SYSTEM, OUR_COMPONENT), seq)
    }
}

pub(crate) fn frame_v1(id: u32, payload: &[u8], from: (u8, u8), seq: u8) -> Vec<u8> {
    let (extra, len) = message_info(id).unwrap();
    // Version 1 frames carry only the original fields, which for AUTOPILOT_VERSION is 60 bytes.
    debug_assert!(payload.len() == len || id == MSG_AUTOPILOT_VERSION);
    let mut f = vec![0xFE, payload.len() as u8, seq, from.0, from.1, id as u8];
    f.extend(payload);
    let crc = checksum(&f[1..], extra);
    f.extend(crc.to_le_bytes());
    f
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub system: u8,
    pub component: u8,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Heartbeat { kind: u8, autopilot: u8, base_mode: u8, custom_mode: u32 },
    Version { firmware: u32, git_hash: String },
    LogEntry { utc: u32, size: u32, id: u16, num_logs: u16, last: u16 },
    LogData { offset: u32, id: u16, data: Vec<u8> },
}

fn checksum(bytes: &[u8], extra: u8) -> u16 {
    bytes.iter().chain(&[extra]).fold(0xFFFF, |crc: u16, b| {
        let mut t = b ^ (crc as u8);
        t ^= t << 4;
        let t = t as u16;
        (crc >> 8) ^ (t << 8) ^ (t << 3) ^ (t >> 4)
    })
}

/// Splits a byte stream into messages, ignoring anything damaged or not needed here.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Message> {
        self.buf.extend(bytes);
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < self.buf.len() {
            let b = &self.buf[pos..];
            let (header, total, id) = match b[0] {
                0xFE => {
                    if b.len() < 6 {
                        break;
                    }
                    (6, 8 + b[1] as usize, b[5] as u32)
                }
                0xFD => {
                    if b.len() < 10 {
                        break;
                    }
                    let signature = if b[2] & 1 != 0 { 13 } else { 0 };
                    (10, 12 + b[1] as usize + signature, u32::from_le_bytes([b[7], b[8], b[9], 0]))
                }
                _ => {
                    pos += 1;
                    continue;
                }
            };
            let Some((extra, full)) = message_info(id) else {
                // Not a message we use, so its checksum cannot be verified. Step over it only if
                // another frame follows directly; otherwise the header was probably a stray byte.
                match b.get(total) {
                    None if b.len() < total => break,
                    None | Some(0xFE | 0xFD) => pos += total,
                    Some(_) => pos += 1,
                }
                continue;
            };
            if b.len() < total {
                break;
            }
            let len = b[1] as usize;
            let end = header + len;
            if checksum(&b[1..end], extra) != u16::from_le_bytes([b[end], b[end + 1]]) {
                pos += 1;
                continue;
            }
            // Version 2 drops trailing zeros; put them back.
            let mut p = b[header..end].to_vec();
            p.resize(full.max(len), 0);
            let (system, component) = if header == 6 { (b[3], b[4]) } else { (b[5], b[6]) };
            if let Some(body) = decode(id, &p) {
                out.push(Message { system, component, body });
            }
            pos += total;
        }
        self.buf.drain(..pos);
        out
    }
}

fn decode(id: u32, p: &[u8]) -> Option<Body> {
    let u16_at = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(p[i..i + 4].try_into().unwrap());
    Some(match id {
        MSG_HEARTBEAT => Body::Heartbeat { custom_mode: u32_at(0), kind: p[4], autopilot: p[5], base_mode: p[6] },
        MSG_AUTOPILOT_VERSION => Body::Version {
            firmware: u32_at(16),
            git_hash: p[36..44].iter().filter(|b| b.is_ascii_alphanumeric()).map(|b| *b as char).collect(),
        },
        MSG_LOG_ENTRY => {
            Body::LogEntry { utc: u32_at(0), size: u32_at(4), id: u16_at(8), num_logs: u16_at(10), last: u16_at(12) }
        }
        MSG_LOG_DATA => {
            let count = (p[6] as usize).min(LOG_CHUNK);
            Body::LogData { offset: u32_at(0), id: u16_at(4), data: p[7..7 + count].to_vec() }
        }
        _ => return None,
    })
}

/// "4.6.2", with a suffix for anything but an official release.
pub fn firmware_version(v: u32) -> String {
    let [kind, patch, minor, major] = v.to_le_bytes();
    let suffix = match kind {
        255 => "",
        192.. => "-rc",
        128.. => "-beta",
        64.. => "-alpha",
        _ => "-dev",
    };
    format!("{major}.{minor}.{patch}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference frames generated with pymavlink 2.4.49 (srcSystem=250, srcComponent=190).
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn requests_match_pymavlink() {
        let t = (1, 1);
        for (req, want) in [
            (Request::Heartbeat, HEARTBEAT),
            (Request::Version, VERSION),
            (Request::LogList { first: 0, last: 0xFFFF }, LIST),
            (Request::LogData { id: 2, offset: 900, count: 11161600 }, DATA),
            (Request::EraseAllLogs, ERASE),
            (Request::LogEnd, END),
        ] {
            assert_eq!(req.encode(t, 7), hex(want), "{req:?}");
        }
    }

    #[test]
    fn decodes_version_2_frames_split_anywhere_among_noise() {
        let mut stream = vec![0x00, 0xFE, 0x55];
        stream.extend(hex(V2_HEARTBEAT));
        stream.extend(hex(V2_ATTITUDE)); // a message we do not use
        stream.extend(hex(V2_LOG_DATA));
        let mut damaged = hex(V2_LOG_DATA);
        damaged[20] ^= 1;
        stream.extend(damaged);
        stream.extend(hex(V2_HEARTBEAT));
        for step in [1, 7, 1000] {
            let mut d = Decoder::default();
            let got: Vec<Message> = stream.chunks(step).flat_map(|c| d.push(c)).collect();
            assert_eq!(got.len(), 3, "step {step}");
            assert_eq!(got[0].body, Body::Heartbeat { kind: 2, autopilot: 3, base_mode: 81, custom_mode: 5 });
            let mut data = vec![9u8; 4];
            data.resize(90, 0);
            assert_eq!(got[1].body, Body::LogData { offset: 180, id: 2, data });
        }
    }

    #[test]
    fn versions() {
        assert_eq!(firmware_version(u32::from_le_bytes([255, 2, 6, 4])), "4.6.2");
        assert_eq!(firmware_version(u32::from_le_bytes([0, 0, 7, 4])), "4.7.0-dev");
    }

    include!("mavlink_frames.rs");
}
