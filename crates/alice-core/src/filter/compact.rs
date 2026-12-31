//! Read-only compact filter database generated at build time.
//!
//! Host rules live in a static hash-and-displace table of 26 bits per slot: a
//! 24-bit fingerprint (three bytes, zero means an empty slot) and a 2-bit
//! category packed four per byte. Bucket displacements are 12-bit, packed two
//! per three bytes. One seeded 64-bit hash per host gives the bucket, base slot
//! and fingerprint, so a lookup is one hash and two table reads, with no
//! allocation: the whole database is one `include_bytes!` slice. Site-scoped
//! cosmetic rules are stored once per host (`host<TAB>selector<TAB>...`),
//! generic selectors come first.

use super::Category;

include!(concat!(env!("OUT_DIR"), "/bundled_blob.rs"));

const HEADER_LEN: usize = 44;

const SEED_MUL: u64 = 0x9e37_79b9_7f4a_7c15;
const P1: u64 = 0xa076_1d64_78bd_642f;
const P2: u64 = 0xe703_7ed1_a0b4_28db;
const P3: u64 = 0x8ebc_6af0_9c88_c6e3;
const P4: u64 = 0x5899_65cc_7537_4cc3;
const P5: u64 = 0x1d8e_4e27_c47d_124f;

/// Fold the high and low halves of a 128-bit product into one word: one `mul`
/// on x86-64.
#[inline]
fn wymix(a: u64, b: u64) -> u64 {
    let product = (a as u128).wrapping_mul(b as u128);
    (product as u64) ^ ((product >> 64) as u64)
}

/// 64-bit host hash with the layout seed. Must stay bit-for-bit equal to the
/// builder's `hash_host` in `build.rs`. Bits 0..13 pick the bucket, bits
/// 14..30 the base slot and bits 31..54 the fingerprint.
#[inline]
fn hash_host(text: &str, seed: u32) -> u64 {
    let bytes = text.as_bytes();
    let mut h = wymix(
        (seed as u64).wrapping_mul(SEED_MUL) ^ P4,
        (bytes.len() as u64) ^ P5,
    );
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        h = wymix(h ^ word, P1);
    }
    let tail = chunks.remainder();
    if !tail.is_empty() {
        let mut buf = [0u8; 8];
        buf[..tail.len()].copy_from_slice(tail);
        h = wymix(h ^ u64::from_le_bytes(buf), P2);
    }
    wymix(h, P3)
}

/// 24-bit fingerprint from bits 31..54 of the host hash (zero never occurs).
#[inline]
fn fingerprint(h: u64) -> u32 {
    (((h >> 31) as u32) & 0x00FF_FFFF).max(1)
}

#[inline]
fn word(data: &[u8], offset: usize) -> u32 {
    // SAFETY: the blob is static, built by build.rs, and every caller passes an
    // offset inside the validated table region.
    unsafe { u32::from_le((data.as_ptr().add(offset) as *const u32).read_unaligned()) }
}

#[inline]
fn half(data: &[u8], offset: usize) -> u16 {
    // SAFETY: same invariant as `word`.
    unsafe { u16::from_le((data.as_ptr().add(offset) as *const u16).read_unaligned()) }
}

#[inline]
fn dword(data: &[u8], offset: usize) -> u64 {
    // SAFETY: same invariant as `word`.
    unsafe { u64::from_le((data.as_ptr().add(offset) as *const u64).read_unaligned()) }
}

#[inline]
fn byte(data: &[u8], offset: usize) -> u8 {
    // SAFETY: same invariant as `word`.
    unsafe { *data.as_ptr().add(offset) }
}

/// One 24-bit fingerprint, read as the low three bytes of a little-endian
/// word. The category array follows the fingerprints, so the 4-byte read stays
/// inside the blob even for the last slot.
#[inline]
fn entry(data: &[u8], offset: usize) -> u32 {
    // SAFETY: same invariant as `word`; `Compact::parse` checked the layout.
    unsafe {
        u32::from_le((data.as_ptr().add(offset) as *const u32).read_unaligned()) & 0x00FF_FFFF
    }
}

#[derive(Clone, Copy)]
pub(super) struct Compact {
    data: &'static [u8],
    rules: usize,
    exceptions: usize,
    pub(super) generic: usize,
    pub(super) site_rules: usize,
    pub(super) unsupported: usize,
    slots_offset: usize,
    cat_offset: usize,
    disps_offset: usize,
    exception_offset: usize,
    text_offset: usize,
    table_mask: usize,
    bucket_mask: usize,
    slot_seed: u32,
}

