//! Terminal rendering for Floyd's lightweight text markup and inline images.
//!
//! Supported tags: `<b>`, `<i>`, and `<u>`. Tags are always removed from plain
//! output; ANSI styling is emitted only when stdout is an interactive terminal.

use std::{env, fs, io, path::Path, process::Command};

const RESET: &str = "\x1b[0m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageMode {
    Never,
    Auto,
    Iterm,
    Sixel,
}

impl ImageMode {
    pub fn from_cli(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "never" | "off" | "none" => Some(Self::Never),
            "auto" => Some(Self::Auto),
            "iterm" | "iterm2" => Some(Self::Iterm),
            "sixel" => Some(Self::Sixel),
            _ => None,
        }
    }

    fn detected(self) -> Self {
        if self != Self::Auto {
            return self;
        }
        if env::var("TERM_PROGRAM").as_deref() == Ok("iTerm.app") {
            return Self::Iterm;
        }
        if env::var_os("FLOYD_SIXEL").is_some()
            || env::var("TERM")
                .map(|term| term.contains("sixel"))
                .unwrap_or(false)
        {
            return Self::Sixel;
        }
        Self::Never
    }
}

fn codes(styles: &[&str]) -> String {
    if styles.is_empty() {
        return String::new();
    }
    let mut out = String::from("\x1b[");
    out.push_str(
        &styles
            .iter()
            .map(|s| match *s {
                "b" => "1",
                "i" => "3",
                "u" => "4",
                _ => "",
            })
            .collect::<Vec<_>>()
            .join(";"),
    );
    out.push('m');
    out
}

/// Convert Floyd markup to terminal ANSI sequences, or plain text when disabled.
/// Render Floyd output markers and inline styles for a terminal.
///
/// `^` is Floyd's explicit newline marker. When `ansi` is false, known style
/// tags are removed while unknown angle-bracket tokens are preserved.
pub fn render(input: &str, ansi: bool) -> String {
    let mut output = String::with_capacity(input.len() + 32);
    let mut styles: Vec<&str> = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        output.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            output.push_str(after);
            return output;
        };
        let tag = &after[1..end];
        let (style, closing) = match tag {
            "b" => (Some("b"), false),
            "/b" => (Some("b"), true),
            "i" => (Some("i"), false),
            "/i" => (Some("i"), true),
            "u" => (Some("u"), false),
            "/u" => (Some("u"), true),
            "/" => (Some("b"), true),
            _ => (None, false),
        };
        if let Some(style) = style {
            if closing {
                if let Some(index) = styles.iter().rposition(|s| *s == style) {
                    styles.remove(index);
                }
            } else {
                styles.push(style);
            }
            if ansi {
                // Only reset when leaving an already active style. Emitting a
                // reset before the first style needlessly changes terminal state.
                if closing || styles.len() > 1 || (styles.is_empty() && !output.is_empty()) {
                    output.push_str(RESET);
                }
                output.push_str(&codes(&styles));
            }
        } else {
            output.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    if ansi && !styles.is_empty() {
        output.push_str(RESET);
    }
    // Floyd uses ^ as its explicit output newline marker.
    output.replace('^', "\n")
}

/// Render a local image for a terminal protocol.
///
/// iTerm2 has a small, self-contained OSC-1337 protocol. Sixel encoding is
/// deliberately delegated to `img2sixel`, when explicitly selected or
/// detected, so the interpreter does not need to contain an image decoder.
/// Missing tools and files become a textual fallback instead of terminating a
/// game.
pub fn render_image(path: &Path, mode: ImageMode) -> io::Result<Vec<u8>> {
    let mode = mode.detected();
    match mode {
        ImageMode::Never => Ok(format!("[Bild: {}]\n", path.display()).into_bytes()),
        ImageMode::Iterm => {
            let data = fs::read(path)?;
            let encoded = base64(&data);
            Ok(format!(
                "\n\x1b]1337;File=name={};inline=1;preserveAspectRatio=1:{}\x07\n",
                base64(path.to_string_lossy().as_bytes()),
                encoded
            )
            .into_bytes())
        }
        ImageMode::Sixel => {
            let result = Command::new("img2sixel").arg(path).output()?;
            if result.status.success() {
                Ok(result.stdout)
            } else {
                Err(io::Error::other(
                    "img2sixel konnte das Bild nicht darstellen",
                ))
            }
        }
        ImageMode::Auto => unreachable!("auto is resolved by detected()"),
    }
}

