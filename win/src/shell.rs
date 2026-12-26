//! Recycle Bin, Explorer, file dialog and registry.

use std::path::{Path, PathBuf};
use windows::core::{implement, w, Error, Ref, Result, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{MESSAGEBOX_RESULT, SW_SHOWNORMAL};

/// Cancels a delete that would be permanent, such as on a network drive.
#[implement(IFileOperationProgressSink)]
struct OnlyRecycle;

impl IFileOperationProgressSink_Impl for OnlyRecycle_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 { Ok(()) } else { Err(Error::from_hresult(E_ABORT)) }
    }
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// Moves a file to the Recycle Bin. Fails, leaving the file alone, where there is none.
/// The calling thread must be a single-threaded COM apartment.
pub fn recycle(path: &Path) -> Result<()> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let sink: IFileOperationProgressSink = OnlyRecycle.into();
        op.DeleteItem(&item, &sink)?;
        op.PerformOperations()?;
        if op.GetAnyOperationsAborted()?.as_bool() || path.exists() {
            return Err(Error::from_hresult(E_ABORT));
        }
        Ok(())
    }
}

/// Selects files of one folder in Explorer.
pub fn reveal(files: &[&Path]) {
    let Some(folder) = files.first().and_then(|f| f.parent()) else { return };
    unsafe {
        let ids = |p: &Path| ILCreateFromPathW(&HSTRING::from(p));
        let parent = ids(folder);
        let items: Vec<*mut ITEMIDLIST> = files.iter().map(|f| ids(f)).filter(|i| !i.is_null()).collect();
        if !parent.is_null() {
            let list: Vec<*const ITEMIDLIST> = items.iter().map(|i| *i as *const _).collect();
            let _ = SHOpenFolderAndSelectItems(parent, Some(&list), 0);
        }
        for i in items.into_iter().chain([parent]) {
            ILFree(Some(i));
        }
    }
}

pub fn open(target: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
}

/// A message box that can hold links, written as `<a href="https://…">text</a>`. Returns the id of the clicked button.
pub fn show(owner: HWND, title: PCWSTR, heading: &str, text: &str, buttons: TASKDIALOG_COMMON_BUTTON_FLAGS, default: MESSAGEBOX_RESULT) -> MESSAGEBOX_RESULT {
    unsafe extern "system" fn clicked(_: HWND, message: u32, _: WPARAM, link: LPARAM, _: isize) -> HRESULT {
        if message == TDN_HYPERLINK_CLICKED.0 as u32 {
            open(&PCWSTR(link.0 as _).to_string().unwrap_or_default());
        }
        S_OK
    }
    let (heading, text) = (HSTRING::from(heading), HSTRING::from(text));
    let mut button = 0;
    unsafe {
        let config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: owner,
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            dwFlags: TDF_ENABLE_HYPERLINKS | TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
            dwCommonButtons: buttons,
            pszWindowTitle: title,
            Anonymous1: TASKDIALOGCONFIG_0 { pszMainIcon: PCWSTR(1 as _) }, // the app's icon
            pszMainInstruction: PCWSTR(heading.as_ptr()),
            pszContent: PCWSTR(text.as_ptr()),
            nDefaultButton: default.0,
            pfCallback: Some(clicked),
            ..Default::default()
        };
        let _ = TaskDialogIndirect(&config, Some(&mut button), None, None);
    }
    MESSAGEBOX_RESULT(button)
}

/// The copyright from Info.plist, with its second line as a link.
pub fn copyright() -> String {
    let notice = include_str!(concat!(env!("OUT_DIR"), "/copyright.txt"));
    match notice.split_once('\n') {
        Some((name, site)) => format!("{name}\n<a href=\"https://{site}\">{site}</a>"),
        None => notice.into(),
    }
}

pub fn choose_images(owner: HWND) -> Result<Vec<PathBuf>> {
    let pattern = crate::compress::EXTENSIONS.map(|e| format!("*.{e}")).join(";");
    let pattern = HSTRING::from(pattern);
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Images"), pszSpec: PCWSTR(pattern.as_ptr()) }])?;
        dialog.Show(Some(owner))?;
        let list = dialog.GetResults()?;
        (0..list.GetCount()?).map(|i| Ok(text(list.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?).into())).collect()
    }
}

/// Copies and frees a string the shell allocated.
unsafe fn text(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

const KEY: PCWSTR = w!("Software\\Imagecom");

pub fn load(name: PCWSTR) -> Option<u32> {
    load_from(KEY, name)
}

pub fn load_from(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut value, mut len) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as _), Some(&mut len)) }.is_ok().then_some(value)
}

pub fn save(name: PCWSTR, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_DWORD.0, Some(&value as *const u32 as _), 4);
    }
}
