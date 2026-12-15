//! Minimal Minecraft "server list ping" so the info item can show live player counts.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Online { players: u32, max: u32 },
    Offline,
}

impl Status {
    pub fn is_online(&self) -> bool {
        matches!(self, Status::Online { .. })
    }

    pub fn players(&self) -> u32 {
        match self {
            Status::Online { players, .. } => *players,
            Status::Offline => 0,
        }
    }

    pub fn max(&self) -> u32 {
        match self {
            Status::Online { max, .. } => *max,
            Status::Offline => 0,
        }
    }
}

/// Pings `host:port` with the Java status protocol and returns the player counts.
pub fn ping(host: &str, port: u16, timeout_ms: u64) -> Status {
    match try_ping(host, port, timeout_ms) {
        Some((players, max)) => Status::Online { players, max },
        None => Status::Offline,
    }
}

fn try_ping(host: &str, port: u16, timeout_ms: u64) -> Option<(u32, u32)> {
    let timeout = Duration::from_millis(timeout_ms.max(1));
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;

    // Handshake (packet id 0), then status request (packet id 0).
    let mut handshake = Vec::new();
    write_varint(&mut handshake, 0x00);
    write_varint(&mut handshake, -1); // protocol version: -1 = "just pinging"
    write_string(&mut handshake, host);
    handshake.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut handshake, 1); // next state: status

    let mut packet = Vec::new();
    write_varint(&mut packet, handshake.len() as i32);
    packet.extend_from_slice(&handshake);
    stream.write_all(&packet).ok()?;

    stream.write_all(&[0x01, 0x00]).ok()?;

    let length = read_varint(&mut stream)?;
    if length <= 0 || length > 2 * 1024 * 1024 {
        return None;
    }

    let mut body = vec![0u8; length as usize];
    stream.read_exact(&mut body).ok()?;

    // body = varint packet id + varint string length + json
    let mut cursor = 0usize;
    read_varint_from(&body, &mut cursor)?;
    let json_len = read_varint_from(&body, &mut cursor)? as usize;
    let end = (cursor + json_len).min(body.len());
    let json = &body[cursor..end];

    let players = extract_number(json, b"\"online\"")?;
    let max = extract_number(json, b"\"max\"").unwrap_or(0);
    Some((players, max))
}

/// Finds `"online": 12` in the raw JSON bytes and parses `12`, without building
/// a string or going through a JSON crate.
fn extract_number(json: &[u8], key: &[u8]) -> Option<u32> {
    let start = json.windows(key.len()).position(|window| window == key)? + key.len();
    let rest = &json[start..];
    let colon = rest.iter().position(|byte| *byte == b':')?;

    let mut value: u32 = 0;
    let mut seen = false;
    for byte in &rest[colon + 1..] {
        match byte {
            b'0'..=b'9' => {
                value = value
                    .saturating_mul(10)
                    .saturating_add((byte - b'0') as u32);
                seen = true;
            }
            b' ' | b'\t' | b'\r' | b'\n' if !seen => {}
            _ => break,
        }
    }
    seen.then_some(value)
}

fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut current = value as u32;
    loop {
        let mut byte = (current & 0x7F) as u8;
        current >>= 7;
        if current != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if current == 0 {
            break;
        }
    }
}

fn write_string(out: &mut Vec<u8>, value: &str) {
    write_varint(out, value.len() as i32);
    out.extend_from_slice(value.as_bytes());
}

fn read_varint(stream: &mut TcpStream) -> Option<i32> {
    let mut result = 0u32;
    for shift in 0..5 {
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).ok()?;
        result |= ((byte[0] & 0x7F) as u32) << (shift * 7);
        if byte[0] & 0x80 == 0 {
            return Some(result as i32);
        }
    }
    None
}

fn read_varint_from(buf: &[u8], cursor: &mut usize) -> Option<i32> {
    let mut result = 0u32;
    for shift in 0..5 {
        let byte = *buf.get(*cursor)?;
        *cursor += 1;
        result |= ((byte & 0x7F) as u32) << (shift * 7);
        if byte & 0x80 == 0 {
            return Some(result as i32);
        }
    }
    None
}
