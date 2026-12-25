use libwebp_sys::*;

const ICC: u8 = 0x20;
const ALPHA: u8 = 0x10;
const EXIF: u8 = 0x08;
const XMP: u8 = 0x04;

pub type Chunk<'a> = ([u8; 4], &'a [u8]);

/// None unless the file is a WebP.
pub fn chunks(d: &[u8]) -> Option<Vec<Chunk<'_>>> {
    if d.len() < 12 || &d[..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return None;
    }
    let (mut v, mut i) = (vec![], 12);
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().ok()?) as usize;
        v.push((d[i..i + 4].try_into().ok()?, d.get(i + 8..i + 8 + len)?));
        i += 8 + len + (len & 1);
    }
    Some(v)
}

fn push(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() & 1 == 1 {
        out.push(0);
    }
}

/// Rewrites the container without metadata. `icc`: None keeps the current profile, Some replaces it.
pub fn rebuild(d: &[u8], icc: Option<&[u8]>, exif: Option<&[u8]>) -> Option<Vec<u8>> {
    let all = chunks(d)?;
    let find = |n: &[u8; 4]| all.iter().find(|c| &c.0 == n).map(|c| c.1);
    let icc = icc.or_else(|| find(b"ICCP")).filter(|p| !p.is_empty());
    let mut body = vec![];
    if icc.is_some() || exif.is_some() || find(b"ANIM").is_some() || find(b"ALPH").is_some() {
        let mut x: Vec<u8> = match find(b"VP8X") {
            Some(x) if x.len() >= 10 => x[..10].to_vec(),
            _ => {
                let (w, h, alpha) = size(d)?;
                let mut x = vec![if alpha { ALPHA } else { 0 }, 0, 0, 0];
                x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
                x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
                x
            }
        };
        x[0] &= !(ICC | EXIF | XMP);
        x[0] |= if icc.is_some() { ICC } else { 0 } | if exif.is_some() { EXIF } else { 0 };
        push(&mut body, b"VP8X", &x);
        if let Some(p) = icc {
            push(&mut body, b"ICCP", p);
        }
    }
    for (name, data) in &all {
        if matches!(name, b"ANIM" | b"ANMF" | b"ALPH" | b"VP8 " | b"VP8L") {
            push(&mut body, name, data);
        }
    }
    if let Some(e) = exif {
        push(&mut body, b"EXIF", e);
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend(body);
    Some(out)
}

pub fn optimize(d: &[u8], exif: Option<Vec<u8>>) -> Option<Vec<u8>> {
    let exif = exif.as_deref();
    let stripped = rebuild(d, None, exif)?;
    let all = chunks(d)?;
    // Only lossless sources gain from re-encoding; lossy ones just lose their metadata.
    if !all.iter().any(|c| &c.0 == b"VP8L") {
        return Some(stripped);
    }
    let (px, w, h) = decode(d)?;
    let icc = all.iter().find(|c| &c.0 == b"ICCP").map_or(&[][..], |c| c.1);
    let again = rebuild(&encode(&px, w, h, -1)?, Some(icc), exif)?;
    Some(if again.len() < stripped.len() { again } else { stripped })
}

pub fn size(d: &[u8]) -> Option<(u32, u32, bool)> {
    unsafe {
        let mut f: WebPBitstreamFeatures = std::mem::zeroed();
        (WebPGetFeatures(d.as_ptr(), d.len(), &mut f) == VP8StatusCode::VP8_STATUS_OK)
            .then_some((f.width as u32, f.height as u32, f.has_alpha != 0))
    }
}

pub fn decode(d: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let (w, h, _) = size(d)?;
    let mut px = vec![0u8; w as usize * h as usize * 4];
    let p = unsafe { WebPDecodeRGBAInto(d.as_ptr(), d.len(), px.as_mut_ptr(), px.len(), w as i32 * 4) };
    (!p.is_null()).then_some((px, w, h))
}

/// quality < 0 = lossless.
pub fn encode(rgba: &[u8], w: u32, h: u32, quality: i32) -> Option<Vec<u8>> {
    unsafe {
        let mut c = WebPConfig::new().ok()?;
        if quality < 0 {
            WebPConfigLosslessPreset(&mut c, 6);
            c.exact = 1; // keep RGB under fully transparent pixels
        } else {
            c.quality = quality as f32;
            c.method = 6;
        }
        c.thread_level = 1;
        let mut pic = WebPPicture::new().ok()?;
        pic.use_argb = 1;
        pic.width = w as i32;
        pic.height = h as i32;
        let mut wr: WebPMemoryWriter = std::mem::zeroed();
        WebPMemoryWriterInit(&mut wr);
        pic.writer = Some(WebPMemoryWrite);
        pic.custom_ptr = (&mut wr as *mut WebPMemoryWriter).cast();
        let ok = WebPPictureImportRGBA(&mut pic, rgba.as_ptr(), w as i32 * 4) != 0 && WebPEncode(&c, &mut pic) != 0;
        WebPPictureFree(&mut pic);
        let out = ok.then(|| std::slice::from_raw_parts(wr.mem, wr.size).to_vec());
        WebPMemoryWriterClear(&mut wr);
        out
    }
}
