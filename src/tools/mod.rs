use base64::engine::general_purpose::{STANDARD, URL_SAFE};
use base64::Engine;
use md5::{Digest as _, Md5};
use sha1::Sha1;
use sha2::Sha256;
use std::fmt::Write;

#[derive(Debug, Clone)]
pub struct HashResult {
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub byte_len: usize,
}

pub fn compute_hashes(data: &[u8]) -> HashResult {
    let mut m = Md5::new();
    m.update(data);
    let md5 = to_hex(&m.finalize());

    let mut s1 = Sha1::new();
    s1.update(data);
    let sha1 = to_hex(&s1.finalize());

    let mut s256 = Sha256::new();
    s256.update(data);
    let sha256 = to_hex(&s256.finalize());

    HashResult {
        md5,
        sha1,
        sha256,
        byte_len: data.len(),
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn base64_encode(input: &str) -> String {
    STANDARD.encode(input.as_bytes())
}

pub fn base64_decode(input: &str) -> Result<String, String> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = STANDARD
        .decode(&cleaned)
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .map_err(|e| format!("Invalid Base64: {e}"))?;
    String::from_utf8(bytes).map_err(|e| format!("Decoded bytes are not UTF-8: {e}"))
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub fn url_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|e| e.to_string())?;
            let val = u8::from_str_radix(hex, 16).map_err(|e| format!("Invalid % escape: {e}"))?;
            out.push(val);
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| format!("Invalid UTF-8: {e}"))
}

pub fn json_pretty(input: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(input).map_err(|e| format!("Invalid JSON: {e}"))?;
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

pub fn json_minify(input: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(input).map_err(|e| format!("Invalid JSON: {e}"))?;
    serde_json::to_string(&v).map_err(|e| e.to_string())
}

/// Format bytes into a classic Notepad++ Hex-Editor style dump line slice for a virtualized window.
pub fn format_hex_line(offset: usize, chunk: &[u8]) -> String {
    let mut line = String::with_capacity(80);
    let _ = write!(&mut line, "{offset:08X}  ");
    for i in 0..16 {
        if i == 8 {
            line.push(' ');
        }
        if let Some(&b) = chunk.get(i) {
            let _ = write!(&mut line, "{b:02X} ");
        } else {
            line.push_str("   ");
        }
    }
    line.push_str(" |");
    for &b in chunk {
        if (0x20..=0x7E).contains(&b) {
            line.push(b as char);
        } else {
            line.push('.');
        }
    }
    for _ in chunk.len()..16 {
        line.push(' ');
    }
    line.push('|');
    line
}
