//! Compile the text filter list into a compact binary database.
//!
//! `assets/blocklist.txt` stays the editable source of truth. At build time it
//! is parsed with the same rules as `FilterData::extend`, then host rules are
//! stored as a static hash-and-displace table with 22-bit fingerprints instead
//! of a 2.4 MB list of host strings. The release binary carries only the
//! compact table and the cosmetic selectors, so the exe is much smaller and
//! startup allocates no host map.
//!
//! Each slot is 24 bits: a 22-bit fingerprint and a 2-bit category, so the
//! 2^17-slot table is 384 KiB instead of 512 KiB. Displacements are 12-bit
//! (two per three bytes): the layout search caps a bucket's displacement at
//! 4,095 slots and retries another seed if a layout needs more. Site-scoped
//! cosmetic rules are written once per host (`host<TAB>selector<TAB>...`), so
//! a selector shared by several sites is stored once per site instead of once
//! per rule line.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::PathBuf;

const MAGIC: &[u8; 8] = b"ALICEBF3";
const VERSION: u32 = 3;
const TABLE_BITS: u32 = 17;
const BUCKET_BITS: u32 = 14;
const MAX_DISP: u32 = 0x0FFF;
const MAX_GENERIC_COSMETIC: usize = 4096;
const MAX_SITE_COSMETIC: usize = 24_000;
const MAX_SELECTOR_LEN: usize = 240;

const H2_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

const PROCEDURAL: &[&str] = &[
    ":has-text(",
    ":upward(",
    ":xpath(",
    ":style(",
    ":remove(",
    ":remove-attr(",
    ":remove-class(",
    ":matches-css(",
    ":matches-css-before(",
    ":matches-css-after(",
    ":matches-attr(",
    ":matches-path(",
    ":matches-media(",
    ":matches-prop(",
    ":min-text-length(",
    ":watch-attr(",
    ":others(",
    ":nth-ancestor(",
    ":compiled(",
    ":spath(",
    ":shadow(",
];

fn mix64(mut z: u64) -> u64 {
    z ^= z >> 33;
    z = z.wrapping_mul(0xff51_afd7_ed55_8ccd);
    z ^= z >> 33;
    z = z.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    z ^ (z >> 33)
}

