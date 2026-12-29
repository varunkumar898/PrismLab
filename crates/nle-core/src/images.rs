//! Still-image interchange with strict size/dimension limits.
//! PNG/JPEG/TIFF/WebP are decoded by the `image` crate; OpenEXR (uncompressed scanline,
//! HALF/FLOAT RGB(A)) and DPX 10-bit RGB are read/written by in-crate parsers.

use crate::color::{RgbaImage, linear_to_srgb, srgb_to_linear};
use image::ImageDecoder;
use std::fmt;
use std::fs;
use std::path::Path;

pub const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
pub const MAX_IMAGE_PIXELS: u64 = 100_000_000;
const EXR_MAGIC: u32 = 0x0131_2f76;
const EXR_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    Io(String),
    TooLarge { bytes: usize, limit: usize },
    InvalidDimensions { width: u32, height: u32 },
    Unsupported(String),
    Decode(String),
    Encode(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "image I/O error: {msg}"),
            Self::TooLarge { bytes, limit } => {
                write!(f, "image payload is {bytes} bytes (limit {limit})")
            }
            Self::InvalidDimensions { width, height } => {
                write!(
                    f,
                    "image dimensions {width}x{height} are invalid or exceed limits"
                )
            }
            Self::Unsupported(msg) => write!(f, "unsupported image feature: {msg}"),
            Self::Decode(msg) => write!(f, "image decode error: {msg}"),
            Self::Encode(msg) => write!(f, "image encode error: {msg}"),
        }
    }
}

impl std::error::Error for ImageError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Tiff,
    WebP,
    Exr,
    Dpx,
    Raw,
}

impl ImageFormat {
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "tif" | "tiff" => Some(Self::Tiff),
            "webp" => Some(Self::WebP),
            "exr" => Some(Self::Exr),
            "dpx" => Some(Self::Dpx),
            "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "rw2" => Some(Self::Raw),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Tiff => "TIFF",
            Self::WebP => "WebP",
            Self::Exr => "OpenEXR",
            Self::Dpx => "DPX",
            Self::Raw => "Camera RAW",
        }
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), ImageError> {
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || u64::from(width).saturating_mul(u64::from(height)) > MAX_IMAGE_PIXELS
    {
        return Err(ImageError::InvalidDimensions { width, height });
    }
    Ok(())
}

/// Decodes encoded PNG/JPEG/TIFF/WebP/EXR/DPX bytes into RGBA8.
pub fn decode_image_bytes(bytes: &[u8], format: ImageFormat) -> Result<RgbaImage, ImageError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge {
            bytes: bytes.len(),
            limit: MAX_IMAGE_BYTES,
        });
    }
    match format {
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::WebP => {
            let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| ImageError::Decode(e.to_string()))?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
            limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
            limits.max_alloc = Some(MAX_IMAGE_BYTES as u64);
            let mut decoder = reader
                .into_decoder()
                .map_err(|e| ImageError::Decode(e.to_string()))?;
            let (w, h) = image::ImageDecoder::dimensions(&decoder);
            validate_dimensions(w, h).map_err(|_| ImageError::InvalidDimensions { width: w, height: h })?;
            decoder
                .set_limits(limits)
                .map_err(|e| ImageError::Decode(e.to_string()))?;
            let dynamic = image::DynamicImage::from_decoder(decoder)
                .map_err(|e| ImageError::Decode(e.to_string()))?;
            let rgba = dynamic.to_rgba8();
            RgbaImage::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
                .map_err(|e| ImageError::Decode(e.to_string()))
        }
        ImageFormat::Exr => {
            let exr = decode_exr(bytes)?;
            Ok(exr_to_rgba(&exr))
        }
        ImageFormat::Dpx => decode_dpx(bytes),
        ImageFormat::Raw => Err(ImageError::Unsupported(
            "Camera RAW decoding requires a native demosaic library (not available in this offline build)"
                .to_owned(),
        )),
    }
}

