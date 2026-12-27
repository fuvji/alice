//! Set an image from the page menu as the desktop wallpaper.
//!
//! The image worker hands over the fetched bytes; GDI+ decodes PNG, JPEG,
//! GIF, BMP or TIFF and the result is written as a 24-bit bottom-up BMP under
//! the app data folder. The window thread then asks Windows to show that file.
//! The BMP step keeps one known-good format for the shell and flattens alpha
//! to black, so transparent PNG art becomes a clean dark wallpaper.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;

/// Serializes wallpaper writes: two quick clicks must not interleave on the
/// same scratch and output files.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// File name under the app data folder. Windows stores this path with the
/// wallpaper, so it stays after the action and is replaced on the next one.
pub(super) const WALLPAPER_FILE: &str = "wallpaper.bmp";

/// Build a 24-bit uncompressed BMP file from bottom-up DIB pixels (each row
/// padded to a 4-byte boundary). `None` when the size or pixel buffer is not
/// a valid image.
pub(super) fn build_bmp(width: u32, height: u32, pixels: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return None;
    }
    let stride = ((width as usize * 3) + 3) & !3;
    let image_bytes = stride.checked_mul(height as usize)?;
    if pixels.len() < image_bytes {
        return None;
    }
    let file_size = 54usize.checked_add(image_bytes)?;
    if file_size > u32::MAX as usize {
        return None;
    }
    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
    bmp.extend_from_slice(&[0, 0, 0, 0]);
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(width as i32).to_le_bytes());
    bmp.extend_from_slice(&(height as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&(image_bytes as u32).to_le_bytes());
    bmp.extend_from_slice(&2835i32.to_le_bytes());
    bmp.extend_from_slice(&2835i32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&pixels[..image_bytes]);
    Some(bmp)
}

/// Decode `image` bytes and write `dir/wallpaper.bmp`. Returns the pixel size
/// and the BMP path. A format GDI+ cannot decode (WebP, AVIF, SVG) or a file
/// that is not an image is an error string for the log.
pub(super) fn prepare(image: &[u8], dir: &Path) -> Result<(u32, u32, PathBuf), String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    fs::create_dir_all(dir).map_err(|error| format!("could not create the app folder: {error}"))?;
    let source = dir.join("wallpaper.src");
    let target = dir.join(WALLPAPER_FILE);
    fs::write(&source, image).map_err(|error| format!("could not write the image: {error}"))?;
    let decoded = unsafe { icons::decode_image_dib(&source) };
    let _ = fs::remove_file(&source);
    let (width, height, pixels) = decoded?;
    let bmp = build_bmp(width, height, &pixels)
        .ok_or_else(|| "image could not be converted".to_string())?;
    fs::write(&target, bmp).map_err(|error| format!("could not write the wallpaper: {error}"))?;
    Ok((width, height, target))
}

/// Ask Windows to show `path` as the desktop wallpaper and keep the choice in
/// the user's profile. Returns false when Windows refuses the file.
pub(super) fn set_desktop_wallpaper(path: &Path) -> bool {
    let wide_path = wide(&path.to_string_lossy());
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide_path.as_ptr() as *mut c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bmp_header_describes_a_24_bit_bottom_up_image() {
        // 3 x 2 pixels: stride is 12 bytes (3 bytes per pixel padded to 4).
        let pixels = [1u8, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0, 10, 11, 12, 0, 13, 14, 15, 0, 16, 17, 18, 0];
        let bmp = build_bmp(3, 2, &pixels).unwrap();
        assert_eq!(bmp.len(), 54 + 24);
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32::from_le_bytes([bmp[2], bmp[3], bmp[4], bmp[5]]) as usize, 78);
        assert_eq!(u32::from_le_bytes([bmp[10], bmp[11], bmp[12], bmp[13]]), 54);
        assert_eq!(u32::from_le_bytes([bmp[14], bmp[15], bmp[16], bmp[17]]), 40);
        assert_eq!(i32::from_le_bytes([bmp[18], bmp[19], bmp[20], bmp[21]]), 3);
        assert_eq!(i32::from_le_bytes([bmp[22], bmp[23], bmp[24], bmp[25]]), 2);
        assert_eq!(u16::from_le_bytes([bmp[26], bmp[27]]), 1);
        assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 24);
        assert_eq!(u32::from_le_bytes([bmp[30], bmp[31], bmp[32], bmp[33]]), 0);
        assert_eq!(u32::from_le_bytes([bmp[34], bmp[35], bmp[36], bmp[37]]), 24);
        assert_eq!(&bmp[54..], &pixels[..]);
    }

    #[test]
    fn bmp_builder_rejects_bad_sizes() {
        assert!(build_bmp(0, 1, &[]).is_none());
        assert!(build_bmp(2, 2, &[0; 15]).is_none());
        // 2 px width: stride is 8, so 2 rows need 16 bytes.
        assert!(build_bmp(2, 2, &[0; 16]).is_some());
        assert!(build_bmp(2, 2, &[0; 15]).is_none());
    }

    #[test]
    fn prepare_rejects_data_that_is_not_an_image() {
        let dir = std::env::temp_dir().join(format!("alice-wallpaper-test-{}", std::process::id()));
        let result = prepare(b"not an image at all", &dir);
        assert!(result.is_err());
        assert!(!dir.join(WALLPAPER_FILE).exists());
        assert!(!dir.join("wallpaper.src").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
