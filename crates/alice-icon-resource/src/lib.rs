//! Build-time Windows icon resource object writer for Alice's executables.
//!
//! The GNU Windows Rust toolchain (the one used on the development machine)
//! ships `dlltool`, `ld` and `gcc` but no `windres`, and a clean Windows
//! machine has no Windows SDK `rc.exe`. So this writes the small COFF object
//! directly: one `.rsrc` section with an `RT_ICON` entry per ICO frame, one
//! `RT_GROUP_ICON` entry (ID 1, en-US) and an `ADDR32NB` relocation for every
//! resource data RVA. GNU `ld`/`rust-lld` and MSVC `link.exe` both accept it.
//!
//! `crates/alice-app/build.rs` and `crates/alice-shell/build.rs` call
//! [`embed_icon`] so `Alice.exe` and `alice-cli.exe` carry the icon inside the
//! executable: Explorer, the Start menu, Task Manager, Alt+Tab and the
//! uninstaller read it from the file itself, not only from the loose
//! `alice.ico`. Only `std` is used.

use std::path::Path;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const LANG_EN_US: u32 = 0x0409;
const RSRC_NAME: &[u8; 8] = b".rsrc\0\0\0";
const MACHINE_AMD64: u16 = 0x8664;
// IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ | IMAGE_SCN_ALIGN_4BYTES
const RSRC_CHARACTERISTICS: u32 = 0x4030_0040;
const REL_AMD64_ADDR32NB: u16 = 3;
const DIR_HEADER_LEN: usize = 16;
const DIR_ENTRY_LEN: usize = 8;
const DATA_ENTRY_LEN: usize = 16;
/// Third-level directory for one resource name ID: header plus one language
/// entry (16 + 8 = 24 bytes).
const NAME_DIR_LEN: usize = DIR_HEADER_LEN + DIR_ENTRY_LEN;

/// Bytes of a resource directory with `entries` ID entries.
fn dir_len(entries: usize) -> usize {
    DIR_HEADER_LEN + entries * DIR_ENTRY_LEN
}

struct Frame<'a> {
    width: u8,
    height: u8,
    colors: u8,
    reserved: u8,
    planes: u16,
    bits: u16,
    data: &'a [u8],
}

/// Write the icon resource object for `icon` to `out`.
fn write_icon_object(icon: &Path, out: &Path) -> Result<(), String> {
    let ico = std::fs::read(icon).map_err(|e| format!("read {}: {e}", icon.display()))?;
    let object = icon_object(&ico)?;
    std::fs::write(out, object).map_err(|e| format!("write {}: {e}", out.display()))
}

/// Build-script helper: on x86_64 Windows write the icon object to `out_dir`
/// and link it into every binary target; elsewhere do nothing.
pub fn embed_icon(icon: &Path, out_dir: &Path) {
    println!("cargo:rerun-if-changed={}", icon.display());
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if target_os != "windows" || target_arch != "x86_64" {
        return;
    }
    let object = out_dir.join("alice-icon.rsrc.o");
    if let Err(error) = write_icon_object(icon, &object) {
        panic!("could not build the Alice icon resource: {error}");
    }
    println!("cargo:rustc-link-arg-bins={}", object.display());
}

/// Build-script helper for a workspace crate under `crates/`: finds the
/// workspace root, writes `runtime/alice.ico` into `OUT_DIR` and links it into
/// every binary target. Does nothing on other targets.
pub fn embed_icon_for_manifest(manifest_dir: &Path) {
    let root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crate manifest lives under crates/");
    let icon = root.join("runtime").join("alice.ico");
    let out_dir = std::path::PathBuf::from(
        std::env::var("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"),
    );
    embed_icon(&icon, &out_dir);
}

