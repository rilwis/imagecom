//! The rules: what to try, what to keep, and where to write it. Mirrors app/Compressor.swift.

use crate::image::Image;
use crate::shell;
use core_img::{optimize, Format};
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::windows::fs::{FileTimesExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Offered long edges. Folder drops recognize this app's outputs by them, so keep retired sizes in mind.
pub const SIZES: [u32; 5] = [1920, 1600, 1280, 1024, 800];
pub const EXTENSIONS: [&str; 11] = ["png", "jpg", "jpeg", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp", "gif"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Lossless,
    Lossy,
    Both,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub mode: Mode,
    /// Long edge in pixels, None = original size.
    pub size: Option<u32>,
    pub quality: i32,
}

#[derive(Clone, Debug)]
pub struct Output {
    pub path: PathBuf,
    pub bytes: usize,
    pub replaced_original: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub original_bytes: usize,
    pub lossless: Option<Output>,
    pub lossy: Option<Output>,
    pub note: String,
}

impl Report {
    pub fn outputs(&self) -> impl Iterator<Item = &Output> {
        self.lossless.iter().chain(&self.lossy)
    }
}

fn extension(f: Format) -> &'static str {
    match f {
        Format::Png => "png",
        Format::Jpg => "jpg",
        Format::Webp => "webp",
    }
}

/// Writes the smallest result per mode. `previous` is an earlier run on the same image: the files it
/// created go to the Recycle Bin once the new results are ready. `reserve` is told the pixel count
/// before the memory-hungry part, and what it returns is held until the end.
pub fn process<T>(input: &Path, settings: Settings, previous: Option<&Report>, reserve: impl FnOnce(u64) -> T) -> Result<Report, String> {
    let path = &resolve(input);
    let file = fs::read(path).map_err(|_| "Can't read the file")?;
    let image = Image::open(&file)?;
    let _reserved = reserve(image.width as u64 * image.height as u64);
    let size = settings.size.filter(|&s| image.width.max(image.height) > s);
    // Only decoded when some output needs pixels.
    let mut decoded = None;
    let mut pixels = || {
        if decoded.is_none() {
            let full = image.decode()?;
            decoded = Some(std::rc::Rc::new(match size {
                Some(s) => full.resized(s)?,
                None => full,
            }));
        }
        Ok::<_, String>(decoded.clone().unwrap())
    };
    let mut notes: Vec<String> = vec![];

    let mut lossless: Option<(Format, Vec<u8>)> = None;
    if settings.mode != Mode::Lossy {
        let mut candidates = vec![];
        if let (Some(format), None) = (image.format, size) {
            if image.has_gain_map {
                notes.push("Lossless skipped to keep HDR data".into());
            } else {
                candidates.push((format, optimize(format, &file, image.orientation).ok_or("Damaged image, can't compress")?));
            }
        }
        // Unresized pixels from a lossy format are practically always larger when stored losslessly.
        if image.lossy && size.is_none() {
            if image.format.is_none() {
                notes.push("Lossless skipped: source is already lossy".into());
            }
        } else if image.depth > 8 {
            if candidates.is_empty() {
                notes.push(format!("Lossless skipped: {}-bit image would lose color depth", image.depth));
            }
        } else {
            for f in [Format::Png, Format::Webp] {
                if size.is_some() || image.format != Some(f) {
                    candidates.push((f, pixels()?.encode(f, None).ok_or("Can't compress the image")?));
                }
            }
        }
        lossless = candidates.into_iter().min_by_key(|c| c.1.len());
    }
    // A lossless result in the source's own format and size replaces the original.
    let in_place = size.is_none() && lossless.as_ref().is_some_and(|l| Some(l.0) == image.format);
    if lossless.as_ref().is_some_and(|l| l.1.len() >= file.len()) {
        notes.push(if in_place { "Lossless: already optimized" } else { "Lossless: not smaller" }.into());
        lossless = None;
    }

    let mut lossy: Option<(Format, Vec<u8>)> = None;
    if settings.mode != Mode::Lossless {
        let px = pixels()?;
        let wanted: &[Format] = if px.has_alpha() { &[Format::Webp, Format::Png] } else { &[Format::Webp, Format::Jpg, Format::Png] };
        let best = wanted.iter().filter_map(|&f| Some((f, px.encode(f, Some(settings.quality))?))).min_by_key(|c| c.1.len());
        let best = best.ok_or("Can't compress the image")?;
        if best.1.len() < file.len().min(lossless.as_ref().map_or(usize::MAX, |l| l.1.len())) {
            lossy = Some(best);
        } else {
            notes.push("Lossy: not smaller".into());
        }
    }

    let stem = format!("{}-{}", path.file_stem().unwrap_or_default().to_string_lossy(), size.map_or("min".into(), |s| s.to_string()));
    for old in previous.iter().flat_map(|p| p.outputs()) {
        if !old.replaced_original && old.path.exists() {
            let _ = shell::recycle(&old.path);
        }
    }
    let mut report = Report { original_bytes: file.len(), ..Default::default() };
    if let Some((format, data)) = &lossless {
        let target = if in_place {
            replace(path, data)?;
            path.clone()
        } else {
            let same = lossy.as_ref().is_some_and(|l| l.0 == *format);
            write_new(data, path, &if same { format!("{stem}-lossless") } else { stem.clone() }, *format)?
        };
        report.lossless = Some(Output { path: target, bytes: data.len(), replaced_original: in_place });
    }
    if let Some((format, data)) = &lossy {
        report.lossy = Some(Output { path: write_new(data, path, &stem, *format)?, bytes: data.len(), replaced_original: false });
    }
    // The file on disk is already the lossless version from the earlier run.
    if let Some(previous) = previous {
        if let Some(kept) = previous.lossless.as_ref().filter(|l| l.replaced_original) {
            report.original_bytes = previous.original_bytes;
            report.lossless.get_or_insert_with(|| kept.clone());
        }
    }
    report.note = notes.join(" · ");
    Ok(report)
}

