//! EchoLink wire formats for the two UDP channels.
//!
//! Control (port 5199) carries RTCP-style SDES and BYE packets, with RTP version 3.
//! Audio (port 5198) carries voice packets and "oNDATA" text packets.

use crate::{from_latin1, to_latin1};

const RTCP_RR: u8 = 201;
const RTCP_SDES: u8 = 202;
const RTCP_BYE: u8 = 203;
/// Empty receiver report that leads every control packet.
const RR_HEADER: [u8; 8] = [0xC0, RTCP_RR, 0x00, 0x01, 0, 0, 0, 0];

pub const FRAMES_PER_PACKET: usize = 4;
pub const SAMPLES_PER_PACKET: usize = 640;
const VOICE_HEADER: usize = 12;
const GSM_PAYLOAD_TYPE: u8 = 3;

pub fn sdes(callsign: &str, name: &str) -> Vec<u8> {
    let mut chunk: Vec<u8> = vec![0xC1, RTCP_SDES, 0, 0, 0, 0, 0, 0];
    let mut item = |kind: u8, text: &str| {
        let mut bytes = to_latin1(text);
        bytes.truncate(255);
        chunk.push(kind);
        chunk.push(bytes.len() as u8);
        chunk.extend_from_slice(&bytes);
    };
    item(1, "CALLSIGN");
    item(2, &format!("{callsign:<15}{name}"));
    item(3, "CALLSIGN");
    item(4, "08:30");
    chunk.extend_from_slice(&[0, 0]);
    while chunk.len() % 4 != 0 {
        chunk.push(0);
    }
    let words = chunk.len() / 4 - 1;
    chunk[2] = (words >> 8) as u8;
    chunk[3] = (words & 0xFF) as u8;
    let mut out = RR_HEADER.to_vec();
    out.extend_from_slice(&chunk);
    out
}

pub fn bye() -> Vec<u8> {
    let mut out = RR_HEADER.to_vec();
    out.extend_from_slice(&[0xC1, RTCP_BYE, 0x00, 0x03, 0, 0, 0, 0, 0x07]);
    out.extend_from_slice(b"jan2002");
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Sdes { callsign: String, name: String },
    Bye,
    Other,
}

pub fn classify_control(b: &[u8]) -> Control {
    if b.len() < 4 {
        return Control::Other;
    }
    let version = b[0] >> 6;
    if !(version == 3 || version == 1) || b[0] & 0x20 != 0 || !(b[1] == 200 || b[1] == RTCP_RR) {
        return Control::Other;
    }
    let mut found: Option<Control> = None;
    let mut saw_bye = false;
    let mut off = 0;
    while off + 4 <= b.len() {
        if off > 0 && b[off] >> 6 != 3 {
            break;
        }
        let length = (((b[off + 2] as usize) << 8) | b[off + 3] as usize) * 4 + 4;
        let end = (off + length).min(b.len());
        if b[off + 1] == RTCP_BYE {
            saw_bye = true;
        }
        if b[off + 1] == RTCP_SDES && found.is_none() && b[off] & 0x1F > 0 {
            found = Some(parse_sdes_chunk(&b[off..end]));
        }
        off += length;
    }
    if saw_bye {
        return Control::Bye;
    }
    found.unwrap_or(Control::Other)
}

fn parse_sdes_chunk(c: &[u8]) -> Control {
    let mut i = 8;
    let mut name_item = String::new();
    while i + 2 <= c.len() {
        let kind = c[i];
        if kind == 0 {
            break;
        }
        let len = c[i + 1] as usize;
        if i + 2 + len > c.len() {
            break;
        }
        if kind == 2 {
            name_item = from_latin1(&c[i + 2..i + 2 + len]);
        }
        i += 2 + len;
    }
    let trimmed = name_item.trim_start();
    let (call, rest) = match trimmed.find(char::is_whitespace) {
        Some(at) => (&trimmed[..at], trimmed[at..].trim()),
        None => (trimmed, ""),
    };
    Control::Sdes { callsign: sanitize_callsign(call), name: rest.to_string() }
}

fn sanitize_callsign(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || "-/*_".contains(*c)).take(32).collect()
}

