//! Which files are pictures the editor shows instead of text, and what their headers say of them.
//!
//! The size of a picture is read from the first bytes of its file, so a preview does not decode the
//! picture a second time. Nothing here reads more than the header.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// What the header of a picture says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageHeader {
    /// What the picture is stored as, as a person calls it: `PNG`, `JPEG`.
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
}

/// The extensions of the pictures that are shown, lower case. Each is one the framework decodes.
pub const IMAGE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "ico", "tif", "tiff",
];

/// Whether `path` is a picture that is shown and not edited, by its extension: not an SVG, which is text.
pub fn is_image(path: &Path) -> bool {
    has_extension(path, &IMAGE_EXTENSIONS)
}

/// Whether `path` is an SVG file, by its extension. It is text, and is edited, with its picture beside it.
pub fn is_svg(path: &Path) -> bool {
    has_extension(path, &["svg"])
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// The most segments of a JPEG that are looked through for its frame, so that a file made of nothing but segments ends the search.
const MOST_JPEG_SEGMENTS: usize = 1024;

/// Reads what the header of the picture in `reader` says of it, or `None` for a format that is not known, a file that is cut short, or
/// one that cannot be read. `reader` is read from its start, and no more than the header is read.
pub fn header_of(reader: &mut (impl Read + Seek)) -> Option<ImageHeader> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut start = [0u8; 30];
    let read = read_up_to(reader, &mut start).ok()?;
    let start = &start[..read];
    let (format, width, height) = if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        // The first chunk is always the header: length, `IHDR`, then the width and the height.
        let size = start.get(16..24)?;
        ("PNG", be32(&size[..4]), be32(&size[4..]))
    } else if start.starts_with(b"GIF87a") || start.starts_with(b"GIF89a") {
        let size = start.get(6..10)?;
        ("GIF", le16(&size[..2]), le16(&size[2..]))
    } else if start.starts_with(b"BM") {
        // The height is negative where the rows are stored from the top.
        let size = start.get(18..26)?;
        let height = i32::from_le_bytes(size[4..].try_into().ok()?);
        let width = i32::from_le_bytes(size[..4].try_into().ok()?);
        ("BMP", width.unsigned_abs(), height.unsigned_abs())
    } else if start.starts_with(&[0, 0, 1, 0]) && start.get(4..6).is_some_and(|n| n != [0, 0]) {
        // The first image of the icon: a byte for each side, where 0 stands for 256.
        let size = start.get(6..8)?;
        let side = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
        ("ICO", side(size[0]), side(size[1]))
    } else if start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP") {
        let (width, height) = webp_size(start)?;
        ("WebP", width, height)
    } else if start.starts_with(&[0xff, 0xd8]) {
        let (width, height) = jpeg_size(reader)?;
        ("JPEG", width, height)
    } else {
        return None;
    };
    (width > 0 && height > 0).then_some(ImageHeader {
        format,
        width,
        height,
    })
}

/// Reads the header of the picture at `path`, or `None` where it cannot be read or is not known.
pub fn header_at(path: &Path) -> Option<ImageHeader> {
    header_of(&mut std::fs::File::open(path).ok()?)
}

