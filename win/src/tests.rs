//! Runs on Windows only: cargo test --release

use crate::compress::{collect, process, Mode, Settings};
use crate::image::{Image, Pixels};
use crate::{shell, updater};
use core_img::{optimize, Format};
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{Interface, GUID};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

const BOTH: Settings = Settings { mode: Mode::Both, size: None, quality: 80 };

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let path = std::env::temp_dir().join(format!("imagecom-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
    fn names(&self) -> Vec<String> {
        let mut n: Vec<_> = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        n.sort();
        n
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(path: &Path, settings: Settings) -> Result<crate::compress::Report, String> {
    process(path, settings, None, |_| ())
}

fn read(path: &Path) -> Pixels {
    let file = fs::read(path).unwrap();
    let image = Image::open(&file).unwrap();
    image.decode().unwrap()
}

/// Smooth photo-like content, with noise so formats behave realistically.
fn sample(w: u32, h: u32, alpha: bool) -> Pixels {
    let (mut rng, mut data) = (1u32, vec![]);
    for y in 0..h {
        for x in 0..w {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = rng >> 29;
            data.extend([(x * 240 / w + n) as u8, (y * 240 / h + n) as u8, ((x + y) * 240 / (w + h) + n) as u8]);
            data.push(if !alpha || x >= w / 2 { 255 } else if x < w / 4 { 0 } else { 128 });
        }
    }
    Pixels { width: w, height: h, data, icc: vec![] }
}

/// An unoptimized PNG.
fn plain_png(p: &Pixels) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, p.width, p.height);
    e.set_color(png::ColorType::Rgba);
    e.set_compression(png::Compression::Fast);
    e.write_header().unwrap().write_image_data(&p.data).unwrap();
    out
}

fn wic_encode(p: &Pixels, container: &GUID) -> Vec<u8> {
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let path = std::env::temp_dir().join(format!("imagecom-{}-{:x}.tmp", std::process::id(), container.data1));
        let stream = factory.CreateStream().unwrap();
        stream.InitializeFromFilename(&windows::core::HSTRING::from(path.as_path()), windows::Win32::Foundation::GENERIC_WRITE.0).unwrap();
        let encoder = factory.CreateEncoder(container, std::ptr::null()).unwrap();
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut()).unwrap();
        let frame = frame.unwrap();
        frame.Initialize(None).unwrap();
        let bitmap = factory.CreateBitmapFromMemory(p.width, p.height, &GUID_WICPixelFormat32bppRGBA, p.width * 4, &p.data).unwrap();
        let source: IWICBitmapSource = bitmap.cast().unwrap();
        frame.SetSize(p.width, p.height).unwrap();
        frame.WriteSource(&source, std::ptr::null()).unwrap();
        frame.Commit().unwrap();
        encoder.Commit().unwrap();
        drop((frame, encoder, stream));
        let data = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        data
    }
}

/// Red left, green top right, blue bottom right, turned by orientation 6: red on top, blue left, green right.
fn assert_turned(p: &Pixels) {
    assert!(p.height == p.width * 2, "{}x{}", p.width, p.height);
    let at = |x: u32, y: u32| {
        let i = ((y * p.height / 100) * p.width + x * p.width / 100) as usize * 4;
        let c = &p.data[i..i + 3];
        (0..3).max_by_key(|&k| c[k]).unwrap()
    };
    assert_eq!((at(50, 25), at(25, 75), at(75, 75)), (0, 2, 1));
}

#[test]
fn png_with_transparency() {
    let d = Folder::new("png");
    let px = sample(400, 300, true);
    let original = plain_png(&px);
    let f = d.file("a.png", &original);
    assert!(read(&f) == px);
    let r = run(&f, BOTH).unwrap();
    let (l, y) = (r.lossless.clone().unwrap(), r.lossy.clone().unwrap());
    assert!(l.bytes < original.len() && y.bytes < l.bytes);
    assert!(read(&l.path).data == px.data);
    assert!(read(&y.path).has_alpha() && y.path.extension().unwrap() != "jpg");
    if !l.replaced_original {
        assert!(fs::read(&f).unwrap() == original);
    }
    assert!(d.names().iter().all(|n| n.starts_with('a')), "{:?}", d.names());

    // Again with another quality: earlier files are replaced, not joined by more.
    let count = d.names().len();
    let again = process(&f, Settings { quality: 40, ..BOTH }, Some(&r), |_| ()).unwrap();
    assert_eq!(d.names().len(), count);
    assert!(again.lossy.unwrap().bytes < y.bytes);
    // Without the earlier report nothing is overwritten.
    run(&f, Settings { mode: Mode::Lossy, size: None, quality: 40 }).unwrap();
    assert!(d.names().iter().any(|n| n.starts_with("a-min-2.")), "{:?}", d.names());
    assert_eq!(collect(vec![d.0.clone()]), [f]);

    let shrunk = optimize(Format::Png, &original, 1).unwrap();
    assert!(read(&d.file("same.png", &shrunk)) == px);
    let lossy = px.encode(Format::Png, Some(80)).unwrap();
    assert!(read(&d.file("lossy.png", &lossy)).has_alpha());
}