/// Loads an image from disk after enforcing a byte limit; format follows extension or magic.
pub fn load_image_file(path: &Path) -> Result<RgbaImage, ImageError> {
    let meta = fs::metadata(path).map_err(|e| ImageError::Io(e.to_string()))?;
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge {
            bytes: meta.len() as usize,
            limit: MAX_IMAGE_BYTES,
        });
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let format = ImageFormat::from_extension(ext)
        .ok_or_else(|| ImageError::Unsupported(format!("unrecognised image extension '{ext}'")))?;
    let bytes = fs::read(path).map_err(|e| ImageError::Io(e.to_string()))?;
    decode_image_bytes(&bytes, format)
}

/// Saves an RGBA image. Supports PNG, JPEG (flattened opaque), TIFF, WebP, EXR and DPX 10-bit.
pub fn save_image_file(
    path: &Path,
    image: &RgbaImage,
    format: ImageFormat,
) -> Result<(), ImageError> {
    validate_dimensions(image.width, image.height)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| ImageError::Io(e.to_string()))?;
    }
    match format {
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::WebP => {
            let buffer = image::RgbaImage::from_raw(image.width, image.height, image.data.clone())
                .ok_or_else(|| ImageError::Encode("RGBA buffer mismatch".to_owned()))?;
            let image_format = match format {
                ImageFormat::Png => image::ImageFormat::Png,
                ImageFormat::Jpeg => image::ImageFormat::Jpeg,
                ImageFormat::Tiff => image::ImageFormat::Tiff,
                _ => image::ImageFormat::WebP,
            };
            if format == ImageFormat::Jpeg {
                let rgb = image::DynamicImage::ImageRgba8(buffer).to_rgb8();
                rgb.save_with_format(path, image_format)
                    .map_err(|e| ImageError::Encode(e.to_string()))
            } else {
                buffer
                    .save_with_format(path, image_format)
                    .map_err(|e| ImageError::Encode(e.to_string()))
            }
        }
        ImageFormat::Exr => {
            let bytes = encode_exr_rgba(image);
            fs::write(path, bytes).map_err(|e| ImageError::Io(e.to_string()))
        }
        ImageFormat::Dpx => {
            let bytes = encode_dpx_rgb10(image);
            fs::write(path, bytes).map_err(|e| ImageError::Io(e.to_string()))
        }
        ImageFormat::Raw => Err(ImageError::Unsupported(
            "Camera RAW export is not supported".to_owned(),
        )),
    }
}

/// Higher-precision linear-light EXR image (RGBA f32, values may exceed 1.0 for HDR).
#[derive(Debug, Clone, PartialEq)]
pub struct ExrImage {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA linear floats.
    pub pixels: Vec<[f32; 4]>,
}

impl ExrImage {
    #[must_use]
    pub fn from_rgba8(image: &RgbaImage) -> Self {
        let mut pixels = Vec::with_capacity(image.width as usize * image.height as usize);
        for px in image.data.chunks_exact(4) {
            pixels.push([
                srgb_to_linear(f32::from(px[0]) / 255.0),
                srgb_to_linear(f32::from(px[1]) / 255.0),
                srgb_to_linear(f32::from(px[2]) / 255.0),
                f32::from(px[3]) / 255.0,
            ]);
        }
        Self {
            width: image.width,
            height: image.height,
            pixels,
        }
    }

    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        if x >= self.width || y >= self.height {
            return [0.0; 4];
        }
        self.pixels
            .get(y as usize * self.width as usize + x as usize)
            .copied()
            .unwrap_or([0.0; 4])
    }
}

