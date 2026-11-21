//! DWG support by conversion. DWG is a closed binary format, so we hand it to a converter that is
//! already installed — the free ODA File Converter (preferred) or LibreDWG's `dwg2dxf` — and read the
//! resulting DXF. Conversions are cached by content hash, so reopening a DWG is instant.

use crate::update::data_dir;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const ODA_URL: &str = "https://www.opendesign.com/guestfiles/oda_file_converter";

#[derive(Debug)]
pub enum DwgError {
    NoConverter,
    Failed(String),
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd;
}

/// Finds ODAFileConverter.exe in the usual install locations (newest version wins).
pub fn find_oda() -> Option<PathBuf> {
    let mut found = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(var) else { continue };
        let base = PathBuf::from(base);
        for root in [base.join("ODA"), base.join("Programs").join("ODA")] {
            let Ok(rd) = std::fs::read_dir(&root) else { continue };
            for e in rd.flatten() {
                let exe = e.path().join("ODAFileConverter.exe");
                if exe.is_file() {
                    found.push(exe);
                }
            }
        }
    }
    found.sort();
    found.pop()
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.join(name);
    if beside.is_file() {
        return Some(beside);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

pub fn converter_name() -> Option<String> {
    if let Some(p) = find_oda() {
        return Some(format!("ODA File Converter ({})", p.parent()?.file_name()?.to_string_lossy()));
    }
    find_on_path("dwg2dxf.exe").map(|_| "LibreDWG dwg2dxf".into())
}

fn wait(mut child: std::process::Child, limit: Duration) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                return Err("The DWG converter took too long and was stopped.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Converts `dwg` to DXF and returns the DXF bytes.
pub fn convert(dwg: &Path) -> Result<Vec<u8>, DwgError> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(dwg).map_err(|e| DwgError::Failed(format!("Cannot read {}: {e}", dwg.display())))?;
    if !bytes.starts_with(b"AC10") && !bytes.starts_with(b"AC1.") {
        return Err(DwgError::Failed("This file does not have a DWG header.".into()));
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let cache = data_dir().join("dwg-cache");
    let cached = cache.join(format!("{digest}.dxf"));
    if let Ok(b) = std::fs::read(&cached) {
        return Ok(b);
    }
    let work = std::env::temp_dir().join(format!("dxfviewer-dwg-{}-{}", std::process::id(), &digest[..12]));
    let (indir, outdir) = (work.join("in"), work.join("out"));
    let _ = std::fs::remove_dir_all(&work);
    let fail = |e: std::io::Error| DwgError::Failed(e.to_string());
    std::fs::create_dir_all(&indir).map_err(fail)?;
    std::fs::create_dir_all(&outdir).map_err(fail)?;
    let src = indir.join("drawing.dwg");
    std::fs::write(&src, &bytes).map_err(fail)?;
    let out = outdir.join("drawing.dxf");

    let result = if let Some(oda) = find_oda() {
        // ODAFileConverter <in dir> <out dir> <version> <type> <recurse> <audit> [filter]
        let mut cmd = Command::new(oda);
        cmd.arg(&indir).arg(&outdir).args(["ACAD2018", "DXF", "0", "1", "drawing.dwg"]);
        no_window(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not start ODA File Converter: {e}"))
            .and_then(|c| wait(c, Duration::from_secs(180)))
    } else if let Some(tool) = find_on_path("dwg2dxf.exe") {
        let mut cmd = Command::new(tool);
        cmd.arg("-y").arg("-o").arg(&out).arg(&src);
        no_window(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not start dwg2dxf: {e}"))
            .and_then(|c| wait(c, Duration::from_secs(180)))
    } else {
        let _ = std::fs::remove_dir_all(&work);
        return Err(DwgError::NoConverter);
    };
    let dxf = result.and_then(|_| {
        std::fs::read(&out).map_err(|_| "The converter did not produce a DXF (the DWG may be damaged or too new).".to_string())
    });
    let _ = std::fs::remove_dir_all(&work);
    let dxf = dxf.map_err(DwgError::Failed)?;
    if std::fs::create_dir_all(&cache).is_ok() {
        let part = cached.with_extension("part");
        if std::fs::write(&part, &dxf).is_ok() {
            let _ = std::fs::rename(&part, &cached);
        }
    }
    Ok(dxf)
}