#[test]
fn png_with_a_transparent_color() {
    let d = Folder::new("key");
    let px = read(&d.file("a.png", include_bytes!("../tests/fixtures/color-key.png")));
    assert_eq!((px.data[3], &px.data[8 * 4..9 * 4]), (0, &[0x10, 0x80, 0x20, 255][..]));
}

#[test]
fn jpg_turned_with_profile_and_gps() {
    let d = Folder::new("jpg");
    let original = include_bytes!("../tests/fixtures/turned-p3.jpg");
    let f = d.file("b.jpg", original);
    let created = fs::metadata(&f).unwrap().created().unwrap();
    let before = read(&f);
    assert!(!before.icc.is_empty());
    assert_turned(&before);
    let r = run(&f, BOTH).unwrap();
    let small = fs::read(&f).unwrap();
    assert!(r.lossless.as_ref().unwrap().replaced_original && small.len() < original.len());
    assert!(read(&f) == before, "same pixels, profile and orientation");
    assert!(!small.windows(4).any(|w| w == [0x88, 0x25, 0, 4]), "GPS tag removed");
    assert_eq!(fs::metadata(&f).unwrap().created().unwrap(), created);
    if let Some(y) = &r.lossy {
        assert_turned(&read(&y.path));
        assert!(read(&y.path).icc == before.icc);
    }
    let again = process(&f, BOTH, Some(&r), |_| ()).unwrap();
    assert!(again.lossless.unwrap().replaced_original && again.original_bytes == original.len());

    // Resizing never touches the original.
    let s = run(&f, Settings { size: Some(100), ..BOTH });
    let s = s.unwrap();
    assert!(fs::read(&f).unwrap() == small && s.outputs().all(|o| !o.replaced_original));
    for o in s.outputs() {
        let p = read(&o.path);
        assert_eq!((p.width, p.height), (50, 100));
        assert_turned(&p);
    }
}

#[test]
fn cmyk_jpg_becomes_srgb() {
    let d = Folder::new("cmyk");
    let p = read(&d.file("c.jpg", include_bytes!("../tests/fixtures/cmyk.jpg")));
    assert!(p.icc.is_empty());
    let at = |x: u32, y: u32| p.data[((y * p.width + x) * 4) as usize..][..3].to_vec();
    let (red, green, blue) = (at(80, 80), at(240, 40), at(240, 120));
    println!("cmyk: {red:?} {green:?} {blue:?}");
    assert!(red[0] > 150 && red[0] > red[1] + 80, "{red:?}");
    assert!(green[1] > green[0] + 40 && green[1] > green[2], "{green:?}");
    assert!(blue[2] > blue[0] + 20 && blue[2] > blue[1], "{blue:?}");
}

#[test]
fn every_orientation() {
    // 1 2 3
    // 4 5 6
    let p = Pixels { width: 3, height: 2, data: (1..=6).flat_map(|n| [n, 0, 0, 255]).collect(), icc: vec![] };
    let expected: [(u32, [u8; 6]); 8] = [
        (3, [1, 2, 3, 4, 5, 6]), (3, [3, 2, 1, 6, 5, 4]), (3, [6, 5, 4, 3, 2, 1]), (3, [4, 5, 6, 1, 2, 3]),
        (2, [1, 4, 2, 5, 3, 6]), (2, [4, 1, 5, 2, 6, 3]), (2, [6, 3, 5, 2, 4, 1]), (2, [3, 6, 2, 5, 1, 4]),
    ];
    for (o, (width, order)) in expected.iter().enumerate() {
        let t = p.clone().upright(o as u8 + 1);
        assert_eq!((t.width, t.data.chunks(4).map(|c| c[0]).collect::<Vec<_>>()), (*width, order.to_vec()), "orientation {}", o + 1);
    }
}

#[test]
fn webp() {
    let d = Folder::new("webp");
    let px = sample(300, 200, true);
    let lossless = px.encode(Format::Webp, None).unwrap();
    assert!(read(&d.file("l.webp", &lossless)).data == px.data);
    let lossy = px.encode(Format::Webp, Some(80)).unwrap();
    let before = read(&d.file("y.webp", &lossy));
    assert!(read(&d.file("z.webp", &optimize(Format::Webp, &lossy, 1).unwrap())) == before);
}

