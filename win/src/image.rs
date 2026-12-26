//! Reads images. PNG and WebP are decoded by our own libraries, everything else by Windows (WIC).

use core_img::{webp, Format};
use std::{
    io::Cursor,
    ptr::{null, null_mut},
};
use windows::core::{Interface, GUID};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

/// Straight-alpha RGBA8 pixels, tightly packed, already upright.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// Empty means sRGB.
    pub icc: Vec<u8>,
}

pub struct Image<'a> {
    file: &'a [u8],
    /// None: can be read but not written, such as HEIC.
    pub format: Option<Format>,
    /// The source format already threw detail away.
    pub lossy: bool,
    pub has_gain_map: bool,
    pub depth: u32,
    /// EXIF orientation, 1...8.
    pub orientation: u8,
    pub width: u32,
    pub height: u32,
    codec: Codec,
}

enum Codec {
    Png,
    Webp,
    Wic(IWICImagingFactory, IWICBitmapFrameDecode),
}

const UNSUPPORTED: &str = "Not a supported image";
const ANIMATED: &str = "Animated images aren't supported";

fn wic() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn contains(data: &[u8], text: &[u8]) -> bool {
    data.windows(text.len()).any(|w| w == text)
}

/// HEIC and AVIF need codecs from the Microsoft Store.
fn missing_codec(file: &[u8]) -> Option<&'static str> {
    let brands = (file.get(4..8) == Some(b"ftyp")).then(|| &file[8..file.len().min(64)])?;
    if contains(brands, b"avif") || contains(brands, b"avis") {
        Some("To open AVIF, install “AV1 Video Extension” and “HEIF Image Extensions” from the Microsoft Store")
    } else {
        Some("To open HEIC, install “HEVC Video Extensions” and “HEIF Image Extensions” from the Microsoft Store")
    }
}

