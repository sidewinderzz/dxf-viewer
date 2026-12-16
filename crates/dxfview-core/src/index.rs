//! Whole-computer index of DXF/DWG files. A parallel directory walk (many threads, so slow
//! cloud drives such as Google Drive don't hold up local disks) builds a small list of CAD files,
//! which is saved to disk and searched in memory, so searching is instant and the index is ready
//! the moment the app opens. A background rescan keeps it fresh.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// A drive or folder to scan.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Root {
    pub path: String,
    pub label: String,
    pub enabled: bool,
    /// Added by the user (not a detected drive).
    #[serde(default)]
    pub custom: bool,
}

/// One CAD file on disk.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    /// Unix seconds.
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Saved {
    pub scanned_at: i64,
    pub scan_ms: u64,
    pub folders: u64,
    pub files: u64,
    pub roots: Vec<String>,
    pub entries: Vec<(String, u64, i64)>,
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn index_path() -> PathBuf {
    crate::paths::data_dir().join("file-index.json")
}

pub fn load() -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(index_path()).ok()?).ok()
}

pub fn save(s: &Saved) {
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    if let Ok(b) = serde_json::to_vec(s) {
        let tmp = index_path().with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, index_path());
        }
    }
}

/// What a file found by the index is, from its extension.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Dxf,
    Dwg,
    /// STEP 3D model (.step / .stp).
    Step,
    /// Cutting program (.tap, .nc, .ngc, .gcode).
    Program,
}

pub fn kind_of(name: &str) -> Option<Kind> {
    let ext = name.rsplit_once('.')?.1;
    let is = |e: &str| ext.eq_ignore_ascii_case(e);
    if is("dxf") {
        Some(Kind::Dxf)
    } else if is("dwg") {
        Some(Kind::Dwg)
    } else if is("step") || is("stp") {
        Some(Kind::Step)
    } else if is("tap") || is("nc") || is("ngc") || is("gcode") {
        Some(Kind::Program)
    } else {
        None
    }
}

/// Files the index keeps: drawings (DXF, DWG), STEP models and cutting programs. DXF Viewer
/// itself shows only the drawings; Nestor's "Add parts" picker shows them all.
pub fn is_cad(name: &str) -> bool {
    kind_of(name).is_some()
}

// ------------------------------------------------------------------------------------- drives

#[cfg(windows)]
mod ffi {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetLogicalDrives() -> u32;
        pub fn GetDriveTypeW(root: *const u16) -> u32;
        pub fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_len: u32,
            serial: *mut u32,
            max_comp: *mut u32,
            flags: *mut u32,
            fs: *mut u16,
            fs_len: u32,
        ) -> i32;
        pub fn SetErrorMode(mode: u32) -> u32;
    }
}

/// Fixed drives (scanned by default), plus removable and network drives (off by default).
/// Google Drive for desktop shows up as a fixed drive labelled "Google Drive".
#[cfg(windows)]
pub fn detect_drives() -> Vec<Root> {
    let mut out = vec![];
    unsafe {
        // No "insert a disk" dialogs for empty card readers.
        let old = ffi::SetErrorMode(0x0001 | 0x8000);
        let mask = ffi::GetLogicalDrives();
        for i in 2..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            let kind = ffi::GetDriveTypeW(wide.as_ptr());
            if !matches!(kind, 2 | 3 | 4) {
                continue;
            }
            let mut name = [0u16; 261];
            let ok = ffi::GetVolumeInformationW(
                wide.as_ptr(),
                name.as_mut_ptr(),
                261,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            ) != 0;
            if !ok && kind == 2 {
                continue; // removable drive with no media
            }
            let vol = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
            let label = match (kind, vol.is_empty()) {
                (_, false) => format!("{vol} ({letter}:)"),
                (2, true) => format!("Removable ({letter}:)"),
                (4, true) => format!("Network ({letter}:)"),
                _ => format!("Local Disk ({letter}:)"),
            };
            out.push(Root { path: root, label, enabled: kind == 3, custom: false });
        }
        ffi::SetErrorMode(old);
    }
    out
}