#[test]
fn transparent_becomes_white_in_jpg() {
    let d = Folder::new("white");
    let p = read(&d.file("w.jpg", &sample(200, 100, true).encode(Format::Jpg, Some(90)).unwrap()));
    assert!(p.data[..3].iter().all(|&c| c > 245), "{:?}", &p.data[..3]);
}

#[test]
fn tiff_and_bmp_make_new_files() {
    let d = Folder::new("others");
    let px = sample(500, 400, false);
    for (name, container) in [("t.tiff", GUID_ContainerFormatTiff), ("m.bmp", GUID_ContainerFormatBmp)] {
        let original = wic_encode(&px, &container);
        let f = d.file(name, &original);
        assert!(read(&f).data == px.data, "{name}");
        let r = run(&f, BOTH).unwrap();
        assert_eq!(r.outputs().count(), 2, "{name}: {}", r.note);
        assert!(r.outputs().all(|o| !o.replaced_original && o.bytes < original.len()));
        assert!(fs::read(&f).unwrap() == original);
        assert!(read(&r.lossless.unwrap().path).data == px.data, "{name}");
    }
}

#[test]
fn heic_works_or_says_what_to_install() {
    let d = Folder::new("heic");
    let original = include_bytes!("../tests/fixtures/turned.heic");
    let f = d.file("h.heic", original);
    match run(&f, Settings { mode: Mode::Lossy, ..BOTH }) {
        Ok(r) => {
            println!("this PC can open HEIC: {}", r.note);
            assert_turned(&read(&f));
        }
        Err(e) => assert!(e.contains("HEVC Video Extensions"), "{e}"),
    }
    assert!(fs::read(&f).unwrap() == original);
}

#[test]
fn bad_files_are_left_alone() {
    let d = Folder::new("bad");
    let junk = d.file("junk.png", b"not an image");
    assert!(run(&junk, BOTH).is_err());
    let full = sample(400, 300, false).encode(Format::Jpg, Some(95)).unwrap();
    let half = &full[..full.len() / 2];
    let cut = d.file("cut.jpg", half);
    assert!(run(&cut, Settings { mode: Mode::Lossless, ..BOTH }).is_err());
    assert!(fs::read(&cut).unwrap() == half);
    assert_eq!(d.names(), ["cut.jpg", "junk.png"]);
}

#[test]
fn recycle_bin() {
    let d = Folder::new("bin");
    let f = d.file("gone.txt", b"x");
    shell::recycle(&f).unwrap();
    assert!(!f.exists());

    // Network paths have no Recycle Bin: the original must survive.
    let original = include_bytes!("../tests/fixtures/turned-p3.jpg");
    let f = d.file("n.jpg", original);
    let network = PathBuf::from(format!(r"\\localhost\{}", f.to_string_lossy().replacen(':', "$", 1)));
    assert!(network.exists(), "{}", network.display());
    let e = run(&network, Settings { mode: Mode::Lossless, ..BOTH }).unwrap_err();
    assert!(e.contains("Recycle Bin"), "{e}");
    assert!(fs::read(&f).unwrap() == original);
    assert_eq!(d.names(), ["n.jpg"]);
}

#[test]
fn folders_skip_own_outputs() {
    let d = Folder::new("scan");
    for n in ["Photo.jpg", "photo-min.webp", "photo-1280-lossless-2.png", "trip-1280.jpg", "note.txt", ".hidden.png"] {
        d.file(n, b"");
    }
    let names: Vec<_> = collect(vec![d.0.clone(), d.0.join("Photo.jpg")]).iter().map(|p| crate::name(p)).collect();
    assert_eq!(names, ["Photo.jpg", "trip-1280.jpg"]);
}

#[test]
fn update_rules() {
    assert!(updater::is_newer("1.0.10", "1.0.9") && updater::is_newer("1.1", "1.0.9"));
    assert!(!updater::is_newer("1.0.1", "1.0.1") && !updater::is_newer("1.0", "1.0.0") && !updater::is_newer("1.0.1", "1.1.0"));
    // Made with the real key: ./sign.sh 1.2.3 on a file holding "hello".
    let (key, file) = (include_bytes!("../update-key.bin"), include_bytes!("../tests/fixtures/hello"));
    assert!(updater::verify(key, "1.2.3", file));
    assert!(!updater::verify(key, "1.2.4", file) && !updater::verify(key, "1.2.3", b"hello"));
    let mut changed = *file;
    changed[0] ^= 1;
    assert!(!updater::verify(key, "1.2.3", &changed));
}

#[test]
fn texts() {
    assert_eq!((crate::size_text(500), crate::size_text(98_765), crate::size_text(1_300_000)), ("500 bytes".into(), "96 KB".into(), "1.2 MB".into()));
    assert_eq!(crate::change(1_000_000, 1), "−99%");
}
