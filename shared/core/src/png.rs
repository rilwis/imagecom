use oxipng::{BitDepth, ColorType, Options, RawImage, StripChunks};
use rgb::FromSlice;

fn options() -> Options {
    let mut o = Options::from_preset(2);
    // Everything that changes how pixels are displayed stays; the rest is metadata.
    o.strip = StripChunks::Keep(
        [*b"cICP", *b"iCCP", *b"sRGB", *b"gAMA", *b"cHRM", *b"mDCV", *b"cLLI", *b"pHYs", *b"acTL", *b"fcTL", *b"fdAT"]
            .into_iter()
            .collect(),
    );
    o
}

pub fn optimize(data: &[u8], exif: Option<Vec<u8>>) -> Option<Vec<u8>> {
    let mut out = oxipng::optimize_from_memory(data, &options()).ok()?;
    // When it can't shrink the file, oxipng returns it untouched, with its own eXIf.
    if let Some(exif) = exif.filter(|_| out.len() < data.len()) {
        const AFTER_IHDR: usize = 33;
        out.splice(AFTER_IHDR..AFTER_IHDR, chunk(b"eXIf", &exif));
    }
    Some(out)
}

pub fn encode(rgba: &[u8], w: u32, h: u32, quality: i32, icc: &[u8]) -> Option<Vec<u8>> {
    let mut raw = if quality < 0 {
        RawImage::new(w, h, ColorType::RGBA, BitDepth::Eight, rgba.to_vec()).ok()?
    } else {
        let mut attr = imagequant::new();
        attr.set_quality(0, quality.clamp(1, 100) as u8).ok()?;
        attr.set_speed(4).ok()?;
        let mut img = attr.new_image_borrowed(rgba.as_rgba(), w as usize, h as usize, 0.0).ok()?;
        let mut res = attr.quantize(&mut img).ok()?;
        res.set_dithering_level(1.0).ok()?;
        let (palette, indexes) = res.remapped(&mut img).ok()?;
        RawImage::new(w, h, ColorType::Indexed { palette }, BitDepth::Eight, indexes).ok()?
    };
    if !icc.is_empty() {
        raw.add_icc_profile(icc);
    }
    raw.create_optimized_png(&options()).ok()
}

fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = (data.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(name);
    v.extend_from_slice(data);
    let crc = libdeflater::crc32(&v[4..]);
    v.extend_from_slice(&crc.to_be_bytes());
    v
}