/// Converts linear EXR pixels to display-referred sRGB RGBA8.
#[must_use]
pub fn exr_to_rgba(exr: &ExrImage) -> RgbaImage {
    let mut data = Vec::with_capacity(exr.pixels.len() * 4);
    for px in &exr.pixels {
        data.push((linear_to_srgb(px[0]) * 255.0).round().clamp(0.0, 255.0) as u8);
        data.push((linear_to_srgb(px[1]) * 255.0).round().clamp(0.0, 255.0) as u8);
        data.push((linear_to_srgb(px[2]) * 255.0).round().clamp(0.0, 255.0) as u8);
        data.push((px[3].clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    RgbaImage {
        width: exr.width,
        height: exr.height,
        data,
    }
}

fn f32_to_f16(value: f32) -> u16 {
    if !value.is_finite() {
        return if value.is_sign_negative() {
            0xFC00
        } else {
            0x7C00
        };
    }
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mantissa = bits & 0x007F_FFFF;
    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7C00;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (mantissa | 0x0080_0000) >> (1 - new_exp + 13);
        return sign | (m as u16);
    }
    let half_mant = (mantissa >> 13) as u16;
    sign | ((new_exp as u16) << 10) | half_mant
}

fn f16_to_f32(half: u16) -> f32 {
    let sign = u32::from(half & 0x8000) << 16;
    let exp = u32::from((half >> 10) & 0x1F);
    let mant = u32::from(half & 0x03FF);
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = 127 - 15 + 1;
            while m & 0x0400 == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | ((e as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

fn push_exr_attr(out: &mut Vec<u8>, name: &str, kind: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.extend_from_slice(kind.as_bytes());
    out.push(0);
    out.extend_from_slice(&(value.len() as i32).to_le_bytes());
    out.extend_from_slice(value);
}

/// Encodes an RGBA8 image as an uncompressed scanline OpenEXR file (HALF channels A,B,G,R).
#[must_use]
pub fn encode_exr_rgba(image: &RgbaImage) -> Vec<u8> {
    let exr = ExrImage::from_rgba8(image);
    encode_exr_half(&exr)
}

/// Encodes linear RGBA f32 pixels as an uncompressed scanline OpenEXR file (HALF channels).
#[must_use]
pub fn encode_exr_half(exr: &ExrImage) -> Vec<u8> {
    let w = exr.width;
    let h = exr.height;
    let _ = w;
    let mut out = Vec::new();
    out.extend_from_slice(&EXR_MAGIC.to_le_bytes());
    out.extend_from_slice(&EXR_VERSION.to_le_bytes());
    // chlist: A, B, G, R (must be stored in alphabetical channel-name order).
    let mut chlist = Vec::new();
    for (name, _) in [("A", 0_usize), ("B", 1), ("G", 2), ("R", 3)] {
        chlist.extend_from_slice(name.as_bytes());
        chlist.push(0);
        chlist.extend_from_slice(&1_i32.to_le_bytes()); // HALF
        chlist.push(0); // pLinear
        chlist.extend_from_slice(&[0_u8; 3]); // reserved
        chlist.extend_from_slice(&1_i32.to_le_bytes()); // xSampling
        chlist.extend_from_slice(&1_i32.to_le_bytes()); // ySampling
    }
    chlist.push(0);
    push_exr_attr(&mut out, "channels", "chlist", &chlist);
    push_exr_attr(&mut out, "compression", "compression", &[0_u8]);
    let mut data_window = Vec::with_capacity(16);
    // box2i layout is xMin, yMin, xMax, yMax.
    for v in [0_i32, 0, w as i32 - 1, h as i32 - 1] {
        data_window.extend_from_slice(&v.to_le_bytes());
    }
    push_exr_attr(&mut out, "dataWindow", "box2i", &data_window);
    push_exr_attr(&mut out, "displayWindow", "box2i", &data_window);
    push_exr_attr(&mut out, "lineOrder", "lineOrder", &[0_u8]);
    push_exr_attr(
        &mut out,
        "pixelAspectRatio",
        "float",
        &1.0_f32.to_le_bytes(),
    );
    let mut center = Vec::new();
    center.extend_from_slice(&0.0_f32.to_le_bytes());
    center.extend_from_slice(&0.0_f32.to_le_bytes());
    push_exr_attr(&mut out, "screenWindowCenter", "v2f", &center);
    push_exr_attr(
        &mut out,
        "screenWindowWidth",
        "float",
        &1.0_f32.to_le_bytes(),
    );
    out.push(0); // end of header

    let scanline_payload = 8 + 4 * (w as usize) * 2;
    let table_start = out.len();
    out.resize(table_start + (h as usize) * 8, 0);
    for y in 0..h {
        let offset = out.len() as u64;
        out[table_start + (y as usize) * 8..table_start + (y as usize) * 8 + 8]
            .copy_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&(y as i32).to_le_bytes());
        out.extend_from_slice(&((scanline_payload - 8) as i32).to_le_bytes());
        // Planar channel order: A, B, G, R.
        for channel in [3_usize, 2, 1, 0] {
            for x in 0..w {
                let px = exr.pixel(x, y);
                out.extend_from_slice(&f32_to_f16(px[channel]).to_le_bytes());
            }
        }
    }
    out
}

fn read_cstr<'a>(bytes: &'a [u8], pos: &mut usize) -> Result<&'a str, ImageError> {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos] != 0 {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return Err(ImageError::Decode(
            "unterminated EXR attribute name".to_owned(),
        ));
    }
    let s = std::str::from_utf8(&bytes[start..*pos])
        .map_err(|_| ImageError::Decode("non-UTF8 EXR header".to_owned()))?;
    *pos += 1;
    Ok(s)
}