#[cfg(not(windows))]
pub fn detect_drives() -> Vec<Root> {
    vec![Root { path: "/".into(), label: "/".into(), enabled: true, custom: false }]
}

/// Detected drives merged with the saved list (keeps the user's on/off choices and custom folders).
pub fn merge_roots(saved: &[Root]) -> Vec<Root> {
    let mut out: Vec<Root> = detect_drives()
        .into_iter()
        .map(|mut d| {
            if let Some(s) = saved.iter().find(|s| !s.custom && s.path.eq_ignore_ascii_case(&d.path)) {
                d.enabled = s.enabled;
            }
            d
        })
        .collect();
    out.extend(saved.iter().filter(|s| s.custom).cloned());
    out
}

// ------------------------------------------------------------------------------------- scan

/// Live state of a background scan, shared with the UI.
pub struct Scan {
    pub folders: AtomicU64,
    pub files: AtomicU64,
    pub found: Mutex<Vec<Entry>>,
    pub found_count: AtomicU64,
    pub done: AtomicBool,
    pub cancel: AtomicBool,
    pub started: Instant,
    pub elapsed_ms: AtomicU64,
    pub roots: Vec<String>,
}

/// Folders never worth searching: system folders, and developer caches (package downloads and
/// build output hold copies of test drawings, not your parts).
fn skip_dir(name: &str, parent: &str, parent_is_root: bool) -> bool {
    let n = name.to_ascii_lowercase();
    let parent = parent.to_ascii_lowercase();
    matches!(
        n.as_str(),
        "$recycle.bin"
            | "system volume information"
            | "$winreagent"
            | "config.msi"
            | "$sysreset"
            | "node_modules"
            | ".git"
            | "winsxs"
            | ".cargo"
            | ".rustup"
            | "__pycache__"
            | ".venv"
    ) || (parent_is_root && matches!(n.as_str(), "windows" | "recovery" | "$windows.~bt" | "$windows.~ws"))
        // Cargo's download caches when CARGO_HOME isn't the usual .cargo folder.
        || (matches!(parent.as_str(), "cargo" | ".cargo") && matches!(n.as_str(), "registry" | "git"))
}

