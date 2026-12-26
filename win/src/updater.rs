//! Keeps the app up to date without the user doing anything: asks GitHub once a day, downloads and
//! verifies in the background, then installs when the app quits or has been left unused for a while.
//! Mirrors mac/Sources/Core/Updater.swift, except that Windows has no signature to compare, so the exe ends
//! with an ECDSA signature made with a key that never leaves the developer's machine.

use crate::shell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::{w, HSTRING};
use windows::Win32::Networking::WinInet::*;
use windows::Win32::Security::Cryptography::*;

pub const VERSION: &str = env!("IMAGECOM_VERSION");
pub const PAGE: &str = "https://github.com/rilwis/imagecom/releases/latest";
/// Tells the new version to start behind other windows.
pub const BACKGROUND: &str = "--background";
const PUBLIC_KEY: &[u8; 64] = include_bytes!(concat!(env!("OUT_DIR"), "/update-key.bin"));
const DAY: u32 = 86_400;
/// Set only when building the update test, which also shortens the wait.
const TEST_FEED: Option<&str> = option_env!("IMAGECOM_FEED");

#[derive(Default)]
struct State {
    checking: bool,
    /// Verified and waiting to replace the running app.
    ready: Option<PathBuf>,
    /// Version that couldn't be installed automatically, so the window offers a button.
    failed: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State { checking: false, ready: None, failed: None });

pub fn failed() -> Option<String> {
    STATE.lock().unwrap().failed.clone()
}

pub fn is_ready() -> bool {
    STATE.lock().unwrap().ready.is_some()
}

pub fn unused_time() -> Duration {
    Duration::from_secs(if TEST_FEED.is_some() { 5 } else { 30 * 60 })
}

pub fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| v.split('.').map(|n| n.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut a, mut b) = (parse(a), parse(b));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

/// Removes what the previous version left behind.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let prefix = format!("{}.", exe.file_name().unwrap_or_default().to_string_lossy());
    for entry in exe.parent().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(&prefix).is_some_and(|rest| rest.ends_with(".old") || rest.ends_with(".new")) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Call often. Asks GitHub at most once an hour, and once a day after a success.
pub fn check_if_due(changed: impl FnOnce() + Send + 'static) {
    static LAST_TRY: Mutex<Option<Instant>> = Mutex::new(None);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    let last = shell::load(w!("LastUpdateCheck")).unwrap_or(0);
    if TEST_FEED.is_none() && now.abs_diff(last) < DAY {
        return;
    }
    let mut last_try = LAST_TRY.lock().unwrap();
    if last_try.is_some_and(|t| t.elapsed() < Duration::from_secs(3600)) {
        return;
    }
    *last_try = Some(Instant::now());
    std::thread::spawn(move || {
        if check().is_ok() {
            shell::save(w!("LastUpdateCheck"), now);
        }
        changed();
    });
}

/// Finds, downloads and verifies a newer version.
pub fn check() -> Result<(), String> {
    {
        let mut state = STATE.lock().unwrap();
        if state.checking || state.ready.is_some() {
            return Ok(());
        }
        state.checking = true;
    }
    let result = find().and_then(|version| {
        if !is_newer(&version, VERSION) {
            return Ok(None);
        }
        fetch(&version).map(Some).inspect_err(|_| STATE.lock().unwrap().failed = Some(version))
    });
    let mut state = STATE.lock().unwrap();
    state.checking = false;
    if let Some(new) = result? {
        state.ready = Some(new);
        state.failed = None;
    }
    Ok(())
}

fn find() -> Result<String, String> {
    let url = TEST_FEED.map_or("https://api.github.com/repos/rilwis/imagecom/releases/latest".into(), |f| format!("{f}/latest"));
    let json = String::from_utf8_lossy(&get(&url, 1 << 20)?).into_owned();
    let version = json.split("\"tag_name\"").nth(1).and_then(|s| s.split('"').nth(1)).unwrap_or_default();
    let valid = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    valid.then(|| version.into()).ok_or("GitHub's answer wasn't understood.".into())
}

