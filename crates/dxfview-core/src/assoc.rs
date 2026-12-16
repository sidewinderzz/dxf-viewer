//! "Open .dxf files with DXF Viewer": reads which app Windows currently uses, keeps DXF Viewer
//! registered for the running exe (also for portable copies), and opens Windows' own pickers.
//! Windows deliberately doesn't let apps change the default silently, so the last click is the
//! user's: "Always" in the Open-with picker, or "Set default" in Default Apps.

#[cfg(windows)]
mod ffi {
    pub const HKCU: isize = 0x8000_0001u32 as i32 as isize;
    pub const HKCR: isize = 0x8000_0000u32 as i32 as isize;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> i32;
        pub fn RegSetKeyValueW(key: isize, sub: *const u16, value: *const u16, ty: u32, data: *const u8, len: u32) -> i32;
    }
    #[repr(C)]
    pub struct OpenAsInfo {
        pub file: *const u16,
        pub class: *const u16,
        pub flags: u32,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn SHChangeNotify(event: i32, flags: u32, a: *const u8, b: *const u8);
        pub fn SHOpenWithDialog(hwnd: isize, info: *const OpenAsInfo) -> i32;
    }
}

pub const APP: &str = "DXF Viewer";
const EXE: &str = "DXFView.exe";

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
fn get(root: isize, sub: &str, value: &str) -> Option<String> {
    let (sub, value) = (wide(sub), wide(value));
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let v = if value.len() == 1 { std::ptr::null() } else { value.as_ptr() };
    // RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ (expanded)
    let r = unsafe { ffi::RegGetValueW(root, sub.as_ptr(), v, 0x2 | 0x4, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut len) };
    if r != 0 {
        return None;
    }
    let n = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
}

#[cfg(windows)]
fn set(sub: &str, value: &str, data: &str) -> bool {
    let (sub, value, data) = (wide(sub), wide(value), wide(data));
    let v = if value.len() == 1 { std::ptr::null() } else { value.as_ptr() };
    unsafe { ffi::RegSetKeyValueW(ffi::HKCU, sub.as_ptr(), v, 1, data.as_ptr() as *const u8, (data.len() * 2) as u32) == 0 }
}

/// Who opens `.ext` (e.g. ".dxf") right now.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub ours: bool,
    /// Friendly name of the current default ("" when none is chosen).
    pub current: String,
}

#[cfg(windows)]
pub fn status(ext: &str) -> Status {
    let base = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{ext}");
    let prog = get(ffi::HKCU, &format!(r"{base}\UserChoiceLatest\ProgId"), "ProgId")
        .or_else(|| get(ffi::HKCU, &format!(r"{base}\UserChoiceLatest"), "ProgId"))
        .or_else(|| get(ffi::HKCU, &format!(r"{base}\UserChoice"), "ProgId"))
        .or_else(|| get(ffi::HKCR, ext, ""))
        .unwrap_or_default();
    let ours = prog.eq_ignore_ascii_case(&format!("DXFViewer{ext}")) || prog.eq_ignore_ascii_case(&format!(r"Applications\{EXE}"));
    let current = if ours { APP.to_string() } else { friendly(&prog) };
    Status { ours, current }
}

#[cfg(windows)]
fn friendly(prog: &str) -> String {
    if prog.is_empty() {
        return String::new();
    }
    if let Some(exe) = prog.strip_prefix(r"Applications\") {
        if let Some(n) = get(ffi::HKCR, prog, "FriendlyAppName") {
            return n;
        }
        return exe.trim_end_matches(".exe").to_string();
    }
    let cmd = get(ffi::HKCR, &format!(r"{prog}\shell\open\command"), "").unwrap_or_default();
    let exe = cmd.trim_start_matches('"').split(".exe").next().unwrap_or("").rsplit(['\\', '/']).next().unwrap_or("").to_string();
    match exe.to_ascii_lowercase().as_str() {
        "dwgviewr" => "DWG TrueView".into(),
        "acad" => "AutoCAD".into(),
        "" => prog.to_string(),
        _ => exe,
    }
}