/// Render one image from JavaFloyd's historical `<game>.images` sidecar.
///
/// JavaFloyd stores a serialized `Vector<ImageIcon>`. The ImageIcon custom
/// serialization contains ARGB pixels, so we decode that stable part of the
/// format and turn it into a normal PNG for terminal protocols.
pub fn render_format_image(sidecar: &Path, index: i32, mode: ImageMode) -> io::Result<Vec<u8>> {
    if index < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "negative Bildnummer",
        ));
    }
    let data = fs::read(sidecar)?;
    let image = decode_java_image(&data, index as usize).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Bildnummer {index} ist in {} nicht vorhanden",
                sidecar.display()
            ),
        )
    })?;
    let png = encode_png(&image);
    match mode.detected() {
        ImageMode::Never => Ok(format!("[Bild {index} aus {}]\n", sidecar.display()).into_bytes()),
        ImageMode::Iterm => Ok(format!(
            "\n\x1b]1337;File=name={};inline=1;preserveAspectRatio=1:{}\x07\n",
            base64(format!("image-{index}.png").as_bytes()),
            base64(&png)
        )
        .into_bytes()),
        ImageMode::Sixel => {
            let path =
                env::temp_dir().join(format!("floyd-image-{}-{index}.png", std::process::id()));
            fs::write(&path, png)?;
            let result = Command::new("img2sixel").arg(&path).output();
            let _ = fs::remove_file(&path);
            let result = result?;
            if result.status.success() {
                // Sixel paints pixels but generally leaves the text cursor at
                // the image's upper-left corner. Move it below the image so
                // the next Floyd prompt does not overwrite the artwork.
                // Leave two extra rows: terminals commonly place the cursor
                // on the last occupied cell rather than immediately below
                // the sixel raster.
                let rows = image.height.div_ceil(20).saturating_add(2).max(1);
                let mut output = result.stdout;
                output.extend_from_slice(format!("\x1b[{rows}B").as_bytes());
                output.extend_from_slice(b"\r\n");
                Ok(output)
            } else {
                Err(io::Error::other(
                    "img2sixel konnte das Bild nicht darstellen",
                ))
            }
        }
        ImageMode::Auto => unreachable!("auto is resolved by detected()"),
    }
}

#[derive(Debug)]
struct ImageData {
    width: u32,
    height: u32,
    argb: Vec<u32>,
}

fn decode_java_image(data: &[u8], wanted: usize) -> Option<ImageData> {
    // ImageIcon.writeObject() writes a TC_BLOCKDATA record containing width
    // and height, followed by a serialized int[] containing ARGB pixels.
    let mut found = 0;
    let mut pos = 0;
    while pos + 20 < data.len() {
        if data[pos] != 0x77 || data[pos + 1] != 0x08 {
            pos += 1;
            continue;
        }
        let width = u32::from_be_bytes(data[pos + 2..pos + 6].try_into().ok()?);
        let height = u32::from_be_bytes(data[pos + 6..pos + 10].try_into().ok()?);
        if width == 0 || height == 0 {
            pos += 1;
            continue;
        }
        let array_start = pos + 10;
        let count_start = if data.get(array_start..array_start + 6) == Some(b"\x75\x72\x00\x02[I") {
            data[array_start..]
                .windows(2)
                .position(|window| window == b"xp")
                .map(|offset| array_start + offset + 2)?
        } else if data.get(array_start..array_start + 2) == Some(b"\x75\x71") {
            // Subsequent int[] values reuse the class descriptor through a
            // TC_REFERENCE instead of writing `[I` again.
            array_start + 6
        } else {
            pos += 1;
            continue;
        };
        let count_end = count_start + 4;
        let count = u32::from_be_bytes(data.get(count_start..count_end)?.try_into().ok()?);
        if count as u64 != (width as u64).checked_mul(height as u64)? {
            pos += 1;
            continue;
        }
        let pixels_end = count_end.checked_add((count as usize).checked_mul(4)?)?;
        if pixels_end > data.len() {
            return None;
        }
        if found == wanted {
            let mut argb = Vec::with_capacity(count as usize);
            for bytes in data[count_end..pixels_end].chunks_exact(4) {
                argb.push(u32::from_be_bytes(bytes.try_into().ok()?));
            }
            return Some(ImageData {
                width,
                height,
                argb,
            });
        }
        found += 1;
        pos = pixels_end;
    }
    None
}

