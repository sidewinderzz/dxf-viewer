//! One window: when DXF Viewer is already running, opening a drawing (double-click, Open with,
//! several files at once) hands the files to the running window, which opens them in tabs and
//! comes to the front, and the new process exits.
//!
//! The first process owns a per-session mutex and listens on a named pipe; later processes write
//! their file paths (one per line) to the pipe. If anything fails, the new process simply opens
//! its own window as before.

use std::path::PathBuf;
use std::sync::{OnceLock, mpsc};

/// Set once the window exists, so the pipe thread can wake the UI.
pub static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

#[cfg(windows)]
mod ffi {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateMutexW(attrs: *const u8, initial_owner: i32, name: *const u16) -> isize;
        pub fn GetLastError() -> u32;
        pub fn GetCurrentProcessId() -> u32;
        pub fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
        pub fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_size: u32,
            in_size: u32,
            timeout_ms: u32,
            attrs: *const u8,
        ) -> isize;
        pub fn ConnectNamedPipe(pipe: isize, overlapped: *mut u8) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn AllowSetForegroundWindow(pid: u32) -> i32;
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
fn pipe_name() -> String {
    let mut session = 0u32;
    unsafe { ffi::ProcessIdToSessionId(ffi::GetCurrentProcessId(), &mut session) };
    format!(r"\\.\pipe\DXFViewer-open-s{session}")
}

/// Hands `files` to an already-running window. Returns true if one took them (this process
/// should then exit); false if this process should open its own window.
#[cfg(windows)]
pub fn forward_or_claim(files: &[PathBuf]) -> bool {
    use std::io::Write;
    // `Local\` = this login session only.
    let name = wide(r"Local\DXFViewer-single-instance");
    let first = unsafe {
        let h = ffi::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        // The handle is deliberately kept open for the life of the process.
        h != 0 && ffi::GetLastError() != 183 // ERROR_ALREADY_EXISTS
    };
    if first {
        return false;
    }
    // Let the running window come to the front when it receives the files.
    unsafe { ffi::AllowSetForegroundWindow(u32::MAX) };
    let msg: String = files
        .iter()
        .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()).display().to_string() + "\n")
        .collect::<String>()
        + if files.is_empty() { "\n" } else { "" };
    // The first window may still be starting up (several files opened at once): retry briefly.
    for _ in 0..40 {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(pipe_name()) {
            return f.write_all(msg.as_bytes()).is_ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(75));
    }
    false
}

/// Listens for files from later launches. Each batch arrives on the returned channel (an empty
/// batch means "just show the window").
#[cfg(windows)]
pub fn listen() -> mpsc::Receiver<Vec<PathBuf>> {
    use std::io::Read;
    use std::os::windows::io::FromRawHandle;
    let (tx, rx) = mpsc::channel();
    let name = wide(&pipe_name());
    std::thread::spawn(move || {
        loop {
            // PIPE_ACCESS_INBOUND; PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS
            let h = unsafe { ffi::CreateNamedPipeW(name.as_ptr(), 0x1, 0x8, 255, 0, 64 * 1024, 0, std::ptr::null()) };
            if h == -1 || h == 0 {
                return; // another window already listens, or pipes are unavailable
            }
            let ok = unsafe { ffi::ConnectNamedPipe(h, std::ptr::null_mut()) } != 0 || unsafe { ffi::GetLastError() } == 535; // ERROR_PIPE_CONNECTED
            let mut f = unsafe { std::fs::File::from_raw_handle(h as _) };
            if !ok {
                continue;
            }
            let mut s = String::new();
            let _ = (&mut f).take(1 << 20).read_to_string(&mut s);
            drop(f);
            let files: Vec<PathBuf> = s.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).filter(|p| p.is_file()).collect();
            if tx.send(files).is_err() {
                return;
            }
            if let Some(ctx) = CTX.get() {
                ctx.request_repaint();
            }
        }
    });
    rx
}

#[cfg(not(windows))]
pub fn forward_or_claim(_files: &[PathBuf]) -> bool {
    false
}

#[cfg(not(windows))]
pub fn listen() -> mpsc::Receiver<Vec<PathBuf>> {
    mpsc::channel().1
}
