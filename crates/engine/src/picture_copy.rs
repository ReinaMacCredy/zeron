//! A picture as a phone asks for it: no larger than its screen, and much lighter than the file. The caller has
//! checked that the file may be read; what it holds is not trusted.

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::{WebPDecoder, WebPEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, Rgba};
use moxcms::{
    Chromaticity, CicpProfile, ColorPrimaries, ColorProfile, MatrixCoefficients, curve_from_gamma,
};
use png::ScaledFloat;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// One piece on its way: nothing to gain below it.
const SMALL_BYTES: usize = 48 * 1024;
const MAX_PIXELS: u64 = 50_000_000;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
const QUALITY: u8 = 60;
const KEPT: usize = 32;

pub(crate) struct PictureCopy {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

struct Kept {
    path: PathBuf,
    revision: String,
    fit: [u32; 2],
    /// `None`: the file is sent as it is.
    copy: Option<Arc<PictureCopy>>,
}

/// Locked while a copy is made, so one picture is decoded at a time.
static COPIES: Mutex<VecDeque<Kept>> = Mutex::new(VecDeque::new());

/// The copy that fits `fit`, width and height, or `None` when the file is to be sent as it is. `read` gives the
/// file's bytes, or nothing if they are not `revision`'s any more.
pub(crate) fn copy(
    path: &Path,
    revision: &str,
    fit: [u32; 2],
    read: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Arc<PictureCopy>> {
    let mut copies = COPIES.lock().unwrap_or_else(PoisonError::into_inner);
    let same = |kept: &Kept| kept.path == path && kept.fit == fit;
    if let Some(kept) = copies
        .iter()
        .find(|kept| same(kept) && kept.revision == revision)
    {
        return kept.copy.clone();
    }
    let copy = make(&read()?, fit).map(Arc::new);
    copies.retain(|kept| !same(kept));
    copies.push_back(Kept {
        path: path.to_path_buf(),
        revision: revision.to_owned(),
        fit,
        copy: copy.clone(),
    });
    if copies.len() > KEPT {
        copies.pop_front();
    }
    copy
}

/// Whether a copy would stop it.
fn moves(bytes: &[u8], format: ImageFormat, limits: &Limits) -> bool {
    let bytes = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => true,
        ImageFormat::Png => {
            let png = PngDecoder::with_limits(bytes, limits.clone());
            png.is_ok_and(|png| png.is_apng().unwrap_or_default())
        }
        ImageFormat::WebP => WebPDecoder::new(bytes).is_ok_and(|webp| webp.has_animation()),
        _ => false,
    }
}

/// Whether it is in CMYK, of which the decoder makes RGB without a look at the profile.
fn is_in_inks(jpeg: &[u8]) -> bool {
    let options = DecoderOptions::default()
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    let mut jpeg = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    jpeg.decode_headers().is_ok()
        && matches!(
            jpeg.input_colorspace(),
            Some(ColorSpace::CMYK | ColorSpace::YCCK)
        )
}

/// What a PNG says about its colors in chunks that no other format has, as a profile, or nothing if they are plain
/// sRGB. The outer `None`: only the file itself can show them.
fn colors_told(png: &[u8]) -> Option<Option<Vec<u8>>> {
    let png = png::Decoder::new(Cursor::new(png)).read_info().ok()?;
    let info = png.info();
    let gray = [png::ColorType::Grayscale, png::ColorType::GrayscaleAlpha];
    let code = info.coding_independent_code_points;
    let code = code.filter(|_| !gray.contains(&info.color_type));
    let code = match code.map(|code| (code.color_primaries, code.transfer_function)) {
        // HDR
        Some((_, 16 | 18)) => return None,
        Some((1, 13)) => return Some(None),
        Some(code @ ((1, 1 | 8) | (9, 8 | 13..=15) | (12, 8 | 13))) => Some(code),
        // Apple's decoder passes over any other in a PNG, but not in a profile.
        _ => None,
    };
    let mut told = ColorProfile::new_srgb();
    let srgb = told.colorant_matrix();
    let mut plain = true;
    if let (Some(gamma), None) = (info.gama_chunk, info.srgb) {
        if let Some(chroma) = info.chrm_chunk {
            let at = |(x, y): (ScaledFloat, ScaledFloat)| {
                Chromaticity::new(x.into_value(), y.into_value())
            };
            let primaries = ColorPrimaries {
                red: at(chroma.red),
                green: at(chroma.green),
                blue: at(chroma.blue),
            };
            told.update_rgb_colorimetry(at(chroma.white).to_xyyb(), primaries);
            // They have to be three colors.
            let volume = told.colorant_matrix().determinant();
            volume.filter(|volume| volume.abs() > 0.01)?;
        }
        let curve = curve_from_gamma(1.0 / gamma.into_value());
        told.red_trc = Some(curve.clone());
        told.green_trc = Some(curve.clone());
        told.blue_trc = Some(curve);
        plain =
            gamma.into_scaled().abs_diff(45_455) < 10 && told.colorant_matrix().test_equality(srgb);
    }
    if plain && code.is_none() {
        return Some(None);
    }
    // Who does not know the code goes by the rest, as in the file.
    told.cicp = match code {
        Some((primaries, transfer)) => Some(CicpProfile {
            color_primaries: primaries.try_into().ok()?,
            transfer_characteristics: transfer.try_into().ok()?,
            matrix_coefficients: MatrixCoefficients::Identity,
            full_range: true,
        }),
        None => None,
    };
    told.encode().ok().map(Some)
}

/// Each color counts by how solid its pixel is, or a shape on nothing gets a rim of the color that the nothing has,
/// mostly black.
fn smaller(image: DynamicImage, [width, height]: [u32; 2]) -> DynamicImage {
    let resize = |image: DynamicImage| image.resize(width, height, FilterType::Triangle);
    if !image.has_alpha() {
        return resize(image);
    }
    let mut image = image.into_rgba8();
    for Rgba([colors @ .., alpha]) in image.pixels_mut() {
        for color in colors {
            *color = ((u16::from(*color) * u16::from(*alpha) + 127) / 255) as u8;
        }
    }
    let mut image = resize(image.into()).into_rgba8();
    for Rgba([colors @ .., alpha]) in image.pixels_mut() {
        let alpha = u16::from(*alpha).max(1);
        for color in colors {
            *color = ((u16::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    image.into()
}

fn make(bytes: &[u8], [width, height]: [u32; 2]) -> Option<PictureCopy> {
    if bytes.len() <= SMALL_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    let format = reader.format()?;
    if moves(bytes, format, &limits) || format == ImageFormat::Jpeg && is_in_inks(bytes) {
        return None;
    }
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_PIXELS || decoder.total_bytes() > MAX_DECODED_BYTES {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut profile = decoder.icc_profile().ok().flatten();
    if format == ImageFormat::Png {
        let told = colors_told(bytes)?;
        profile = profile.or(told);
    }
    let kind = profile.as_ref().and_then(|icc| icc.get(16..20));
    let gray = kind == Some(b"GRAY") && !decoder.color_type().has_color();
    // A profile of another kind than its picture says nothing.
    let profile = profile.filter(|icc| gray || icc.get(16..20) == Some(b"RGB "));
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    if image.width() > width || image.height() > height {
        image = smaller(image, [width, height]);
    }
    let rgba = image.has_alpha().then(|| image.to_rgba8());
    let rgba = rgba.filter(|rgba| rgba.pixels().any(|pixel| pixel.0[3] != u8::MAX));
    let mut out = Vec::new();
    let mime = if let Some(rgba) = rgba {
        // WebP has no gray for its profile.
        if gray {
            return None;
        }
        let mut encoder = WebPEncoder::new_lossless(&mut out);
        if let Some(icc) = profile {
            let _ = encoder.set_icc_profile(icc);
        }
        rgba.write_with_encoder(encoder).ok()?;
        "image/webp"
    } else {
        let mut encoder = JpegEncoder::new_with_quality(&mut out, QUALITY);
        if let Some(icc) = profile {
            let _ = encoder.set_icc_profile(icc);
        }
        let image: DynamicImage = if gray {
            image.into_luma8().into()
        } else {
            image.into_rgb8().into()
        };
        image.write_with_encoder(encoder).ok()?;
        "image/jpeg"
    };
    (out.len() < bytes.len() / 4 * 3).then_some(PictureCopy { bytes: out, mime })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(image: DynamicImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn noise(width: u32, height: u32, alpha: u8) -> DynamicImage {
        DynamicImage::ImageRgba8(image::RgbaImage::from_fn(width, height, |x, y| {
            let v = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
            let [r, g, b, _] = ((v ^ (v >> 13)).wrapping_mul(1_274_126_177)).to_be_bytes();
            image::Rgba([r, g, b, if x < width / 2 { alpha } else { 255 }])
        }))
    }

    #[test]
    fn a_large_picture_is_made_to_fit_and_what_would_not_gain_is_left_alone() {
        let screen = [1320, 2868];
        let shot = make(&png(noise(2070, 1992, 255)), screen).unwrap();
        assert_eq!(shot.mime, "image/jpeg");
        let shown = image::load_from_memory(&shot.bytes).unwrap();
        assert_eq!((shown.width(), shown.height()), (1320, 1270));

        let clear = make(&png(noise(2070, 1992, 40)), screen).unwrap();
        assert_eq!(clear.mime, "image/webp");
        let shown = image::load_from_memory(&clear.bytes).unwrap().to_rgba8();
        assert_eq!(shown.dimensions(), (1320, 1270));
        assert_eq!(
            (shown.get_pixel(10, 10).0[3], shown.get_pixel(1300, 10).0[3]),
            (40, 255)
        );

        assert!(
            make(&png(noise(100, 100, 255)), screen).is_none(),
            "already small"
        );
        assert!(
            make(
                b"<svg xmlns='http://www.w3.org/2000/svg'/>"
                    .repeat(2000)
                    .as_slice(),
                screen
            )
            .is_none()
        );
        let mut gif = png(noise(400, 400, 255));
        gif[..6].copy_from_slice(b"GIF89a");
        assert!(make(&gif, screen).is_none());
    }

    #[test]
    fn a_picture_that_claims_to_be_huge_is_not_decoded() {
        let mut bomb = png(noise(400, 400, 255));
        bomb[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&60_000u32.to_be_bytes());
        let crc = crc32(&bomb[12..29]);
        bomb[29..33].copy_from_slice(&crc.to_be_bytes());
        let read = ImageReader::new(Cursor::new(&bomb))
            .with_guessed_format()
            .unwrap();
        assert_eq!(read.into_dimensions().unwrap(), (60_000, 60_000));
        assert!(make(&bomb, [1320, 2868]).is_none());
    }

    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
            })
        })
    }

    #[test]
    fn a_copy_is_kept_until_the_file_changes() {
        let shot = png(noise(1600, 1600, 255));
        let path = Path::new("/kept/shot.png");
        let first = copy(path, "1", [440, 956], || Some(shot.clone())).unwrap();
        let again = copy(path, "1", [440, 956], || panic!("it is kept")).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert!(copy(path, "2", [440, 956], || None).is_none());
        assert!(copy(path, "2", [440, 956], || Some(b"tiny".to_vec())).is_none());
        assert!(
            copy(path, "2", [440, 956], || panic!(
                "that it is sent as it is, too"
            ))
            .is_none()
        );
    }
}
