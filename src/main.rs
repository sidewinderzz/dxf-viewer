#![cfg_attr(not(test), windows_subsystem = "windows")]

// The shared library: the app reaches it as crate::dxf, crate::search and so on.
pub use dxfview_core::{assoc, dwg, dxf, fileops, geom, index, measure, paths, search, send, theme, thumbs, viewer, picker};

mod app;
mod instance;
mod update;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `--check <file>`: parse without a window and print a summary (used by build.ps1 smoke tests).
    if let Some(i) = args.iter().position(|a| a == "--check") {
        let code = check(args.get(i + 1).map(PathBuf::from));
        std::process::exit(code);
    }
    // `--scan [root...]`: time a full index scan (defaults to the drives the app would scan).
    if let Some(i) = args.iter().position(|a| a == "--scan") {
        attach_console();
        let mut roots: Vec<String> = args[i + 1..].iter().filter(|a| !a.starts_with("--")).cloned().collect();
        if roots.is_empty() {
            roots = index::detect_drives().into_iter().filter(|r| r.enabled).map(|r| r.path).collect();
        }
        for r in &roots {
            let (found, folders, files, ms) = index::scan_blocking(vec![r.clone()]);
            println!("{r}: {} CAD files among {files} files in {folders} folders, {ms} ms", found.len());
        }
        std::process::exit(0);
    }
    // Positional arguments (not flags, and not the value of a flag) are files to open, each in a tab.
    let valued = ["--qa-shot", "--qa-pick", "--qa-hover", "--qa-zoom", "--qa-wait", "--qa-search", "--qa-view", "--qa-theme", "--qa-picker"];
    let mut open: Vec<PathBuf> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && !(*i > 0 && valued.contains(&args[i - 1].as_str())))
        .map(|(_, a)| PathBuf::from(a))
        .collect();
    if args.iter().any(|a| a == "--restore") && open.is_empty() {
        open = app::take_restore();
    }
    // One window: hand the files to a running DXF Viewer if there is one (not for automated
    // screenshots, and `--new-window` forces a separate window).
    let standalone = args.iter().any(|a| a.starts_with("--qa-") || a == "--new-window");
    if !standalone && instance::forward_or_claim(&open) {
        return Ok(());
    }
    let incoming = (!standalone).then(instance::listen);
    // QA screenshot mode: --qa-shot out.png [--qa-pick x,y]... [--qa-hover x,y] [--qa-zoom f]
    let point = |s: &str| {
        let (x, y) = s.split_once(',')?;
        Some(geom::v2(x.trim().parse().ok()?, y.trim().parse().ok()?))
    };
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    let qa = flag("--qa-shot").map(|out| {
        let picks = args.windows(2).filter(|w| w[0] == "--qa-pick").filter_map(|w| point(&w[1])).collect();
        let zoom = flag("--qa-zoom").and_then(|z| z.parse().ok()).unwrap_or(1.0);
        let mut qa = app::Qa::new(PathBuf::from(out), picks, flag("--qa-hover").and_then(|h| point(h)), zoom);
        qa.wait = flag("--qa-wait").and_then(|w| w.parse().ok()).unwrap_or(0.0);
        qa.show_updates = args.iter().any(|a| a == "--qa-updates");
        qa.search = flag("--qa-search").cloned();
        qa.view = flag("--qa-view").cloned();
        qa.theme = flag("--qa-theme").cloned();
        qa.picker = flag("--qa-picker").cloned();
        qa
    });
    let rgba = include_bytes!(concat!(env!("OUT_DIR"), "/icon64.rgba")).to_vec();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("DXF Viewer")
            .with_app_id("DXFViewer")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true)
            .with_icon(eframe::egui::IconData { rgba, width: 64, height: 64 }),
        ..Default::default()
    };
    eframe::run_native("DXF Viewer", options, Box::new(move |cc| {
        let mut app = app::App::new(cc, open, incoming);
        app.qa = qa;
        Ok(Box::new(app))
    }))
}

fn check(path: Option<PathBuf>) -> i32 {
    attach_console();
    let Some(path) = path else {
        eprintln!("usage: DXFView --check <file.dxf|file.dwg>");
        return 2;
    };
    let t = std::time::Instant::now();
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return 1;
        }
    };
    let bytes = if bytes.starts_with(b"AC10") {
        match dwg::convert(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{}: DWG conversion failed: {e:?}", path.display());
                return 1;
            }
        }
    } else {
        bytes
    };
    match dxf::parse(&bytes) {
        Ok(d) => {
            let size = d.max - d.min;
            println!(
                "{}: {} entities, {} layers, units {}, size {:.4} x {:.4}, {:.1} ms{}",
                path.display(),
                d.entities.len(),
                d.layers.len(),
                dxf::insunits_name(d.insunits),
                size.x,
                size.y,
                t.elapsed().as_secs_f64() * 1000.0,
                if d.skipped.is_empty() { String::new() } else { format!(", skipped {:?}", d.skipped) }
            );
            0
        }
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            1
        }
    }
}

/// GUI-subsystem exe: attach to the parent console so command-line output is visible.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        unsafe extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        AttachConsole(u32::MAX);
    }
}