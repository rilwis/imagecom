use mozjpeg_sys as _; // only links libjpeg, used from jpeg.c

mod png;
mod webp;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice::from_raw_parts;

extern "C" {
    fn icj_optimize(data: *const u8, len: usize, exif: *const u8, exif_len: u32, out: *mut *mut u8, out_len: *mut libc::c_ulong) -> i32;
    fn icj_encode(rgba: *const u8, w: u32, h: u32, quality: i32, icc: *const u8, icc_len: usize, out: *mut *mut u8, out_len: *mut libc::c_ulong) -> i32;
}

#[repr(C)]
pub struct Buf {
    ptr: *mut u8,
    len: usize,
}

fn run(f: impl FnOnce() -> Option<Vec<u8>>) -> Buf {
    match catch_unwind(AssertUnwindSafe(f)).ok().flatten() {
        Some(v) => {
            let b = Box::leak(v.into_boxed_slice());
            Buf { ptr: b.as_mut_ptr(), len: b.len() }
        }
        None => Buf { ptr: std::ptr::null_mut(), len: 0 },
    }
}

unsafe fn bytes<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if p.is_null() || len == 0 { &[] } else { from_raw_parts(p, len) }
}

/// Minimal EXIF (TIFF) block holding only the orientation tag. None when upright.
fn orientation_exif(o: u8) -> Option<Vec<u8>> {
    (2..=8).contains(&o).then(|| {
        vec![b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, o, 0, 0, 0, 0, 0, 0]
    })
}

fn jpeg(f: impl FnOnce(*mut *mut u8, *mut libc::c_ulong) -> i32) -> Option<Vec<u8>> {
    let (mut out, mut len) = (std::ptr::null_mut(), 0);
    let ok = f(&mut out, &mut len) == 1;
    let v = (ok && !out.is_null()).then(|| unsafe { from_raw_parts(out, len as usize) }.to_vec());
    unsafe { libc::free(out.cast()) };
    v
}

#[no_mangle]
pub unsafe extern "C" fn ic_free(b: Buf) {
    if !b.ptr.is_null() {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(b.ptr, b.len)));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ic_optimize_png(p: *const u8, len: usize, o: u8) -> Buf {
    run(|| png::optimize(bytes(p, len), orientation_exif(o)))
}

#[no_mangle]
pub unsafe extern "C" fn ic_optimize_webp(p: *const u8, len: usize, o: u8) -> Buf {
    run(|| webp::optimize(bytes(p, len), orientation_exif(o)))
}

#[no_mangle]
pub unsafe extern "C" fn ic_optimize_jpg(p: *const u8, len: usize, o: u8) -> Buf {
    run(|| {
        let exif = orientation_exif(o).map(|t| [b"Exif\0\0".as_slice(), &t].concat()).unwrap_or_default();
        jpeg(|out, n| icj_optimize(p, len, exif.as_ptr(), exif.len() as u32, out, n))
    })
}

#[no_mangle]
pub unsafe extern "C" fn ic_encode_jpg(p: *const u8, w: u32, h: u32, q: i32, icc: *const u8, icc_len: usize) -> Buf {
    run(|| jpeg(|out, n| icj_encode(p, w, h, q, icc, icc_len, out, n)))
}

#[no_mangle]
pub unsafe extern "C" fn ic_encode_png(p: *const u8, w: u32, h: u32, q: i32, icc: *const u8, icc_len: usize) -> Buf {
    run(|| png::encode(bytes(p, w as usize * h as usize * 4), w, h, q, bytes(icc, icc_len)))
}

#[no_mangle]
pub unsafe extern "C" fn ic_encode_webp(p: *const u8, w: u32, h: u32, q: i32, icc: *const u8, icc_len: usize) -> Buf {
    run(|| {
        let image = webp::encode(bytes(p, w as usize * h as usize * 4), w, h, q)?;
        webp::rebuild(&image, Some(bytes(icc, icc_len)), None)
    })
}

#[no_mangle]
pub unsafe extern "C" fn ic_decode_webp(p: *const u8, len: usize, w: *mut u32, h: *mut u32) -> Buf {
    run(|| {
        let (px, pw, ph) = webp::decode(bytes(p, len))?;
        *w = pw;
        *h = ph;
        Some(px)
    })
}