fn encode_png(image: &ImageData) -> Vec<u8> {
    let mut raw = Vec::with_capacity((image.width as usize * 4 + 1) * image.height as usize);
    for row in image.argb.chunks(image.width as usize) {
        raw.push(0);
        for pixel in row {
            raw.push((pixel >> 16) as u8);
            raw.push((pixel >> 8) as u8);
            raw.push(*pixel as u8);
            raw.push((pixel >> 24) as u8);
        }
    }

    let mut compressed = vec![0x78, 0x01];
    let blocks = raw.chunks(65_535).collect::<Vec<_>>();
    for (index, block) in blocks.iter().enumerate() {
        compressed.push(if index + 1 == blocks.len() { 1 } else { 0 });
        compressed.extend_from_slice(&(block.len() as u16).to_le_bytes());
        compressed.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        compressed.extend_from_slice(block);
    }
    compressed.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&image.width.to_be_bytes());
    ihdr.extend_from_slice(&image.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &compressed);
    png_chunk(&mut png, b"IEND", &[]);
    png
}

fn png_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc_data = Vec::with_capacity(kind.len() + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    output.extend_from_slice(&crc32(&crc_data).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + *byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[((a << 4 | b >> 4) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((b << 2 | c >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(c & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{base64, decode_java_image, render};
    use std::path::Path;

    #[test]
    fn strips_bold_and_italic_markup_for_plain_output() {
        assert_eq!(
            render("<b>Fett</b> und <i>kursiv</i>", false),
            "Fett und kursiv"
        );
    }

    #[test]
    fn emits_ansi_styles_and_resets_them() {
        assert_eq!(render("<b>Fett</b>", true), "\x1b[1mFett\x1b[0m");
        assert_eq!(render("<i>kursiv</i>", true), "\x1b[3mkursiv\x1b[0m");
    }

    #[test]
    fn restores_outer_style_after_nested_style() {
        assert_eq!(
            render("<b>fett <i>beides</i> fett</b>", true),
            "\x1b[1mfett \x1b[0m\x1b[1;3mbeides\x1b[0m\x1b[1m fett\x1b[0m"
        );
    }

    #[test]
    fn converts_floyd_newline_marker_to_terminal_newline() {
        assert_eq!(
            render("Erste Zeile^Zweite Zeile^", false),
            "Erste Zeile\nZweite Zeile\n"
        );
    }

    #[test]
    fn leaves_unknown_angle_bracket_tokens_untouched() {
        assert_eq!(render("<einen x> <b>Text</b>", false), "<einen x> Text");
    }

    #[test]
    fn encodes_base64_without_external_dependencies() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn reads_javafloyd_images_sidecar() {
        let data = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/original/test_bild.images"
        ))
        .expect("JavaFloyd image fixture must exist");
        let image = decode_java_image(&data, 0).expect("image 0 must decode");
        assert_eq!((image.width, image.height), (960, 720));
        assert_eq!(image.argb.len(), 960 * 720);
        let image = decode_java_image(&data, 1).expect("image 1 must decode");
        assert_eq!((image.width, image.height), (960, 540));
        assert_eq!(image.argb.len(), 960 * 540);
        assert!(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/original/test_bild.images"
        ))
        .exists());
    }
}