fn hash_host(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in text.as_bytes() {
        h ^= byte as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    mix64(h)
}

fn h2(h: u64, seed: u32) -> u64 {
    mix64(h ^ H2_SEED ^ (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// 22-bit fingerprint stored in bits 2..23 of a 24-bit slot entry.
fn fingerprint(h: u64) -> u32 {
    let fp = (h >> 42) as u32;
    if fp == 0 {
        1
    } else {
        fp
    }
}

fn plain_host(raw: &str) -> Option<&str> {
    let host = raw.trim();
    if host.len() < 4
        || host.len() > 253
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return None;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(host)
}

fn is_plain_css(selector: &str) -> bool {
    if selector.is_empty() || selector.len() > MAX_SELECTOR_LEN {
        return false;
    }
    if selector.starts_with('+') || selector.starts_with('^') || selector.contains("-abp-") {
        return false;
    }
    if selector
        .bytes()
        .any(|b| b == b'{' || b == b'}' || b == b'\n' || b == b'\r' || b == b'\t' || b == 0)
    {
        return false;
    }
    !PROCEDURAL.iter().any(|op| selector.contains(op))
}

fn clean_host(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    for prefix in ["0.0.0.0 ", "127.0.0.1 ", "::1 "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
        }
    }
    if let Some(i) = s.find('$') {
        s = &s[..i];
    }
    s = s.trim_end_matches('^');
    s = s.trim_end_matches('|');
    s = s.trim_end_matches('.');
    if s.contains('/') {
        return None;
    }
    let host = s.to_ascii_lowercase();
    if host.len() < 4
        || !host.contains('.')
        || host.contains('*')
        || host.contains('?')
        || host.contains(' ')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(host)
}

#[derive(Default)]
struct Parsed {
    rules: HashMap<String, u8>,
    exceptions: HashSet<String>,
    generic: Vec<String>,
    /// Site-scoped selectors grouped per host, hosts sorted, selectors in
    /// first-seen order with duplicates dropped.
    site: BTreeMap<String, Vec<String>>,
    site_rules: usize,
    unsupported: usize,
}

fn parse(text: &str) -> Parsed {
    // Category values match the runtime enum: Ads = 0, Trackers = 1, Telemetry = 2.
    let mut out = Parsed::default();
    let mut category = 0u8;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('!') {
            let lower = line.to_ascii_lowercase();
            if lower.contains("[trackers]") {
                category = 1;
            } else if lower.contains("[telemetry]") {
                category = 2;
            } else if lower.contains("[ads]") {
                category = 0;
            }
            continue;
        }
        if line.starts_with('[') {
            continue;
        }
        if let Some(selector) = line.strip_prefix("##") {
            let selector = selector.trim();
            if is_plain_css(selector) && out.generic.len() < MAX_GENERIC_COSMETIC {
                out.generic.push(selector.to_string());
            } else if !selector.is_empty() {
                out.unsupported += 1;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("@@||") {
            match clean_host(rest) {
                Some(host) => {
                    out.exceptions.insert(host);
                }
                None => out.unsupported += 1,
            }
            continue;
        }
        if let Some((domains, selector)) = line.split_once("##") {
            let selector = selector.trim();
            if !is_plain_css(selector) {
                out.unsupported += 1;
                continue;
            }
            let mut hosts: Vec<String> = Vec::new();
            let mut bad = false;
            for part in domains.split(',') {
                match plain_host(part) {
                    Some(host) if hosts.len() < 8 => hosts.push(host.to_string()),
                    _ => {
                        bad = true;
                        break;
                    }
                }
            }
            if bad || hosts.is_empty() {
                out.unsupported += 1;
                continue;
            }
            for host in hosts {
                if out.site_rules >= MAX_SITE_COSMETIC {
                    break;
                }
                // Per-host selector cap and duplicate skip mirror the runtime
                // parser: a selector already listed for the host is one rule.
                let selectors = out.site.entry(host).or_default();
                if selectors.len() < 512 && !selectors.iter().any(|s| s == selector) {
                    selectors.push(selector.to_string());
                    out.site_rules += 1;
                }
            }
            continue;
        }
        let body = line.strip_prefix("||").unwrap_or(line);
        match clean_host(body) {
            Some(host) => {
                out.rules.entry(host).or_insert(category);
            }
            None => out.unsupported += 1,
        }
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=assets/blocklist.txt");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let text = fs::read_to_string(root.join("assets/blocklist.txt")).expect("read blocklist.txt");
    let parsed = parse(&text);

    let mut rules: Vec<(String, u64, u8)> = parsed
        .rules
        .iter()
        .map(|(host, &cat)| (host.clone(), hash_host(host), cat))
        .collect();
    // Deterministic ordering regardless of HashMap iteration.
    rules.sort_by(|a, b| a.0.cmp(&b.0));

    let mut exceptions: Vec<u64> = parsed.exceptions.iter().map(|host| hash_host(host)).collect();
    exceptions.sort_unstable();

    let table_size = 1usize << TABLE_BITS;
    let table_mask = table_size - 1;
    let bucket_count = 1usize << BUCKET_BITS;
    let bucket_mask = bucket_count - 1;
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); bucket_count];
    for (index, &(_, h, _)) in rules.iter().enumerate() {
        buckets[(h as usize) & bucket_mask].push(index);
    }
    // Hardest buckets first, as in hash-and-displace construction.
    let mut order: Vec<usize> = (0..bucket_count)
        .filter(|&b| !buckets[b].is_empty())
        .collect();
    order.sort_by_key(|&b| std::cmp::Reverse(buckets[b].len()));

    // Two keys in one bucket that share a slot hash modulo the table size can
    // never be separated by a displacement, so try fresh slot seeds until a
    // collision-free layout is found. This is deterministic and fast.
    let mut placed_layout: Option<(Vec<u32>, Vec<u16>, u32)> = None;
    for seed in 0..=255u32 {
        let mut slots = vec![0u32; table_size];
        let mut disps = vec![0u16; bucket_count];
        let mut failed = false;
        'bucket: for &b in &order {
            let group = &buckets[b];
            let offsets: Vec<u64> = group
                .iter()
                .map(|&ri| h2(rules[ri].1, seed) & table_mask as u64)
                .collect();
            for i in 0..offsets.len() {
                for j in (i + 1)..offsets.len() {
                    if offsets[i] == offsets[j] {
                        failed = true;
                        break 'bucket;
                    }
                }
            }
            let mut disp: u32 = 0;
            loop {
                let mut ok = true;
                let mut placed: Vec<usize> = Vec::with_capacity(group.len());
                for &base in &offsets {
                    let slot = (base.wrapping_add(disp as u64) as usize) & table_mask;
                    if slots[slot] != 0 || placed.contains(&slot) {
                        ok = false;
                        break;
                    }
                    placed.push(slot);
                }
                if ok {
                    for (position, &ri) in group.iter().enumerate() {
                        let (_, h, cat) = rules[ri];
                        slots[placed[position]] = (fingerprint(h) << 2) | cat as u32;
                    }
                    disps[b] = disp as u16;
                    break;
                }
                disp += 1;
                if disp > MAX_DISP {
                    failed = true;
                    break 'bucket;
                }
            }
        }
        if !failed {
            placed_layout = Some((slots, disps, seed));
            break;
        }
    }
    let (slots, disps, slot_seed) = placed_layout
        .expect("no collision-free layout with 12-bit displacements found in 256 seeds");

    // Verify every rule resolves before writing the database.
    for (host, h, cat) in &rules {
        let bucket = (h & bucket_mask as u64) as usize;
        let slot = (h2(*h, slot_seed).wrapping_add(disps[bucket] as u64) as usize) & table_mask;
        let entry = slots[slot];
        assert_eq!(entry >> 2, fingerprint(*h), "fingerprint {host}");
        assert_eq!(entry & 3, *cat as u32, "category {host}");
    }

    let mut blob: Vec<u8> = Vec::with_capacity(64 * 1024 + slots.len() * 3);
    blob.extend_from_slice(MAGIC);
    for value in [
        VERSION,
        rules.len() as u32,
        exceptions.len() as u32,
        parsed.generic.len() as u32,
        parsed.site_rules as u32,
        parsed.unsupported as u32,
        TABLE_BITS,
        BUCKET_BITS,
        slot_seed,
    ] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    assert_eq!(blob.len(), 44);
    for entry in &slots {
        blob.extend_from_slice(&entry.to_le_bytes()[..3]);
    }
    // 12-bit displacements: odd buckets start four bits into a byte, so each
    // entry touches exactly two bytes.
    let mut packed_disps = vec![0u8; bucket_count * 12 / 8];
    for (index, &disp) in disps.iter().enumerate() {
        let bit = index * 12;
        let value = (disp as u16) << (bit % 8);
        packed_disps[bit / 8] |= value as u8;
        packed_disps[bit / 8 + 1] |= (value >> 8) as u8;
    }
    blob.extend_from_slice(&packed_disps);
    for hash in &exceptions {
        blob.extend_from_slice(&hash.to_le_bytes());
    }
    for selector in &parsed.generic {
        blob.extend_from_slice(selector.as_bytes());
        blob.push(b'\n');
    }
    for (host, selectors) in &parsed.site {
        blob.extend_from_slice(host.as_bytes());
        for selector in selectors {
            blob.push(b'\t');
            blob.extend_from_slice(selector.as_bytes());
        }
        blob.push(b'\n');
    }
    fs::write(out_dir.join("blocklist.bin"), &blob).expect("write blocklist.bin");

    // Emit the blob as a module so filter.rs can include it with one line.
    let bin_path = out_dir.join("blocklist.bin").display().to_string().replace('\\', "/");
    let module = format!(
        "pub(super) static BUNDLED_BLOB: &[u8] = include_bytes!(\"{}\");\n",
        bin_path.replace('"', "\\\"")
    );
    fs::write(out_dir.join("bundled_blob.rs"), module).expect("write bundled_blob.rs");
}