fn parse_ico(ico: &[u8]) -> Result<Vec<Frame<'_>>, String> {
    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let dword =
        |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    if ico.len() < 6 || word(0) != 0 || word(2) != 1 {
        return Err("not an ICO file".into());
    }
    let count = word(4) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return Err("ICO directory is cut short".into());
    }
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        let size = dword(e + 8);
        let offset = dword(e + 12);
        let end = offset.checked_add(size).ok_or("ICO frame size overflows")?;
        let data = ico
            .get(offset..end)
            .ok_or("ICO frame lies outside the file")?;
        if data.is_empty() {
            return Err("ICO frame is empty".into());
        }
        let planes = word(e + 4);
        let bits = word(e + 6);
        frames.push(Frame {
            width: ico[e],
            height: ico[e + 1],
            colors: ico[e + 2],
            reserved: ico[e + 3],
            planes: if planes == 0 { 1 } else { planes },
            bits: if bits == 0 { 32 } else { bits },
            data,
        });
    }
    Ok(frames)
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn put_u16(out: &mut [u8], at: usize, value: u16) {
    out[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut [u8], at: usize, value: u32) {
    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn dir_header(out: &mut [u8], at: usize, ids: u32) {
    put_u16(out, at + 12, 0);
    put_u16(out, at + 14, ids as u16);
}

fn dir_entry(out: &mut [u8], at: usize, id: u32, target: u32, is_dir: bool) {
    put_u32(out, at, id);
    put_u32(
        out,
        at + 4,
        if is_dir { 0x8000_0000 | target } else { target },
    );
}

fn icon_object(ico: &[u8]) -> Result<Vec<u8>, String> {
    let frames = parse_ico(ico)?;
    let count = frames.len();

    // Directory tree inside .rsrc: root -> type -> name -> language -> data
    // entry. Only IDs are used, so every directory holds one entry per child.
    let root = 0usize;
    let type_icon = root + dir_len(2);
    let icon_names = type_icon + dir_len(count);
    let type_group = icon_names + count * NAME_DIR_LEN;
    let group_name = type_group + dir_len(1);
    let data_entries = group_name + NAME_DIR_LEN;
    let mut cursor = align4(data_entries + (count + 1) * DATA_ENTRY_LEN);
    let mut icon_data = Vec::with_capacity(count);
    for frame in &frames {
        cursor = align4(cursor);
        icon_data.push(cursor);
        cursor += frame.data.len();
    }
    let group_data = align4(cursor);
    let group_len = 6 + count * 14;
    let section_len = align4(group_data + group_len);
    let mut rsrc = vec![0u8; section_len];

    // Root: RT_ICON (3) then RT_GROUP_ICON (14), ascending as Windows expects.
    dir_header(&mut rsrc, root, 2);
    dir_entry(&mut rsrc, root + 16, RT_ICON, type_icon as u32, true);
    dir_entry(&mut rsrc, root + 24, RT_GROUP_ICON, type_group as u32, true);

    // RT_ICON: one name directory per frame, IDs 1..N.
    dir_header(&mut rsrc, type_icon, count as u32);
    for i in 0..count {
        dir_entry(
            &mut rsrc,
            type_icon + 16 + i * 8,
            (i + 1) as u32,
            (icon_names + i * NAME_DIR_LEN) as u32,
            true,
        );
        let name = icon_names + i * NAME_DIR_LEN;
        dir_header(&mut rsrc, name, 1);
        dir_entry(
            &mut rsrc,
            name + DIR_HEADER_LEN,
            LANG_EN_US,
            (data_entries + i * DATA_ENTRY_LEN) as u32,
            false,
        );
    }

    // RT_GROUP_ICON: ID 1 holds the group header that names the frames.
    dir_header(&mut rsrc, type_group, 1);
    dir_entry(&mut rsrc, type_group + 16, 1, group_name as u32, true);
    dir_header(&mut rsrc, group_name, 1);
    dir_entry(
        &mut rsrc,
        group_name + DIR_HEADER_LEN,
        LANG_EN_US,
        (data_entries + count * DATA_ENTRY_LEN) as u32,
        false,
    );

    // Resource data entries. OffsetToData is a section-relative offset here
    // and becomes an RVA through the ADDR32NB relocation below.
    for i in 0..count {
        let at = data_entries + i * DATA_ENTRY_LEN;
        put_u32(&mut rsrc, at, icon_data[i] as u32);
        put_u32(&mut rsrc, at + 4, frames[i].data.len() as u32);
        rsrc[icon_data[i]..icon_data[i] + frames[i].data.len()].copy_from_slice(frames[i].data);
    }
    let group_entry = data_entries + count * DATA_ENTRY_LEN;
    put_u32(&mut rsrc, group_entry, group_data as u32);
    put_u32(&mut rsrc, group_entry + 4, group_len as u32);
    put_u16(&mut rsrc, group_data, 0);
    put_u16(&mut rsrc, group_data + 2, 1);
    put_u16(&mut rsrc, group_data + 4, count as u16);
    for (i, frame) in frames.iter().enumerate() {
        let at = group_data + 6 + i * 14;
        rsrc[at] = frame.width;
        rsrc[at + 1] = frame.height;
        rsrc[at + 2] = frame.colors;
        rsrc[at + 3] = frame.reserved;
        put_u16(&mut rsrc, at + 4, frame.planes);
        put_u16(&mut rsrc, at + 6, frame.bits);
        put_u32(&mut rsrc, at + 8, frame.data.len() as u32);
        put_u16(&mut rsrc, at + 12, (i + 1) as u16);
    }

    // COFF wrapper: file header, one section header, raw data, relocations,
    // one section symbol and an empty string table.
    let reloc_count = count + 1;
    let header_len = 20 + 40;
    let reloc_at = header_len + section_len;
    let symbol_at = reloc_at + reloc_count * 10;
    let file_len = symbol_at + 18 + 4;
    let mut object = vec![0u8; file_len];

    // IMAGE_FILE_HEADER
    put_u16(&mut object, 0, MACHINE_AMD64);
    put_u16(&mut object, 2, 1);
    put_u32(&mut object, 8, symbol_at as u32);
    put_u32(&mut object, 12, 1);

    // IMAGE_SECTION_HEADER
    object[20..28].copy_from_slice(RSRC_NAME);
    put_u32(&mut object, 36, section_len as u32);
    put_u32(&mut object, 40, header_len as u32);
    put_u32(&mut object, 44, reloc_at as u32);
    put_u16(&mut object, 52, reloc_count as u16);
    put_u32(&mut object, 56, RSRC_CHARACTERISTICS);
    object[header_len..header_len + section_len].copy_from_slice(&rsrc);

    // One ADDR32NB relocation per data entry, against the .rsrc section
    // symbol (index 0). The addend is the section-relative data offset that
    // the data entry already holds.
    for i in 0..reloc_count {
        let at = reloc_at + i * 10;
        put_u32(&mut object, at, (data_entries + i * DATA_ENTRY_LEN) as u32);
        put_u32(&mut object, at + 4, 0);
        put_u16(&mut object, at + 8, REL_AMD64_ADDR32NB);
    }

    // COFF symbol: .rsrc, value 0, section 1, static.
    object[symbol_at..symbol_at + 8].copy_from_slice(RSRC_NAME);
    put_u16(&mut object, symbol_at + 12, 1);
    object[symbol_at + 16] = 3;
    Ok(object)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ico() -> Vec<u8> {
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
        let frames: [&[u8]; 2] = [&[0x11, 0x22, 0x33, 0x44], &[0xAA; 12]];
        let mut offset = 6 + 2 * 16;
        for (i, frame) in frames.iter().enumerate() {
            ico.extend_from_slice(&[16 + i as u8, 16 + i as u8, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            ico.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += frame.len();
        }
        for frame in frames {
            ico.extend_from_slice(frame);
        }
        ico
    }

    #[test]
    fn object_has_one_rsrc_section_with_icon_group_and_relocations() {
        let object = icon_object(&sample_ico()).expect("valid ICO");
        assert_eq!(u16::from_le_bytes([object[0], object[1]]), MACHINE_AMD64);
        assert_eq!(u16::from_le_bytes([object[2], object[3]]), 1);
        assert_eq!(&object[20..28], RSRC_NAME);
        let reloc_at = u32::from_le_bytes(object[44..48].try_into().unwrap()) as usize;
        let reloc_count = u16::from_le_bytes([object[52], object[53]]) as usize;
        assert_eq!(reloc_count, 3);
        for i in 0..reloc_count {
            let at = reloc_at + i * 10;
            let kind = u16::from_le_bytes([object[at + 8], object[at + 9]]);
            assert_eq!(kind, REL_AMD64_ADDR32NB);
        }
        let raw_at = u32::from_le_bytes(object[40..44].try_into().unwrap()) as usize;
        let raw_len = u32::from_le_bytes(object[36..40].try_into().unwrap()) as usize;
        let rsrc = &object[raw_at..raw_at + raw_len];
        // Root directory: two ID entries, RT_ICON and RT_GROUP_ICON.
        assert_eq!(u16::from_le_bytes([rsrc[14], rsrc[15]]), 2);
        assert_eq!(
            u32::from_le_bytes(rsrc[16..20].try_into().unwrap()),
            RT_ICON
        );
        assert_eq!(
            u32::from_le_bytes(rsrc[24..28].try_into().unwrap()),
            RT_GROUP_ICON
        );
        // The group header names two 16/17 px 32-bit frames as IDs 1 and 2.
        let last = reloc_count - 1;
        let at = reloc_at + last * 10;
        let entry_off = u32::from_le_bytes(object[at..at + 4].try_into().unwrap()) as usize;
        let group_off =
            u32::from_le_bytes(rsrc[entry_off..entry_off + 4].try_into().unwrap()) as usize;
        assert_eq!(
            u16::from_le_bytes([rsrc[group_off + 4], rsrc[group_off + 5]]),
            2
        );
        assert_eq!(rsrc[group_off + 6], 16);
        assert_eq!(rsrc[group_off + 7], 16);
        // Second entry: 17 px frame, member ID 2.
        assert_eq!(rsrc[group_off + 20], 17);
        assert_eq!(rsrc[group_off + 21], 17);
        assert_eq!(
            u16::from_le_bytes([rsrc[group_off + 32], rsrc[group_off + 33]]),
            2
        );
    }

    fn dir_entries(rsrc: &[u8], dir: usize) -> Vec<(u32, usize, bool)> {
        let ids = u16::from_le_bytes([rsrc[dir + 12], rsrc[dir + 13]]) as usize;
        let names = u16::from_le_bytes([rsrc[dir + 14], rsrc[dir + 15]]) as usize;
        (0..ids + names)
            .map(|i| {
                let at = dir + DIR_HEADER_LEN + i * DIR_ENTRY_LEN;
                let id = u32::from_le_bytes(rsrc[at..at + 4].try_into().unwrap());
                let off = u32::from_le_bytes(rsrc[at + 4..at + 8].try_into().unwrap());
                (id, (off & 0x7fff_ffff) as usize, off & 0x8000_0000 != 0)
            })
            .collect()
    }

    fn data_entry(rsrc: &[u8], entry: usize) -> (usize, usize, usize) {
        let data = u32::from_le_bytes(rsrc[entry..entry + 4].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(rsrc[entry + 4..entry + 8].try_into().unwrap()) as usize;
        (entry, data, len)
    }

    #[test]
    fn resource_tree_uses_en_us_and_stores_the_frame_bytes() {
        let object = icon_object(&sample_ico()).expect("valid ICO");
        let raw_at = u32::from_le_bytes(object[40..44].try_into().unwrap()) as usize;
        let raw_len = u32::from_le_bytes(object[36..40].try_into().unwrap()) as usize;
        let rsrc = &object[raw_at..raw_at + raw_len];
        let reloc_at = u32::from_le_bytes(object[44..48].try_into().unwrap()) as usize;
        let reloc_count = u16::from_le_bytes([object[52], object[53]]) as usize;
        let reloc_offsets: Vec<usize> = (0..reloc_count)
            .map(|i| {
                let at = reloc_at + i * 10;
                u32::from_le_bytes(object[at..at + 4].try_into().unwrap()) as usize
            })
            .collect();
        let root = dir_entries(rsrc, 0);
        assert_eq!(root.len(), 2);
        assert_eq!((root[0].0, root[0].2), (RT_ICON, true));
        assert_eq!((root[1].0, root[1].2), (RT_GROUP_ICON, true));
        let frames: [&[u8]; 2] = [&[0x11, 0x22, 0x33, 0x44], &[0xAA; 12]];
        let icon_dirs = dir_entries(rsrc, root[0].1);
        assert_eq!(icon_dirs.len(), frames.len());
        for (i, dir) in icon_dirs.iter().enumerate() {
            assert_eq!((dir.0, dir.2), ((i + 1) as u32, true));
            let langs = dir_entries(rsrc, dir.1);
            assert_eq!(langs.len(), 1);
            assert_eq!((langs[0].0, langs[0].2), (LANG_EN_US, false));
            let (entry_at, data, len) = data_entry(rsrc, langs[0].1);
            assert!(reloc_offsets.contains(&entry_at));
            assert_eq!(len, frames[i].len());
            assert_eq!(&rsrc[data..data + len], frames[i]);
        }
        let group_dirs = dir_entries(rsrc, root[1].1);
        assert_eq!(group_dirs.len(), 1);
        assert_eq!((group_dirs[0].0, group_dirs[0].2), (1, true));
        let group_langs = dir_entries(rsrc, group_dirs[0].1);
        assert_eq!(group_langs.len(), 1);
        assert_eq!((group_langs[0].0, group_langs[0].2), (LANG_EN_US, false));
        let (entry_at, data, len) = data_entry(rsrc, group_langs[0].1);
        assert!(reloc_offsets.contains(&entry_at));
        assert_eq!(len, 6 + frames.len() * 14);
        assert_eq!(&rsrc[data..data + 6], &[0, 0, 1, 0, 2, 0]);
    }

    #[test]
    fn rejects_broken_icons() {
        assert!(parse_ico(&[]).is_err());
        assert!(parse_ico(&[0, 0, 1, 0, 1, 0]).is_err());
        let mut ico = sample_ico();
        ico.truncate(30);
        assert!(parse_ico(&ico).is_err());
    }
}
