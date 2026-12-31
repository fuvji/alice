//! Read-only compact filter database generated at build time.
//!
//! Host rules live in a static hash-and-displace table of 24-bit entries: a
//! 22-bit fingerprint and the category in the low two bits. Bucket
//! displacements are 12-bit, packed two per three bytes. A lookup is two
//! table reads and no allocation: the whole database is one `include_bytes!`
//! slice. Site-scoped cosmetic rules are stored once per host
//! (`host<TAB>selector<TAB>...`), generic selectors come first.

use super::Category;

include!(concat!(env!("OUT_DIR"), "/bundled_blob.rs"));

const HEADER_LEN: usize = 44;
const H2_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

#[inline]
fn mix64(mut z: u64) -> u64 {
    z ^= z >> 33;
    z = z.wrapping_mul(0xff51_afd7_ed55_8ccd);
    z ^= z >> 33;
    z = z.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    z ^ (z >> 33)
}

#[inline]
fn hash_host(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in text.as_bytes() {
        h ^= byte as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    mix64(h)
}

#[inline]
fn h2(h: u64, seed: u32) -> u64 {
    mix64(h ^ H2_SEED ^ (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

#[inline]
fn fingerprint(h: u64) -> u32 {
    let fp = (h >> 42) as u32;
    if fp == 0 {
        1
    } else {
        fp
    }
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

/// One 24-bit slot entry, read as the low three bytes of a little-endian
/// word. The displacement array follows the slots, so the 4-byte read stays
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
        assert!(&data[..8] == b"ALICEBF3", "bad filter blob magic");
        assert_eq!(word(data, 8), 3, "unsupported filter blob version");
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
        let disps_offset = slots_offset + table_size * 3;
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
        let target = hash_host(host);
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
    fn displacement(&self, bucket: usize) -> u64 {
        let bit = bucket * 12;
        // SAFETY: same invariant as `word`; the displacement section always
        // has a full 16-bit window at every bucket's bit offset.
        let raw = half(self.data, self.disps_offset + (bit >> 3));
        ((raw >> (bit & 7)) & 0x0FFF) as u64
    }

    #[inline]
    fn slot_category(&self, h: u64) -> Option<Category> {
        let bucket = (h as usize) & self.bucket_mask;
        let disp = self.displacement(bucket);
        let slot = (h2(h, self.slot_seed).wrapping_add(disp) as usize) & self.table_mask;
        let slot_entry = entry(self.data, self.slots_offset + slot * 3);
        if slot_entry == 0 || slot_entry >> 2 != fingerprint(h) {
            return None;
        }
        match slot_entry & 3 {
            0 => Some(Category::Ads),
            1 => Some(Category::Trackers),
            2 => Some(Category::Telemetry),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn category(&self, host: &str) -> Option<Category> {
        self.slot_category(hash_host(host))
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