impl<'a> Image<'a> {
    /// Reads the header only.
    pub fn open(file: &'a [u8]) -> Result<Image<'a>, String> {
        let mut image = if file.starts_with(b"\x89PNG\r\n\x1a\n") {
            Self::open_png(file)
        } else if let Some(chunks) = webp::chunks(file) {
            Self::open_webp(file, &chunks)
        } else {
            Self::open_wic(file)
        }?;
        if image.width == 0 || image.height == 0 || image.width as u64 * image.height as u64 > 1 << 29 {
            return Err("The image is too large".into());
        }
        if !(1..=8).contains(&image.orientation) {
            image.orientation = 1;
        }
        Ok(image)
    }

    fn open_png(file: &'a [u8]) -> Result<Image<'a>, String> {
        let reader = png_decoder(file).read_info().map_err(|_| UNSUPPORTED)?;
        let info = reader.info();
        if info.animation_control.is_some() {
            return Err(ANIMATED.into());
        }
        Ok(Image {
            file,
            format: Some(Format::Png),
            lossy: false,
            has_gain_map: false,
            depth: info.bit_depth as u32,
            orientation: info.exif_metadata.as_ref().and_then(|e| exif_orientation(e)).unwrap_or(1),
            width: info.width,
            height: info.height,
            codec: Codec::Png,
        })
    }

    fn open_webp(file: &'a [u8], chunks: &[webp::Chunk]) -> Result<Image<'a>, String> {
        if chunks.iter().any(|c| &c.0 == b"ANIM") {
            return Err(ANIMATED.into());
        }
        let (width, height, _) = webp::size(file).ok_or(UNSUPPORTED)?;
        let exif = chunks.iter().find(|c| &c.0 == b"EXIF").map(|c| c.1.strip_prefix(b"Exif\0\0").unwrap_or(c.1));
        Ok(Image {
            file,
            format: Some(Format::Webp),
            lossy: false, // same as the Mac app: a WebP may be either
            has_gain_map: false,
            depth: 8,
            orientation: exif.and_then(exif_orientation).unwrap_or(1),
            width,
            height,
            codec: Codec::Webp,
        })
    }

    fn open_wic(file: &'a [u8]) -> Result<Image<'a>, String> {
        let open = || unsafe {
            let factory = wic()?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(file)?;
            let decoder = factory.CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?;
            let frame = decoder.GetFrame(0)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            let depth = depth(&factory, &frame.GetPixelFormat()?).unwrap_or(8);
            windows::core::Result::Ok((decoder.GetContainerFormat()?, decoder.GetFrameCount()?, factory, frame, width, height, depth))
        };
        let (container, frames, factory, frame, width, height, depth) = open().map_err(|_| missing_codec(file).unwrap_or(UNSUPPORTED))?;
        if frames > 1 && container == GUID_ContainerFormatTiff {
            return Err("Multi-page TIFF isn't supported".into());
        }
        if frames > 1 && container == GUID_ContainerFormatGif {
            return Err(ANIMATED.into());
        }
        let jpg = container == GUID_ContainerFormatJpeg;
        let orientation = if jpg {
            jpg_exif(file).and_then(exif_orientation)
        } else if container == GUID_ContainerFormatTiff {
            exif_orientation(file) // EXIF is a TIFF header
        } else {
            None // the Windows HEIF decoder returns upright pixels
        };
        Ok(Image {
            file,
            format: jpg.then_some(Format::Jpg),
            lossy: jpg || file.get(4..8) == Some(b"ftyp"),
            has_gain_map: jpg && (contains(file, b"hdrgm:") || contains(file, b"hdrgainmap")),
            depth,
            orientation: orientation.unwrap_or(1),
            width,
            height,
            codec: Codec::Wic(factory, frame),
        })
    }

    pub fn decode(&self) -> Result<Pixels, String> {
        let pixels = match &self.codec {
            Codec::Png => decode_png(self.file),
            Codec::Webp => decode_webp(self.file),
            Codec::Wic(factory, frame) => decode_wic(factory, frame, self.width, self.height).ok(),
        };
        let pixels = pixels.ok_or_else(|| missing_codec(self.file).unwrap_or("Can't decode the image"))?;
        Ok(pixels.upright(self.orientation))
    }
}

fn png_decoder(file: &[u8]) -> png::Decoder<Cursor<&[u8]>> {
    let mut d = png::Decoder::new_with_limits(Cursor::new(file), png::Limits { bytes: usize::MAX });
    // Everything becomes 8-bit gray or RGB, with alpha.
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    d
}

fn decode_png(file: &[u8]) -> Option<Pixels> {
    let mut reader = png_decoder(file).read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    data.truncate(frame.buffer_size());
    if frame.color_type == png::ColorType::GrayscaleAlpha {
        data = data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
    }
    let icc = reader.info().icc_profile.as_deref().map(clean_icc).unwrap_or_default();
    Some(Pixels { width: frame.width, height: frame.height, data, icc })
}

fn decode_webp(file: &[u8]) -> Option<Pixels> {
    let (data, width, height) = webp::decode(file)?;
    let icc = webp::chunks(file)?.iter().find(|c| &c.0 == b"ICCP").map(|c| clean_icc(c.1)).unwrap_or_default();
    Some(Pixels { width, height, data, icc })
}

fn is_rgb(icc: &[u8]) -> bool {
    icc.get(16..20) == Some(b"RGB ")
}

/// Drops profiles that only say sRGB, and those that don't describe RGB pixels.
fn clean_icc(icc: &[u8]) -> Vec<u8> {
    let srgb = contains(icc, b"sRGB IEC61966") || contains(icc, b"s\0R\0G\0B\0 \0I\0E\0C\0");
    if is_rgb(icc) && !srgb { icc.to_vec() } else { vec![] }
}

fn depth(factory: &IWICImagingFactory, format: &GUID) -> windows::core::Result<u32> {
    if *format == GUID_WICPixelFormat32bppBGR {
        return Ok(8); // the fourth byte is unused
    }
    unsafe {
        let info: IWICPixelFormatInfo = factory.CreateComponentInfo(format)?.cast()?;
        Ok(info.GetBitsPerPixel()? / info.GetChannelCount()?.max(1))
    }
}

fn decode_wic(factory: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, width: u32, height: u32) -> windows::core::Result<Pixels> {
    let mut data = vec![0; width as usize * height as usize * 4];
    let profile = icc_profile(factory, frame).ok().flatten();
    let mut icc = vec![];
    unsafe {
        // CMYK and gray profiles can't describe the RGB output: convert those to sRGB.
        if let Some((context, bytes)) = &profile {
            icc = clean_icc(bytes);
            if !is_rgb(bytes) {
                let mut to_srgb = || {
                    let srgb = factory.CreateColorContext()?;
                    srgb.InitializeFromExifColorSpace(1)?;
                    let transform = factory.CreateColorTransformer()?;
                    transform.Initialize(frame, context, &srgb, &GUID_WICPixelFormat32bppBGRA)?;
                    transform.CopyPixels(null(), width * 4, &mut data)
                };
                if to_srgb().is_ok() {
                    data.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                    return Ok(Pixels { width, height, data, icc });
                }
            }
        }
        convert(factory, frame, &GUID_WICPixelFormat32bppRGBA)?.CopyPixels(null(), width * 4, &mut data)?;
    }
    Ok(Pixels { width, height, data, icc })
}

fn icc_profile(factory: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> windows::core::Result<Option<(IWICColorContext, Vec<u8>)>> {
    unsafe {
        // Asking for a size needs a null pointer, which the safe wrappers can't pass.
        let mut count = 0;
        (frame.vtable().GetColorContexts)(frame.as_raw(), 0, null_mut(), &mut count).ok()?;
        let mut contexts = (0..count).map(|_| factory.CreateColorContext().map(Some)).collect::<Result<Vec<_>, _>>()?;
        frame.GetColorContexts(&mut contexts, &mut count)?;
        for context in contexts.into_iter().flatten() {
            if context.GetType()? != WICColorContextProfile {
                continue;
            }
            let mut len = 0;
            (context.vtable().GetProfileBytes)(context.as_raw(), 0, null_mut(), &mut len).ok()?;
            let mut bytes = vec![0; len as usize];
            context.GetProfileBytes(&mut bytes, &mut len)?;
            return Ok(Some((context, bytes)));
        }
        Ok(None)
    }
}

fn convert(factory: &IWICImagingFactory, source: &IWICBitmapSource, format: &GUID) -> windows::core::Result<IWICFormatConverter> {
    unsafe {
        let c = factory.CreateFormatConverter()?;
        c.Initialize(source, format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        Ok(c)
    }
}

/// The TIFF block inside a JPG's EXIF segment.
fn jpg_exif(file: &[u8]) -> Option<&[u8]> {
    let mut i = 2;
    while file.get(i) == Some(&0xFF) {
        let marker = *file.get(i + 1)?;
        if marker == 0xFF {
            i += 1; // padding
            continue;
        }
        if marker == 0xDA {
            return None; // pixels start here
        }
        let len = u16::from_be_bytes([*file.get(i + 2)?, *file.get(i + 3)?]) as usize;
        let body = file.get(i + 4..i + 2 + len)?;
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            return Some(&body[6..]);
        }
        i += 2 + len;
    }
    None
}

/// Finds the orientation tag in a TIFF block.
fn exif_orientation(t: &[u8]) -> Option<u8> {
    let big = match t.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let short = |i: usize| t.get(i..i + 2).map(|b| if big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) });
    let long = |i: usize| Some(if big { (short(i)? as usize) << 16 | short(i + 2)? as usize } else { (short(i + 2)? as usize) << 16 | short(i)? as usize });
    let start = long(4)?;
    (0..short(start)? as usize)
        .map(|n| start + 2 + n * 12)
        .find(|&entry| short(entry) == Some(0x0112))
        .and_then(|entry| short(entry + 8))
        .map(|o| o as u8)
}

impl Pixels {
    pub fn has_alpha(&self) -> bool {
        self.data.chunks_exact(4).any(|p| p[3] != 255)
    }

    /// Applies an EXIF orientation.
    pub fn upright(self, orientation: u8) -> Pixels {
        if !(2..=8).contains(&orientation) {
            return self;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let (out_w, out_h) = if orientation >= 5 { (h, w) } else { (w, h) };
        let mut data = Vec::with_capacity(self.data.len());
        for y in 0..out_h {
            for x in 0..out_w {
                let (sx, sy) = match orientation {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let i = (sy * w + sx) * 4;
                data.extend_from_slice(&self.data[i..i + 4]);
            }
        }
        Pixels { width: out_w as u32, height: out_h as u32, data, icc: self.icc }
    }

    /// Scales so the long edge is `edge`.
    pub fn resized(self, edge: u32) -> Result<Pixels, String> {
        let scale = edge as f64 / self.width.max(self.height) as f64;
        let side = |n: u32| ((n as f64 * scale).round() as u32).max(1);
        let (w, h) = (side(self.width), side(self.height));
        let run = || unsafe {
            let factory = wic()?;
            let source = factory.CreateBitmapFromMemory(self.width, self.height, &GUID_WICPixelFormat32bppRGBA, self.width * 4, &self.data)?;
            // Premultiplied while scaling, so transparent pixels don't bleed into edges.
            let premultiplied = convert(&factory, &source, &GUID_WICPixelFormat32bppPRGBA)?;
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&premultiplied, w, h, WICBitmapInterpolationModeHighQualityCubic)?;
            let mut data = vec![0; w as usize * h as usize * 4];
            convert(&factory, &scaler, &GUID_WICPixelFormat32bppRGBA)?.CopyPixels(null(), w * 4, &mut data)?;
            windows::core::Result::Ok(data)
        };
        let data = run().map_err(|_| "Can't resize the image")?;
        Ok(Pixels { width: w, height: h, data, icc: self.icc })
    }

    /// `quality` None = lossless (PNG and WebP only).
    pub fn encode(&self, format: Format, quality: Option<i32>) -> Option<Vec<u8>> {
        let run = |data: &[u8]| core_img::encode(format, data, self.width, self.height, quality.unwrap_or(-1), &self.icc);
        if format != Format::Jpg || !self.has_alpha() {
            return run(&self.data);
        }
        // JPG has no transparency: blend onto white.
        let mut flat = self.data.clone();
        for p in flat.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
            }
            p[3] = 255;
        }
        run(&flat)
    }
}