/// Makes sure Windows knows DXF Viewer (at the running exe's path) can open .dxf and .dwg, the
/// same keys the installer writes. Cheap and idempotent; only writes when something differs.
#[cfg(windows)]
pub fn register() {
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let open = format!("\"{exe}\" \"%1\"");
    let classes = r"Software\Classes";
    let mut changed = false;
    let mut put = |sub: &str, value: &str, data: &str| {
        if get(ffi::HKCU, sub, value).as_deref() != Some(data) {
            changed |= set(sub, value, data);
        }
    };
    for (ext, icon, kind) in [(".dxf", 0, "DXF drawing"), (".dwg", 1, "DWG drawing")] {
        let prog = format!("DXFViewer{ext}");
        put(&format!(r"{classes}\{prog}"), "", kind);
        put(&format!(r"{classes}\{prog}\DefaultIcon"), "", &format!("\"{exe}\",{icon}"));
        put(&format!(r"{classes}\{prog}\shell\open\command"), "", &open);
        put(&format!(r"{classes}\{ext}\OpenWithProgids"), &prog, "");
        put(r"Software\DXFViewer\Capabilities\FileAssociations", ext, &prog);
        put(&format!(r"{classes}\Applications\{EXE}\SupportedTypes"), ext, "");
    }
    put(&format!(r"{classes}\Applications\{EXE}"), "FriendlyAppName", APP);
    put(&format!(r"{classes}\Applications\{EXE}\shell\open\command"), "", &open);
    put(r"Software\DXFViewer\Capabilities", "ApplicationName", APP);
    put(r"Software\DXFViewer\Capabilities", "ApplicationDescription", "Fast DXF/DWG viewer with measuring");
    put(r"Software\DXFViewer\Capabilities", "ApplicationIcon", &format!("\"{exe}\",0"));
    put(r"Software\RegisteredApplications", APP, r"Software\DXFViewer\Capabilities");
    if changed {
        unsafe { ffi::SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null()) };
    }
}

/// Windows' "How do you want to open .dxf files?" picker with an "Always" button. Blocks until
/// closed, so call it off the UI thread. `sample` is any .dxf file (the picker needs one).
#[cfg(windows)]
pub fn open_with_picker(sample: &std::path::Path) {
    let file = wide(&sample.display().to_string());
    // OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT: offer "Always use this app".
    let info = ffi::OpenAsInfo { file: file.as_ptr(), class: std::ptr::null(), flags: 0x1 | 0x2 };
    unsafe { ffi::SHOpenWithDialog(0, &info) };
}

/// Windows' "Open with" picker that opens the file in the chosen program (once; it doesn't
/// change the default). Blocks until closed, so call it off the UI thread.
#[cfg(windows)]
pub fn open_with(file: &std::path::Path) {
    let file = wide(&file.display().to_string());
    // OAIF_EXEC: open the file with whatever the user picks.
    let info = ffi::OpenAsInfo { file: file.as_ptr(), class: std::ptr::null(), flags: 0x4 };
    unsafe { ffi::SHOpenWithDialog(0, &info) };
}

#[cfg(not(windows))]
pub fn open_with(_file: &std::path::Path) {}

/// Windows Settings → Default apps → DXF Viewer (has a "Set default" button on Windows 11).
pub fn open_default_apps() {
    let _ = std::process::Command::new("explorer").arg("ms-settings:defaultapps?registeredAppUser=DXF%20Viewer").spawn();
}

#[cfg(not(windows))]
pub fn status(_ext: &str) -> Status {
    Status { ours: false, current: String::new() }
}
#[cfg(not(windows))]
pub fn register() {}
#[cfg(not(windows))]
pub fn open_with_picker(_sample: &std::path::Path) {}