fn read_i32_le(bytes: &[u8], pos: &mut usize) -> Result<i32, ImageError> {
    let slice = bytes
        .get(*pos..*pos + 4)
        .ok_or_else(|| ImageError::Decode("truncated EXR integer".to_owned()))?;
    *pos += 4;
    Ok(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Decodes an uncompressed scanline OpenEXR file (HALF or FLOAT channels A/B/G/R).
pub fn decode_exr(bytes: &[u8]) -> Result<ExrImage, ImageError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge {
            bytes: bytes.len(),
            limit: MAX_IMAGE_BYTES,
        });
    }
    if bytes.len() < 16 {
        return Err(ImageError::Decode("file too short for EXR".to_owned()));
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != EXR_MAGIC {
        return Err(ImageError::Decode("bad EXR magic".to_owned()));
    }
    let version_field = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version_field & 0xFF != EXR_VERSION {
        return Err(ImageError::Unsupported(format!(
            "EXR version {}",
            version_field & 0xFF
        )));
    }
    if version_field & 0x200 != 0 {
        return Err(ImageError::Unsupported("tiled EXR files".to_owned()));
    }
    if version_field & 0x400 != 0 || version_field & 0x800 != 0 || version_field & 0x1000 != 0 {
        return Err(ImageError::Unsupported(
            "deep/multipart EXR files".to_owned(),
        ));
    }
    let mut pos = 8_usize;
    let mut channels: Vec<(String, i32)> = Vec::new();
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut compression = 0_u8;
    loop {
        if pos >= bytes.len() {
            return Err(ImageError::Decode("unterminated EXR header".to_owned()));
        }
        if bytes[pos] == 0 {
            pos += 1;
            break;
        }
        let name = read_cstr(bytes, &mut pos)?.to_owned();
        let kind = read_cstr(bytes, &mut pos)?.to_owned();
        let size = read_i32_le(bytes, &mut pos)?;
        if size < 0 {
            return Err(ImageError::Decode("negative EXR attribute size".to_owned()));
        }
        let value = bytes
            .get(pos..pos + size as usize)
            .ok_or_else(|| ImageError::Decode("truncated EXR attribute".to_owned()))?;
        pos += size as usize;
        match (name.as_str(), kind.as_str()) {
            ("channels", "chlist") => {
                let mut cpos = 0_usize;
                while cpos < value.len() && value[cpos] != 0 {
                    let cname = read_cstr(value, &mut cpos)?.to_owned();
                    if cpos + 16 > value.len() {
                        return Err(ImageError::Decode("truncated EXR channel entry".to_owned()));
                    }
                    let pixel_type = i32::from_le_bytes([
                        value[cpos],
                        value[cpos + 1],
                        value[cpos + 2],
                        value[cpos + 3],
                    ]);
                    cpos += 16;
                    if channels.len() >= 16 {
                        return Err(ImageError::Unsupported("too many EXR channels".to_owned()));
                    }
                    channels.push((cname, pixel_type));
                }
            }
            ("dataWindow", "box2i") if value.len() == 16 => {
                let x0 = i32::from_le_bytes([value[0], value[1], value[2], value[3]]);
                let y0 = i32::from_le_bytes([value[4], value[5], value[6], value[7]]);
                let x1 = i32::from_le_bytes([value[8], value[9], value[10], value[11]]);
                let y1 = i32::from_le_bytes([value[12], value[13], value[14], value[15]]);
                if x1 < x0 || y1 < y0 {
                    return Err(ImageError::Decode("invalid EXR dataWindow".to_owned()));
                }
                width = (x1 - x0 + 1) as u32;
                height = (y1 - y0 + 1) as u32;
            }
            ("compression", "compression") if !value.is_empty() => {
                compression = value[0];
            }
            _ => {}
        }
    }
    if compression != 0 {
        return Err(ImageError::Unsupported(format!(
            "compressed EXR (compression id {compression}); only uncompressed scanlines are supported"
        )));
    }
    validate_dimensions(width, height)?;
    if channels.is_empty() {
        return Err(ImageError::Decode("EXR has no channels".to_owned()));
    }
    for (_, pixel_type) in &channels {
        if !matches!(pixel_type, 1 | 2) {
            return Err(ImageError::Unsupported(format!(
                "EXR pixel type {pixel_type} (only HALF/FLOAT supported)"
            )));
        }
    }
    let h = height as usize;
    let w = width as usize;
    let offsets_bytes = h
        .checked_mul(8)
        .and_then(|n| pos.checked_add(n))
        .ok_or_else(|| ImageError::Decode("EXR offset table overflow".to_owned()))?;
    if offsets_bytes > bytes.len() {
        return Err(ImageError::Decode(
            "truncated EXR scanline offset table".to_owned(),
        ));
    }
    let mut pixels = vec![[0.0_f32; 4]; w * h];
    let channel_bytes_per_pixel: usize = channels
        .iter()
        .map(|(_, t)| if *t == 1 { 2 } else { 4 })
        .sum();
    let mut seen_rows = vec![false; h];
    for row_idx in 0..h {
        let table_pos = pos + row_idx * 8;
        let offset = u64::from_le_bytes([
            bytes[table_pos],
            bytes[table_pos + 1],
            bytes[table_pos + 2],
            bytes[table_pos + 3],
            bytes[table_pos + 4],
            bytes[table_pos + 5],
            bytes[table_pos + 6],
            bytes[table_pos + 7],
        ]) as usize;
        let mut sp = offset;
        let y = read_i32_le(bytes, &mut sp)?;
        let data_size = read_i32_le(bytes, &mut sp)?;
        let y_usize = usize::try_from(y)
            .ok()
            .filter(|v| *v < h)
            .ok_or_else(|| ImageError::Decode(format!("EXR scanline y {y} out of range")))?;
        let expected = w
            .checked_mul(channel_bytes_per_pixel)
            .ok_or_else(|| ImageError::Decode("EXR scanline size overflow".to_owned()))?;
        if data_size < 0 || data_size as usize != expected {
            return Err(ImageError::Decode(format!(
                "EXR scanline size mismatch: header {data_size}, expected {expected}"
            )));
        }
        let block = bytes
            .get(sp..sp + expected)
            .ok_or_else(|| ImageError::Decode("truncated EXR scanline".to_owned()))?;
        let mut bp = 0_usize;
        for (cname, pixel_type) in &channels {
            let target = match cname.as_str() {
                "R" => Some(0_usize),
                "G" => Some(1),
                "B" => Some(2),
                "A" => Some(3),
                _ => None,
            };
            if *pixel_type == 1 {
                for x in 0..w {
                    let value = f16_to_f32(u16::from_le_bytes([block[bp], block[bp + 1]]));
                    bp += 2;
                    if let Some(t) = target {
                        pixels[y_usize * w + x][t] = value;
                    }
                }
            } else {
                for x in 0..w {
                    let value = f32::from_le_bytes([
                        block[bp],
                        block[bp + 1],
                        block[bp + 2],
                        block[bp + 3],
                    ]);
                    bp += 4;
                    if let Some(t) = target {
                        pixels[y_usize * w + x][t] = value;
                    }
                }
            }
        }
        seen_rows[y_usize] = true;
    }
    if seen_rows.iter().any(|s| !s) {
        return Err(ImageError::Decode("EXR is missing scanlines".to_owned()));
    }
    Ok(ExrImage {
        width,
        height,
        pixels,
    })
}