pub fn voice(sequence: u16, gsm: &[u8]) -> Vec<u8> {
    let mut d = vec![0xC0, GSM_PAYLOAD_TYPE, (sequence >> 8) as u8, (sequence & 0xFF) as u8, 0, 0, 0, 0, 0, 0, 0, 0];
    d.extend_from_slice(gsm);
    d
}

pub fn info(text: &str) -> Vec<u8> {
    let mut d = b"oNDATA\r".to_vec();
    d.extend_from_slice(&to_latin1(&text.replace('\n', "\r")));
    d.push(0);
    d
}

pub fn chat(callsign: &str, message: &str) -> Vec<u8> {
    let mut d = b"oNDATA".to_vec();
    d.extend_from_slice(&to_latin1(&format!("{callsign}>{message}\r\n")));
    d.push(0);
    d
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audio {
    Gsm { sequence: u16, frames: Vec<u8> },
    UnsupportedVoice { payload_type: u8 },
    Info(String),
    Chat(String),
    Other,
}

pub fn classify_audio(b: &[u8]) -> Audio {
    let Some(&first) = b.first() else { return Audio::Other };
    if first == 0xC0 {
        if b.len() < VOICE_HEADER {
            return Audio::Other;
        }
        if b[1] != GSM_PAYLOAD_TYPE {
            return Audio::UnsupportedVoice { payload_type: b[1] };
        }
        let end = VOICE_HEADER + FRAMES_PER_PACKET * 33;
        if b.len() < end {
            return Audio::Other;
        }
        return Audio::Gsm { sequence: ((b[2] as u16) << 8) | b[3] as u16, frames: b[VOICE_HEADER..end].to_vec() };
    }
    if b.len() < 7 || &b[1..6] != b"NDATA" {
        return Audio::Other;
    }
    let is_info = b[6] == 0x0D;
    let start = if is_info { 7 } else { 6 };
    let Some(nul) = b[start..].iter().position(|&c| c == 0) else { return Audio::Other };
    let text = from_latin1(&b[start..start + nul]).replace("\r\n", "\n").replace('\r', "\n");
    if is_info {
        Audio::Info(text)
    } else {
        Audio::Chat(text.trim_matches('\n').to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bye_is_the_known_24_bytes() {
        let mut expected = vec![0xC0, 201, 0, 1, 0, 0, 0, 0, 0xC1, 203, 0, 3, 0, 0, 0, 0, 7];
        expected.extend_from_slice(b"jan2002");
        assert_eq!(bye(), expected);
        assert_eq!(classify_control(&bye()), Control::Bye);
    }

    #[test]
    fn sdes_layout_and_round_trip() {
        let p = sdes("N0CALL", "Pat");
        assert_eq!(&p[0..8], &[0xC0, 201, 0, 1, 0, 0, 0, 0]);
        assert_eq!(&p[8..10], &[0xC1, 202]);
        assert_eq!(p.len() % 4, 0);
        assert_eq!(((((p[10] as usize) << 8) | p[11] as usize) + 1) * 4, p.len() - 8);
        assert_eq!(&p[16..26], b"\x01\x08CALLSIGN");
        assert_eq!(p[26], 2);
        assert_eq!(&p[28..28 + p[27] as usize], b"N0CALL         Pat");
        assert_eq!(classify_control(&p), Control::Sdes { callsign: "N0CALL".into(), name: "Pat".into() });
    }

    #[test]
    fn voice_packet() {
        let gsm = vec![0xD5u8; 132];
        let p = voice(0x0102, &gsm);
        assert_eq!(p.len(), 144);
        assert_eq!(&p[..4], &[0xC0, 3, 1, 2]);
        assert_eq!(classify_audio(&p), Audio::Gsm { sequence: 0x0102, frames: gsm });
    }

    #[test]
    fn info_and_chat() {
        assert_eq!(classify_audio(&info("Station N0CALL\nAnytown, ID")), Audio::Info("Station N0CALL\nAnytown, ID".into()));
        assert_eq!(classify_audio(&chat("N0CALL", "hello")), Audio::Chat("N0CALL>hello".into()));
        assert_eq!(classify_audio(b"garbage"), Audio::Other);
    }
}
