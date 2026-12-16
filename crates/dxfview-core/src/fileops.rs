//! Things to do with a drawing file, shared by the Search tab (right-click, preview pane) and the
//! Viewer (File menu): show it in Explorer, open it with another program, copy its path, name,
//! folder or the file itself, or send it to another app.

use eframe::egui;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FileAct {
    Open,
    Folder,
    OpenWith,
    CopyPath,
    CopyName,
    CopyFolder,
    CopyFile,
    Send(usize),
}

/// Menu entries for `path`; returns the clicked action (and closes the menu).
/// `with_open` adds "Open and measure" at the top.
pub fn menu(ui: &mut egui::Ui, path: &str, with_open: bool) -> Option<FileAct> {
    let mut out = None;
    let mut item = |ui: &mut egui::Ui, label: &str, tip: &str, act: FileAct| {
        let r = ui.button(label);
        let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
        if r.clicked() {
            out = Some(act);
        }
    };
    if with_open {
        item(ui, "Open and measure", "", FileAct::Open);
    }
    item(ui, "Show in folder", "Open its folder in File Explorer with the file selected", FileAct::Folder);
    item(ui, "Open with…", "Open it in another program, such as your CAD or CAM software", FileAct::OpenWith);
    ui.separator();
    item(ui, "Copy path", "", FileAct::CopyPath);
    item(ui, "Copy file name", "", FileAct::CopyName);
    item(ui, "Copy folder path", "", FileAct::CopyFolder);
    item(ui, "Copy file", "Copy the file itself, to paste into a folder, email or chat", FileAct::CopyFile);
    let targets: Vec<(usize, crate::send::Target)> =
        crate::send::targets().into_iter().enumerate().filter(|(_, t)| t.accepts(path)).collect();
    if !targets.is_empty() {
        ui.separator();
        for (k, t) in targets {
            item(ui, &format!("Send to {}", t.name), "", FileAct::Send(k));
        }
    }
    if out.is_some() {
        ui.close();
    }
    out
}

/// Carries out any action except `Open`. Returns a short message for a toast.
pub fn run(ctx: &egui::Context, act: FileAct, path: &str) -> Option<String> {
    let p = Path::new(path);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match act {
        FileAct::Open => None,
        FileAct::Folder => {
            crate::search::show_in_folder(path);
            None
        }
        FileAct::OpenWith => {
            let path = p.to_path_buf();
            std::thread::spawn(move || crate::assoc::open_with(&path));
            None
        }
        FileAct::CopyPath => {
            ctx.copy_text(path.to_string());
            Some("Path copied".into())
        }
        FileAct::CopyName => {
            ctx.copy_text(name.clone());
            Some(format!("Copied \u{201c}{name}\u{201d}"))
        }
        FileAct::CopyFolder => {
            ctx.copy_text(p.parent().map(|d| d.display().to_string()).unwrap_or_default());
            Some("Folder path copied".into())
        }
        FileAct::CopyFile => Some(match copy_file_to_clipboard(p) {
            Ok(()) => format!("Copied {name}: paste it into a folder, email or chat"),
            Err(e) => e,
        }),
        FileAct::Send(k) => crate::send::targets()
            .into_iter()
            .nth(k)
            .map(|t| crate::search::send_message(&t, path)),
    }
}

/// Puts the file itself on the clipboard (CF_HDROP), like Copy in File Explorer.
#[cfg(windows)]
pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd: isize) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, mem: isize) -> isize;
        fn CloseClipboard() -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
        fn GlobalLock(mem: isize) -> *mut u8;
        fn GlobalUnlock(mem: isize) -> i32;
        fn GlobalFree(mem: isize) -> isize;
    }
    const CF_HDROP: u32 = 15;
    const GMEM_MOVEABLE_ZEROINIT: u32 = 0x0002 | 0x0040;
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    // DROPFILES header (20 bytes) then the UTF-16 path list, double-null terminated.
    let wide: Vec<u16> = abs.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let bytes = 20 + wide.len() * 2;
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE_ZEROINIT, bytes);
        if mem == 0 {
            return Err("Couldn't copy the file (out of memory).".into());
        }
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            GlobalFree(mem);
            return Err("Couldn't copy the file.".into());
        }
        ptr.cast::<u32>().write_unaligned(20); // pFiles: offset of the list
        ptr.add(16).cast::<u32>().write_unaligned(1); // fWide
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.add(20), wide.len() * 2);
        GlobalUnlock(mem);
        if OpenClipboard(0) == 0 {
            GlobalFree(mem);
            return Err("The clipboard is busy; try again.".into());
        }
        EmptyClipboard();
        let ok = SetClipboardData(CF_HDROP, mem) != 0;
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            return Err("Couldn't copy the file.".into());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn copy_file_to_clipboard(_path: &Path) -> Result<(), String> {
    Err("Copying files is only supported on Windows.".into())
}

#[cfg(test)]
mod tests {
    /// Touches the real clipboard, so it only runs on request: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn copies_file_to_clipboard() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("sample-plate.dxf");
        super::copy_file_to_clipboard(&p).unwrap();
    }
}