/// The size of a WebP from the first chunk after `RIFF`, which says how the picture is stored.
fn webp_size(start: &[u8]) -> Option<(u32, u32)> {
    let body = start.get(20..)?;
    match start.get(12..16)? {
        // 14 bits for each side, after the frame tag and the start code.
        b"VP8 " => {
            let size = body.get(6..10)?;
            Some((
                u32::from(le16(&size[..2]) as u16 & 0x3fff),
                u32::from(le16(&size[2..]) as u16 & 0x3fff),
            ))
        }
        // A signature byte, then the sides less one in 14 bits each.
        b"VP8L" => {
            let bits = u32::from_le_bytes(body.get(1..5)?.try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        // Flags, then the sides less one in 24 bits each.
        b"VP8X" => {
            let size = body.get(4..10)?;
            let side = |bytes: &[u8]| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) + 1;
            Some((side(&size[..3]), side(&size[3..])))
        }
        _ => None,
    }
}

/// The size of a JPEG, from its frame: the segments before it are skipped by their lengths and not read.
fn jpeg_size(reader: &mut (impl Read + Seek)) -> Option<(u32, u32)> {
    reader.seek(SeekFrom::Start(2)).ok()?;
    for _ in 0..MOST_JPEG_SEGMENTS {
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte).ok()?;
        if byte[0] != 0xff {
            return None;
        }
        // Any number of 0xff may pad before a marker.
        let marker = loop {
            reader.read_exact(&mut byte).ok()?;
            if byte[0] != 0xff {
                break byte[0];
            }
        };
        match marker {
            // Markers that have no length: the restarts and the temporary one.
            0x01 | 0xd0..=0xd8 => continue,
            // The end of the picture, or the start of its data: no frame came before.
            0xd9 | 0xda => return None,
            _ => {}
        }
        let mut length = [0u8; 2];
        reader.read_exact(&mut length).ok()?;
        let length = i64::from(u16::from_be_bytes(length));
        // The frames: baseline, progressive, lossless and the others, but not the table of Huffman codes (c4),
        // the extension (c8) and the arithmetic conditioning (cc), which sit in the same range.
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let mut frame = [0u8; 5];
            reader.read_exact(&mut frame).ok()?;
            let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
            let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
            return Some((width, height));
        }
        if length < 2 {
            return None;
        }
        reader
            .seek(SeekFrom::Current(length - 2))
            .ok()?;
    }
    None
}

/// Fills `buffer` as far as `reader` goes, and says how many bytes that was.
fn read_up_to(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(
        bytes[..4]
            .try_into()
            .expect("four bytes were given"),
    )
}

fn le16(bytes: &[u8]) -> u32 {
    u32::from(u16::from_le_bytes(
        bytes[..2]
            .try_into()
            .expect("two bytes were given"),
    ))
}

