//! Pure-Rust FIPS 180-4 SHA-1, RFC 4648 Base64, and RFC 6455 WebSocket handshake & framing (`Stage M1 §2.4`).
//! Zero external crate dependencies (`DEC-144`).

use std::io::{self, Read, Write};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_CLIENT_WS_FRAME_BYTES: usize = 256 * 1024;

/// Pure-Rust FIPS 180-4 SHA-1 digest used exclusively for RFC 6455 `Sec-WebSocket-Accept`.
pub fn sha1_bytes(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in padded.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Pure-Rust RFC 4648 Base64 encoder.
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Computes RFC 6455 `Sec-WebSocket-Accept` response header value from `Sec-WebSocket-Key`.
pub fn compute_websocket_accept_key(sec_websocket_key: &str) -> String {
    let mut concat = String::with_capacity(sec_websocket_key.trim().len() + WS_GUID.len());
    concat.push_str(sec_websocket_key.trim());
    concat.push_str(WS_GUID);
    let digest = sha1_bytes(concat.as_bytes());
    base64_encode(&digest)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsFrame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

/// Reads and unmasks a complete RFC 6455 WebSocket message (reassembling fragmented text/binary frames).
pub fn read_ws_frame<R: Read>(reader: &mut R) -> io::Result<WsFrame> {
    let mut frag_opcode: Option<u8> = None;
    let mut frag_buf: Vec<u8> = Vec::new();

    loop {
        // Read byte 0 using `read()` instead of `read_exact()` so a 500ms `SO_RCVTIMEO`
        // idle timeout on a quiet socket never discards a partially received header byte.
        let mut first = [0u8; 1];
        let n = reader.read(&mut first)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "WebSocket stream closed",
            ));
        }
        let mut second = [0u8; 1];
        reader.read_exact(&mut second)?;
        let hdr = [first[0], second[0]];
        let fin = (hdr[0] & 0x80) != 0;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        let mut payload_len = (hdr[1] & 0x7F) as usize;

        if payload_len == 126 {
            let mut ext = [0u8; 2];
            reader.read_exact(&mut ext)?;
            payload_len = u16::from_be_bytes(ext) as usize;
        } else if payload_len == 127 {
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext)?;
            let raw = u64::from_be_bytes(ext);
            if raw > MAX_CLIENT_WS_FRAME_BYTES as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WebSocket frame exceeds 256 KB limit",
                ));
            }
            payload_len = raw as usize;
        }

        if payload_len > MAX_CLIENT_WS_FRAME_BYTES
            || frag_buf.len().saturating_add(payload_len) > MAX_CLIENT_WS_FRAME_BYTES
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket message exceeds 256 KB limit",
            ));
        }

        let mut mask_key = [0u8; 4];
        if masked {
            reader.read_exact(&mut mask_key)?;
        }

        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            reader.read_exact(&mut payload)?;
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask_key[i & 3];
                }
            }
        }

        match opcode {
            0x8 => return Ok(WsFrame::Close),
            0x9 => return Ok(WsFrame::Ping(payload)),
            0xA => return Ok(WsFrame::Pong(payload)),
            0x1 | 0x2 => {
                if fin && frag_opcode.is_none() {
                    return if opcode == 0x1 {
                        let s = String::from_utf8(payload).map_err(|e| {
                            io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8 WS frame: {}", e))
                        })?;
                        Ok(WsFrame::Text(s))
                    } else {
                        Ok(WsFrame::Binary(payload))
                    };
                }
                frag_opcode = Some(opcode);
                frag_buf.extend_from_slice(&payload);
                if fin {
                    let op = frag_opcode.take().unwrap_or(0x1);
                    return if op == 0x1 {
                        let s = String::from_utf8(frag_buf).map_err(|e| {
                            io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8 WS message: {}", e))
                        })?;
                        Ok(WsFrame::Text(s))
                    } else {
                        Ok(WsFrame::Binary(frag_buf))
                    };
                }
            }
            0x0 => {
                frag_buf.extend_from_slice(&payload);
                if fin {
                    let op = frag_opcode.take().unwrap_or(0x1);
                    return if op == 0x1 {
                        let s = String::from_utf8(frag_buf).map_err(|e| {
                            io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8 WS message: {}", e))
                        })?;
                        Ok(WsFrame::Text(s))
                    } else {
                        Ok(WsFrame::Binary(frag_buf))
                    };
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Unsupported WebSocket opcode 0x{:X}", opcode),
                ));
            }
        }
    }
}

/// Writes an unmasked server->client RFC 6455 WebSocket frame.
pub fn write_ws_raw_frame<W: Write>(writer: &mut W, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        header.push(len as u8);
    } else if len <= 65_535 {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    writer.write_all(&header)?;
    if !payload.is_empty() {
        writer.write_all(payload)?;
    }
    writer.flush()
}

pub fn write_ws_text<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    write_ws_raw_frame(writer, 0x1, text.as_bytes())
}

pub fn write_ws_ping<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    write_ws_raw_frame(writer, 0x9, payload)
}

pub fn write_ws_pong<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    write_ws_raw_frame(writer, 0xA, payload)
}

pub fn write_ws_close<W: Write>(writer: &mut W) -> io::Result<()> {
    write_ws_raw_frame(writer, 0x8, &[])
}