impl Compact {
    pub(super) fn parse(data: &'static [u8]) -> Self {
        assert!(data.len() >= HEADER_LEN, "filter blob too short");
        assert!(&data[..8] == b"ALICEBF4", "bad filter blob magic");
        assert_eq!(word(data, 8), 4, "unsupported filter blob version");
        let rules = word(data, 12) as usize;
        let exceptions = word(data, 16) as usize;
        let generic = word(data, 20) as usize;
        let site_rules = word(data, 24) as usize;
        let unsupported = word(data, 28) as usize;
        let table_bits = word(data, 32) as u32;
        let bucket_bits = word(data, 36) as u32;
        let slot_seed = word(data, 40);
        assert!(
            (8..=24).contains(&table_bits) && (4..=20).contains(&bucket_bits),
            "filter blob geometry out of range"
        );
        let table_size = 1usize << table_bits;
        let bucket_count = 1usize << bucket_bits;
        let slots_offset = HEADER_LEN;
        let cat_offset = slots_offset + table_size * 3;
        let disps_offset = cat_offset + table_size / 4;
        let exception_offset = disps_offset + bucket_count * 12 / 8;
        let text_offset = exception_offset + exceptions * 8;
        assert!(text_offset <= data.len(), "filter blob truncated");
        Compact {
            data,
            rules,
            exceptions,
            generic,
            site_rules,
            unsupported,
            slots_offset,
            cat_offset,
            disps_offset,
            exception_offset,
            text_offset,
            table_mask: table_size - 1,
            bucket_mask: bucket_count - 1,
            slot_seed,
        }
    }

    pub(super) fn host_rules(&self) -> usize {
        self.rules
    }

    pub(super) fn exception_rules(&self) -> usize {
        self.exceptions
    }

    pub(super) fn cosmetic_text(&self) -> &'static str {
        std::str::from_utf8(&self.data[self.text_offset..]).expect("filter blob text is UTF-8")
    }

    #[inline]
    pub(super) fn is_exception(&self, host: &str) -> bool {
        if self.exceptions == 0 {
            return false;
        }
        let target = hash_host(host, self.slot_seed);
        let mut low = 0usize;
        let mut high = self.exceptions;
        while low < high {
            let mid = (low + high) / 2;
            let value = dword(self.data, self.exception_offset + mid * 8);
            if value < target {
                low = mid + 1;
            } else if value > target {
                high = mid;
            } else {
                return true;
            }
        }
        false
    }

    /// One 12-bit displacement: odd buckets start four bits into a byte.
    #[inline]
    fn displacement(&self, bucket: usize) -> usize {
        let bit = bucket * 12;
        // SAFETY: same invariant as `word`; the displacement section always
        // has a full 16-bit window at every bucket's bit offset.
        let raw = half(self.data, self.disps_offset + (bit >> 3));
        ((raw >> (bit & 7)) & 0x0FFF) as usize
    }

    #[inline]
    fn slot_category(&self, h: u64) -> Option<Category> {
        let bucket = (h as usize) & self.bucket_mask;
        let base = ((h >> 14) as usize) & self.table_mask;
        let slot = (base + self.displacement(bucket)) & self.table_mask;
        if entry(self.data, self.slots_offset + slot * 3) != fingerprint(h) {
            return None;
        }
        let category = (byte(self.data, self.cat_offset + (slot >> 2)) >> ((slot & 3) * 2)) & 3;
        match category {
            0 => Some(Category::Ads),
            1 => Some(Category::Trackers),
            2 => Some(Category::Telemetry),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn category(&self, host: &str) -> Option<Category> {
        self.slot_category(hash_host(host, self.slot_seed))
    }

    /// Static lookup used when no dynamic rules exist. Rule hosts always have
    /// at least two labels, so the bare top-level label is never probed.
    #[inline]
    pub(super) fn lookup_static(&self, host: &str) -> Option<Category> {
        if self.exceptions != 0 && super::walk(host, |candidate| self.is_exception(candidate)) {
            return None;
        }
        let mut candidate = host;
        while candidate.contains('.') {
            if let Some(category) = self.category(candidate) {
                return Some(category);
            }
            match candidate.find('.') {
                Some(index) => candidate = &candidate[index + 1..],
                None => break,
            }
        }
        None
    }
}