/// Encodes a 10-bit RGB DPX file (method A packing, big-endian).
#[must_use]
pub fn encode_dpx_rgb10(image: &RgbaImage) -> Vec<u8> {
    let data_offset = 2048_u32;
    let pixel_count = (image.width as usize) * (image.height as usize);
    let mut out = vec![0_u8; data_offset as usize + pixel_count * 4];
    out[0..4].copy_from_slice(b"SDPX");
    out[4..8].copy_from_slice(&data_offset.to_be_bytes());
    out[8..16].copy_from_slice(b"V2.0\0\0\0\0");
    // Image information header at byte 768.
    let img = 768;
    out[img + 2..img + 4].copy_from_slice(&1_u16.to_be_bytes()); // 1 image element
    out[img + 4..img + 8].copy_from_slice(&image.width.to_be_bytes());
    out[img + 8..img + 12].copy_from_slice(&image.height.to_be_bytes());
    // Element 0 starts at 780; descriptor/bit-size/packing live at absolute offsets 836/839/840.
    out[780..784].copy_from_slice(&data_offset.to_be_bytes());
    out[824..828].copy_from_slice(&image.width.to_be_bytes());
    out[828..832].copy_from_slice(&image.height.to_be_bytes());
    out[836] = 50; // descriptor 50 = RGB
    out[839] = 10; // bit size
    out[840..842].copy_from_slice(&1_u16.to_be_bytes()); // packing: method A (1)
    let mut pos = data_offset as usize;
    for px in image.data.chunks_exact(4) {
        let r = (u32::from(px[0]) << 2) & 0x3FF;
        let g = (u32::from(px[1]) << 2) & 0x3FF;
        let b = (u32::from(px[2]) << 2) & 0x3FF;
        let word: u32 = (r << 22) | (g << 12) | (b << 2);
        out[pos..pos + 4].copy_from_slice(&word.to_be_bytes());
        pos += 4;
    }
    out
}

