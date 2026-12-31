//! Build script: embed Alice's icon resource and pack the WebView2 loader.
//!
//! `runtime/WebView2Loader.dll` (194,912 bytes) is stored in the app as an LZ4
//! block (raw block, no frame) and unpacked only when the loader file next to
//! the profile is missing or has the wrong size, so the executable carries the
//! loader in about half its size. The round trip is checked here on every
//! build.

use std::env;
use std::fs;
use std::path::PathBuf;

const MIN_MATCH: usize = 4;
const LAST_LITERALS: usize = 5;
const MF_LIMIT: usize = 12;
const MAX_DISTANCE: usize = 65_535;
const HASH_BITS: usize = 16;

fn hash4(data: &[u8], at: usize) -> usize {
    let value = u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
    (value.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
}

fn emit_length(out: &mut Vec<u8>, mut rest: usize) {
    while rest >= 255 {
        out.push(255);
        rest -= 255;
    }
    out.push(rest as u8);
}

fn emit_sequence(out: &mut Vec<u8>, literals: &[u8], distance: usize, match_len: usize) {
    let lit_len = literals.len();
    let match_code = match_len - MIN_MATCH;
    out.push(((lit_len.min(15) as u8) << 4) | match_code.min(15) as u8);
    if lit_len >= 15 {
        emit_length(out, lit_len - 15);
    }
    out.extend_from_slice(literals);
    out.extend_from_slice(&(distance as u16).to_le_bytes());
    if match_code >= 15 {
        emit_length(out, match_code - 15);
    }
}

fn emit_last_literals(out: &mut Vec<u8>, literals: &[u8]) {
    let lit_len = literals.len();
    out.push((lit_len.min(15) as u8) << 4);
    if lit_len >= 15 {
        emit_length(out, lit_len - 15);
    }
    out.extend_from_slice(literals);
}

/// Longest match for `data[at..]` within the window, walking the hash chain
/// up to `depth` candidates. Returns (length, distance).
fn find_match(
    data: &[u8],
    at: usize,
    head: &[u32],
    prev: &[u32],
    depth: usize,
) -> Option<(usize, usize)> {
    let n = data.len();
    let max_len = n - LAST_LITERALS - at;
    if max_len < MIN_MATCH {
        return None;
    }
    let mut best_len = MIN_MATCH - 1;
    let mut best_dist = 0usize;
    let mut candidate = head[hash4(data, at)];
    let mut steps = 0usize;
    while candidate != 0 && steps < depth {
        let pos = (candidate - 1) as usize;
        candidate = prev[pos];
        steps += 1;
        let distance = at - pos;
        if distance == 0 || distance > MAX_DISTANCE {
            continue;
        }
        if data[pos + best_len] != data[at + best_len]
            || data[pos..pos + MIN_MATCH] != data[at..at + MIN_MATCH]
        {
            continue;
        }
        let mut len = MIN_MATCH;
        while len < max_len && data[pos + len] == data[at + len] {
            len += 1;
        }
        if len > best_len {
            best_len = len;
            best_dist = distance;
            if len == max_len {
                break;
            }
        }
    }
    if best_len >= MIN_MATCH {
        Some((best_len, best_dist))
    } else {
        None
    }
}

/// LZ4 block compressor with a 64 KiB window, hash chains and one-step lazy
/// matching.
fn lz4_pack(data: &[u8]) -> Vec<u8> {
    const DEPTH: usize = 32;
    let n = data.len();
    let mut out = Vec::with_capacity(n);
    if n <= MF_LIMIT {
        emit_last_literals(&mut out, data);
        return out;
    }
    let mut head = vec![0u32; 1 << HASH_BITS];
    let mut prev = vec![0u32; n];
    let limit = n - MF_LIMIT;
    let insert = |at: usize, head: &mut Vec<u32>, prev: &mut Vec<u32>| {
        let hash = hash4(data, at);
        prev[at] = head[hash];
        head[hash] = (at + 1) as u32;
    };
    let mut anchor = 0usize;
    let mut ip = 0usize;
    while ip < limit {
        let found = find_match(data, ip, &head, &prev, DEPTH);
        insert(ip, &mut head, &mut prev);
        let Some((len, distance)) = found else {
            ip += 1;
            continue;
        };
        // Lazy match: one literal now for a longer match at the next byte.
        if ip + 1 < limit {
            let next = find_match(data, ip + 1, &head, &prev, DEPTH);
            if next.map_or(false, |(next_len, _)| next_len > len) {
                ip += 1;
                continue;
            }
        }
        emit_sequence(&mut out, &data[anchor..ip], distance, len);
        let end = ip + len;
        let mut position = ip + 1;
        while position < end && position < limit {
            insert(position, &mut head, &mut prev);
            position += 1;
        }
        ip = end;
        anchor = end;
    }
    emit_last_literals(&mut out, &data[anchor..]);
    out
}

/// Decode an LZ4 block; used only to verify the packed loader at build time.
fn lz4_unpack(src: &[u8], raw_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw_len);
    let mut i = 0usize;
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut literals = (token >> 4) as usize;
        if literals == 15 {
            loop {
                let extra = src[i] as usize;
                i += 1;
                literals += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(&src[i..i + literals]);
        i += literals;
        if i >= src.len() {
            break;
        }
        let distance = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
        i += 2;
        let mut length = (token & 15) as usize + MIN_MATCH;
        if (token & 15) == 15 {
            loop {
                let extra = src[i] as usize;
                i += 1;
                length += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        let start = out.len() - distance;
        for step in 0..length {
            let byte = out[start + step];
            out.push(byte);
        }
    }
    out
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    alice_icon_resource::embed_icon_for_manifest(&manifest);

    let root = manifest
        .parent()
        .and_then(std::path::Path::parent)
        .expect("crate manifest lives under crates/");
    let loader = root.join("runtime").join("WebView2Loader.dll");
    println!("cargo:rerun-if-changed={}", loader.display());
    let raw = fs::read(&loader).expect("read runtime/WebView2Loader.dll");
    let packed = lz4_pack(&raw);
    assert_eq!(lz4_unpack(&packed, raw.len()), raw, "loader round trip");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out_dir.join("loader.lz4"), &packed).expect("write loader.lz4");
    println!("cargo:rerun-if-changed=build.rs");
}