/// Starts scanning `roots` on background threads. `skip` holds folders to leave out (e.g. the
/// app's own DWG conversion cache).
pub fn start(roots: Vec<String>, skip: Vec<PathBuf>, on_progress: impl Fn() + Send + Sync + 'static) -> Arc<Scan> {
    let scan = Arc::new(Scan {
        folders: AtomicU64::new(0),
        files: AtomicU64::new(0),
        found: Mutex::new(vec![]),
        found_count: AtomicU64::new(0),
        done: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
        started: Instant::now(),
        elapsed_ms: AtomicU64::new(0),
        roots: roots.clone(),
    });
    let queue: Arc<(Mutex<(Vec<(PathBuf, bool)>, usize)>, Condvar)> =
        Arc::new((Mutex::new((roots.iter().map(|r| (PathBuf::from(r), true)).collect(), 0)), Condvar::new()));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(4, 12) * 2;
    let on_progress = Arc::new(on_progress);
    let skip = Arc::new(skip);
    let live = Arc::new(AtomicU64::new(threads as u64));
    for _ in 0..threads {
        let (scan, queue, on_progress, skip, live) = (scan.clone(), queue.clone(), on_progress.clone(), skip.clone(), live.clone());
        std::thread::spawn(move || {
            let mut last_ping = Instant::now();
            loop {
                let (dir, is_root) = {
                    let (lock, cv) = &*queue;
                    let mut g = lock.lock().unwrap();
                    loop {
                        if scan.cancel.load(Ordering::Relaxed) {
                            g.0.clear();
                        }
                        if let Some(d) = g.0.pop() {
                            g.1 += 1;
                            break d;
                        }
                        if g.1 == 0 {
                            cv.notify_all();
                            drop(g);
                            if live.fetch_sub(1, Ordering::AcqRel) == 1 {
                                scan.elapsed_ms.store(scan.started.elapsed().as_millis() as u64, Ordering::Relaxed);
                                scan.done.store(true, Ordering::Release);
                                on_progress();
                            }
                            return;
                        }
                        g = cv.wait(g).unwrap();
                    }
                };
                let mut subdirs = vec![];
                let mut found = vec![];
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    scan.folders.fetch_add(1, Ordering::Relaxed);
                    let mut files = 0;
                    let mut cache_dir = false;
                    let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    for e in rd.flatten() {
                        let Ok(ft) = e.file_type() else { continue };
                        if ft.is_symlink() {
                            continue; // junctions/symlinks: avoid loops and double counting
                        }
                        let name = e.file_name();
                        let name = name.to_string_lossy();
                        if ft.is_dir() {
                            if !skip_dir(&name, &dir_name, is_root) {
                                let p = e.path();
                                if !skip.iter().any(|s| s == &p) {
                                    subdirs.push((p, false));
                                }
                            }
                        } else {
                            files += 1;
                            if name.eq_ignore_ascii_case("CACHEDIR.TAG") {
                                cache_dir = true; // a build/cache folder (e.g. Rust's target)
                            }
                            if is_cad(&name)
                                && let Ok(md) = e.metadata()
                            {
                                let mtime = md
                                    .modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs() as i64)
                                    .unwrap_or(0);
                                found.push(Entry { path: e.path().to_string_lossy().into_owned(), size: md.len(), mtime });
                            }
                        }
                    }
                    scan.files.fetch_add(files, Ordering::Relaxed);
                    if cache_dir {
                        subdirs.clear();
                        found.clear();
                    }
                }
                if !found.is_empty() {
                    scan.found_count.fetch_add(found.len() as u64, Ordering::Relaxed);
                    scan.found.lock().unwrap().extend(found);
                }
                {
                    let (lock, cv) = &*queue;
                    let mut g = lock.lock().unwrap();
                    let n = subdirs.len();
                    g.0.extend(subdirs);
                    g.1 -= 1;
                    if n > 1 || g.1 == 0 {
                        cv.notify_all();
                    } else if n == 1 {
                        cv.notify_one();
                    }
                }
                if last_ping.elapsed().as_millis() > 250 {
                    last_ping = Instant::now();
                    on_progress();
                }
            }
        });
    }
    scan
}

/// Blocking scan for the `--scan` command line check.
pub fn scan_blocking(roots: Vec<String>) -> (Vec<Entry>, u64, u64, u128) {
    let s = start(roots, vec![], || {});
    while !s.done.load(Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let found = std::mem::take(&mut *s.found.lock().unwrap());
    (found, s.folders.load(Ordering::Relaxed), s.files.load(Ordering::Relaxed), s.started.elapsed().as_millis())
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn parent(path: &str) -> &str {
    match path.rfind(['\\', '/']) {
        Some(i) => &path[..i],
        None => "",
    }
}

#[allow(dead_code)]
pub fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_cad_files_and_skips_noise() {
        let dir = std::env::temp_dir().join(format!("dxfv-index-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("a/b/Part-1.DXF"), b"0\nEOF\n").unwrap();
        std::fs::write(dir.join("a/x.dwg"), b"AC1032").unwrap();
        std::fs::write(dir.join("a/notes.txt"), b"x").unwrap();
        std::fs::write(dir.join("a/Gusset.STEP"), b"ISO-10303-21;").unwrap();
        std::fs::write(dir.join("a/job.tap"), b"G0 X0").unwrap();
        std::fs::write(dir.join("node_modules/skip.dxf"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("build/out")).unwrap();
        std::fs::write(dir.join("build/CACHEDIR.TAG"), b"Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        std::fs::write(dir.join("build/out/cached.dxf"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("tools/cargo/git/checkouts")).unwrap();
        std::fs::write(dir.join("tools/cargo/git/checkouts/fixture.dxf"), b"x").unwrap();
        let (found, _, files, _) = scan_blocking(vec![dir.to_string_lossy().into_owned()]);
        let mut names: Vec<&str> = found.iter().map(|e| file_name(&e.path)).collect();
        names.sort();
        assert_eq!(names, ["Gusset.STEP", "Part-1.DXF", "job.tap", "x.dwg"]);
        assert_eq!(files, 6);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