/// Decodes a DPX 10-bit RGB (method A) file. Other descriptors/bit depths are rejected explicitly.
pub fn decode_dpx(bytes: &[u8]) -> Result<RgbaImage, ImageError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge {
            bytes: bytes.len(),
            limit: MAX_IMAGE_BYTES,
        });
    }
    if bytes.len() < 2048 {
        return Err(ImageError::Decode(
            "DPX file shorter than header".to_owned(),
        ));
    }
    let (be, data_offset) = if &bytes[0..4] == b"SDPX" {
        (
            true,
            u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize,
        )
    } else if &bytes[0..4] == b"XPDS" {
        (
            false,
            u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize,
        )
    } else {
        return Err(ImageError::Decode("bad DPX magic".to_owned()));
    };
    let u16_at = |off: usize| -> u16 {
        if be {
            u16::from_be_bytes([bytes[off], bytes[off + 1]])
        } else {
            u16::from_le_bytes([bytes[off], bytes[off + 1]])
        }
    };
    let u32_at = |off: usize| -> u32 {
        if be {
            u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        } else {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        }
    };
    let elements = u16_at(770);
    if elements != 1 {
        return Err(ImageError::Unsupported(format!(
            "DPX with {elements} image elements"
        )));
    }
    let width = u32_at(772);
    let height = u32_at(776);
    validate_dimensions(width, height)?;
    let descriptor = bytes[836];
    let bit_size = bytes[839];
    if descriptor != 50 || bit_size != 10 {
        return Err(ImageError::Unsupported(format!(
            "DPX descriptor {descriptor} / {bit_size}-bit (only RGB 10-bit supported)"
        )));
    }
    let packing = u16_at(840);
    if packing != 1 {
        return Err(ImageError::Unsupported(format!(
            "DPX packing method {packing} (only method A supported)"
        )));
    }
    let pixel_count = width as usize * height as usize;
    let needed = pixel_count
        .checked_mul(4)
        .and_then(|n| data_offset.checked_add(n))
        .ok_or_else(|| ImageError::Decode("DPX size overflow".to_owned()))?;
    if needed > bytes.len() {
        return Err(ImageError::Decode("truncated DPX pixel data".to_owned()));
    }
    let mut data = Vec::with_capacity(pixel_count * 4);
    for i in 0..pixel_count {
        let off = data_offset + i * 4;
        let word = u32_at(off);
        // The encoder stores 8-bit channels left-aligned in the 10-bit code word; shift back
        // down to 8 bits so decode inverts encode exactly.
        let r = (((word >> 22) & 0x3FF) >> 2) as u8;
        let g = (((word >> 12) & 0x3FF) >> 2) as u8;
        let b = (((word >> 2) & 0x3FF) >> 2) as u8;
        data.extend_from_slice(&[r, g, b, 255]);
    }
    Ok(RgbaImage {
        width,
        height,
        data,
    })
}