fn fetch(version: &str) -> Result<PathBuf, String> {
    let base = TEST_FEED.unwrap_or("https://github.com/rilwis/imagecom/releases/download");
    let exe = get(&format!("{base}/{version}/Imagecom.exe"), 64 << 20)?;
    if !verify(PUBLIC_KEY, version, &exe) {
        return Err("The download isn't signed by the developer.".into());
    }
    let new = beside("new")?;
    fs::write(&new, exe).map_err(|_| "Imagecom can't write to its own folder.")?;
    Ok(new)
}

/// A file next to the running exe, on the same drive so it can be renamed into place.
fn beside(extension: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(PathBuf::from(format!("{}.{}.{extension}", exe.display(), std::process::id())))
}

/// Puts the new version in place, if there is one. Windows lets a running exe be renamed.
pub fn replace_app() -> Result<bool, String> {
    let Some(new) = STATE.lock().unwrap().ready.take() else { return Ok(false) };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = beside("old")?;
    let swap = || {
        fs::rename(&exe, &old)?;
        fs::rename(&new, &exe).inspect_err(|_| {
            let _ = fs::rename(&old, &exe);
        })
    };
    swap().map(|_| true).map_err(|e| {
        let _ = fs::remove_file(&new);
        STATE.lock().unwrap().failed.get_or_insert("the latest version".into());
        e.to_string()
    })
}

/// Opens the new version.
pub fn reopen(exe: &Path, background: bool) {
    let _ = Command::new(exe).args(background.then_some(BACKGROUND)).spawn();
}

fn offline<E>(_: E) -> String {
    "Can't reach GitHub.".into()
}

fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    unsafe {
        let session = Handle::new(InternetOpenW(w!("Imagecom"), INTERNET_OPEN_TYPE_PRECONFIG.0, None, None, 0)).map_err(offline)?;
        let flags = INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_NO_UI | INTERNET_FLAG_NO_COOKIES;
        let request = Handle::new(InternetOpenUrlW(session.0, &HSTRING::from(url), None, flags, None)).map_err(offline)?;
        let (mut status, mut len) = (0u32, 4u32);
        HttpQueryInfoW(request.0, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, Some(&mut status as *mut u32 as _), &mut len, None).map_err(offline)?;
        if status != 200 {
            return Err(format!("GitHub answered with error {status}."));
        }
        let mut data = vec![];
        let mut chunk = [0u8; 16 << 10];
        loop {
            let mut read = 0;
            InternetReadFile(request.0, chunk.as_mut_ptr() as _, chunk.len() as u32, &mut read).map_err(offline)?;
            if read == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&chunk[..read as usize]);
            if data.len() > limit {
                return Err("The download is too large.".into());
            }
        }
    }
}

struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(h: *mut core::ffi::c_void) -> Result<Handle, ()> {
        if h.is_null() { Err(()) } else { Ok(Handle(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = InternetCloseHandle(self.0);
        }
    }
}

/// The last 64 bytes of the file are an ECDSA P-256 signature (r‖s) over the version and the rest of the file.
/// The version is part of what is signed, so an old genuine build can't pose as a new one. The key is x‖y.
pub fn verify(key: &[u8; 64], version: &str, file: &[u8]) -> bool {
    let Some((exe, signature)) = file.split_last_chunk::<64>() else { return false };
    let data = [version.as_bytes(), exe].concat();
    unsafe {
        let mut hash = [0u8; 32];
        if BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &data, &mut hash).is_err() {
            return false;
        }
        let mut blob = BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes().to_vec();
        blob.extend(32u32.to_le_bytes());
        blob.extend(key);
        let mut handle = BCRYPT_KEY_HANDLE::default();
        if BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut handle, &blob, 0).is_err() {
            return false;
        }
        let valid = BCryptVerifySignature(handle, None, &hash, signature, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        valid
    }
}