/// A size in bytes as a person reads it: `512 B`, `1.5 KB`, `3.0 MB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn header(bytes: &[u8]) -> Option<ImageHeader> {
        header_of(&mut Cursor::new(bytes.to_vec()))
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes
    }

    #[test]
    fn extensions_say_which_files_are_pictures_whatever_their_case() {
        for name in [
            "a.png",
            "a.PNG",
            "dir.d/a.JpG",
            "a.jpeg",
            "a.gif",
            "a.webp",
            "a.bmp",
            "a.ico",
            "a.tiff",
        ] {
            assert!(is_image(Path::new(name)), "{name}");
        }
        for name in ["a.svg", "a.rs", "png", "a", ".png.txt", "a.pngx", ""] {
            assert!(!is_image(Path::new(name)), "{name}");
        }
        assert!(is_svg(Path::new("logo.svg")) && is_svg(Path::new("logo.SVG")));
        assert!(!is_svg(Path::new("logo.png")) && !is_svg(Path::new("svg")));
    }

    #[test]
    fn a_png_says_its_size_in_the_first_chunk() {
        assert_eq!(
            header(&png(640, 480)),
            Some(ImageHeader {
                format: "PNG",
                width: 640,
                height: 480
            })
        );
    }

    #[test]
    fn a_gif_says_its_size_little_endian_after_the_signature() {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend(300u16.to_le_bytes());
        bytes.extend(200u16.to_le_bytes());
        assert_eq!(
            header(&bytes),
            Some(ImageHeader {
                format: "GIF",
                width: 300,
                height: 200
            })
        );
    }

    #[test]
    fn a_bmp_that_is_stored_top_down_has_a_negative_height_which_is_its_height() {
        let mut bytes = b"BM".to_vec();
        bytes.extend([0; 16]);
        bytes.extend(32i32.to_le_bytes());
        bytes.extend((-16i32).to_le_bytes());
        assert_eq!(
            header(&bytes),
            Some(ImageHeader {
                format: "BMP",
                width: 32,
                height: 16
            })
        );
    }

    #[test]
    fn an_ico_says_the_size_of_its_first_image_and_a_zero_means_256() {
        let bytes = [0, 0, 1, 0, 1, 0, 0, 48, 0, 0];
        assert_eq!(
            header(&bytes),
            Some(ImageHeader {
                format: "ICO",
                width: 256,
                height: 48
            })
        );
    }

    #[test]
    fn a_jpeg_says_its_size_in_its_frame_after_the_segments_before_it_are_skipped() {
        let mut bytes = vec![0xff, 0xd8];
        // An APP1 segment of 10 bytes (its length counts itself) that is not the frame.
        bytes.extend([0xff, 0xe1, 0, 10, 1, 2, 3, 4, 5, 6, 7, 8]);
        // The frame: marker, length, precision, height, width.
        bytes.extend([0xff, 0xc0, 0, 17, 8]);
        bytes.extend(480u16.to_be_bytes());
        bytes.extend(640u16.to_be_bytes());
        bytes.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        assert_eq!(
            header(&bytes),
            Some(ImageHeader {
                format: "JPEG",
                width: 640,
                height: 480
            })
        );
    }

    #[test]
    fn a_jpeg_that_ends_before_its_frame_has_no_size() {
        assert_eq!(header(&[0xff, 0xd8, 0xff, 0xe1, 0, 10, 1, 2]), None);
    }

    #[test]
    fn a_webp_says_its_size_in_each_of_its_three_layouts() {
        let riff = |chunk: &[u8], body: &[u8]| {
            let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
            bytes.extend(chunk);
            bytes.extend((body.len() as u32).to_le_bytes());
            bytes.extend(body);
            bytes
        };
        // Lossy: a frame tag of three bytes, the start code, then the sizes in 14 bits each.
        let mut lossy = vec![0; 3];
        lossy.extend([0x9d, 0x01, 0x2a]);
        lossy.extend(320u16.to_le_bytes());
        lossy.extend(240u16.to_le_bytes());
        assert_eq!(
            header(&riff(b"VP8 ", &lossy)),
            Some(ImageHeader {
                format: "WebP",
                width: 320,
                height: 240
            })
        );
        // Lossless: a signature byte, then width - 1 and height - 1 in 14 bits each.
        let packed = (99u32) | (49u32 << 14);
        let mut lossless = vec![0x2f];
        lossless.extend(packed.to_le_bytes());
        assert_eq!(
            header(&riff(b"VP8L", &lossless)),
            Some(ImageHeader {
                format: "WebP",
                width: 100,
                height: 50
            })
        );
        // Extended: flags, then width - 1 and height - 1 in 24 bits each.
        let mut extended = vec![0; 4];
        extended.extend(&511u32.to_le_bytes()[..3]);
        extended.extend(&255u32.to_le_bytes()[..3]);
        assert_eq!(
            header(&riff(b"VP8X", &extended)),
            Some(ImageHeader {
                format: "WebP",
                width: 512,
                height: 256
            })
        );
    }

    #[test]
    fn what_is_not_a_known_picture_or_is_empty_or_cut_short_has_no_header() {
        assert_eq!(header(b""), None);
        assert_eq!(header(b"not a picture at all"), None);
        assert_eq!(header(&png(1, 1)[..12]), None);
        assert_eq!(header(b"GIF89a\x01"), None);
    }

    #[test]
    fn the_header_of_a_file_is_read_from_its_start_and_a_missing_file_has_none() {
        let scratch = crate::scratch::Scratch::new("image-header");
        let path = scratch.0.join("a.png");
        std::fs::write(&path, png(7, 9)).unwrap();
        assert_eq!(
            header_at(&path),
            Some(ImageHeader {
                format: "PNG",
                width: 7,
                height: 9
            })
        );
        assert_eq!(header_at(&scratch.0.join("missing.png")), None);
    }

    #[test]
    fn sizes_are_said_in_the_largest_unit_that_keeps_them_above_one() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