/// Follows a symbolic link, so the link itself is never replaced.
fn resolve(path: &Path) -> PathBuf {
    if !path.is_symlink() {
        return path.into();
    }
    let real = fs::canonicalize(path).unwrap_or(path.into());
    // The shell doesn't understand \\?\C:\...
    match real.to_string_lossy().strip_prefix(r"\\?\") {
        Some(p) if p.as_bytes().get(1) == Some(&b':') => p.into(),
        _ => real.clone(),
    }
}

/// The original goes to the Recycle Bin first; if that isn't possible nothing is overwritten.
fn replace(path: &Path, data: &[u8]) -> Result<(), String> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let temp = path.with_file_name(format!(".imagecom-{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let write = || {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        f.write_all(data)?;
        if let Ok(created) = fs::metadata(path).and_then(|m| m.created()) {
            let _ = f.set_times(fs::FileTimes::new().set_created(created));
        }
        Ok::<_, std::io::Error>(())
    };
    if write().is_err() {
        let _ = fs::remove_file(&temp);
        return Err("Can't write to this folder".into());
    }
    if shell::recycle(path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("Not replaced: can't move the original to the Recycle Bin".into());
    }
    // `temp` is kept on failure: it is the only copy left in the folder.
    fs::rename(&temp, path).map_err(|_| format!("Can't rename {}. The original is in the Recycle Bin", temp.display()))
}

/// Never overwrites: adds -2, -3... until the name is free.
fn write_new(data: &[u8], source: &Path, stem: &str, format: Format) -> Result<PathBuf, String> {
    for i in 1.. {
        let number = if i == 1 { String::new() } else { format!("-{i}") };
        let path = source.with_file_name(format!("{stem}{number}.{}", extension(format)));
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                if f.write_all(data).is_ok() {
                    return Ok(path);
                }
                drop(f);
                let _ = fs::remove_file(&path);
                return Err("Can't write to this folder".into());
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Can't write to this folder".into()),
        }
    }
    unreachable!()
}

/// Expands folders. Inside folders, skips this app's own outputs so a second drop doesn't re-compress them.
pub fn collect(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut files = vec![];
    for path in paths {
        if !path.is_dir() {
            files.push(path);
            continue;
        }
        let mut found = vec![];
        scan(&path, &mut found);
        let stems: HashSet<String> = found.iter().map(|p| key(&p.with_extension(""))).collect();
        found.retain(|p| !source_stems(&key(&p.with_extension(""))).iter().any(|s| stems.contains(s)));
        found.sort();
        files.append(&mut found);
    }
    let mut seen = HashSet::new();
    files.retain(|p| seen.insert(key(p)));
    files
}

/// File names on Windows ignore case.
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn scan(folder: &Path, found: &mut Vec<PathBuf>) {
    const HIDDEN: u32 = 0x2;
    const LINK: u32 = 0x400;
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, Ok(meta)) = (entry.path(), entry.metadata()) else { continue };
        if meta.file_attributes() & HIDDEN != 0 || entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if meta.is_dir() && meta.file_attributes() & LINK == 0 {
            scan(&path, found);
        } else if !meta.is_dir() && path.extension().is_some_and(|e| EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())) {
            found.push(path);
        }
    }
}

/// The names `stem` could have been made from: photo-1280-lossless-2 → photo.
fn source_stems(stem: &str) -> Vec<String> {
    let unnumbered = stem.rsplit_once('-').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|(s, _)| s);
    [Some(stem), unnumbered]
        .into_iter()
        .flatten()
        .map(|s| s.strip_suffix("-lossless").unwrap_or(s))
        .filter_map(|s| s.rsplit_once('-'))
        .filter(|(_, suffix)| *suffix == "min" || SIZES.iter().any(|n| n.to_string() == *suffix))
        .map(|(s, _)| s.to_string())
        .collect()
}
