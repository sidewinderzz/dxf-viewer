//! "Send to …": drops a copy of a drawing into another app's inbox folder (e.g. a CAM, nesting
//! or machine-control program), which picks it up from there.
//!
//! Targets are listed in `%LOCALAPPDATA%\DXFViewer\send-targets.json`:
//! `[{"name": "My CAM", "inbox": "%LOCALAPPDATA%\\MyCam\\Inbox"}]` (`%VAR%` is expanded).
//! A target is shown only while the folder that holds its inbox exists.
//!
//! Inbox contract (`drawing-inbox/1`):
//! - Each send writes `<unix-time>-<name>.<ext>` (a copy of the drawing), then
//!   `<unix-time>-<name>.json`, a manifest. Both are written under a `.part` name and renamed, the
//!   manifest last, so a manifest only appears once its drawing is complete.
//! - Manifest: `{"format":"drawing-inbox/1","file":"<copy name>","original_name","source_path",
//!   "sent_at":<unix secs>,"sender":"DXF Viewer","sender_version","size_bytes"}`.
//! - The receiving app lists what arrived; it should never act on a file by itself.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub inbox: String,
}

impl Target {
    pub fn inbox_path(&self) -> PathBuf {
        PathBuf::from(expand(&self.inbox))
    }
    /// The app is installed if the folder that contains its inbox exists.
    fn present(&self) -> bool {
        self.inbox_path().parent().is_some_and(|p| p.is_dir())
    }
}

fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let name = &after[..b];
                match std::env::var(name) {
                    Ok(v) if !name.is_empty() => out.push_str(&v),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[b + 1..];
            }
            None => {
                out.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn config_path() -> PathBuf {
    crate::update::data_dir().join("send-targets.json")
}

static CACHE: Mutex<Option<(Instant, Vec<Target>)>> = Mutex::new(None);

/// Installed targets (re-read every few seconds, so edits and installs show up without a restart).
pub fn targets() -> Vec<Target> {
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = &*c
        && t.elapsed().as_secs() < 5
    {
        return v.clone();
    }
    let v: Vec<Target> = std::fs::read(config_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<Target>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(Target::present)
        .collect();
    *c = Some((Instant::now(), v.clone()));
    v
}

/// Copies `path` into the target's inbox with its manifest. Returns the queued copy's path.
pub fn send(target: &Target, path: &Path) -> Result<PathBuf, String> {
    send_to(&target.inbox_path(), path)
}

fn send_to(inbox: &Path, path: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(inbox).map_err(|e| format!("Can't create the inbox folder: {e}"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("Not a file")?;
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "dxf".into());
    let now = crate::index::now_secs();
    let safe: String = stem.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let mut base = format!("{now}-{safe}");
    let mut n = 2;
    while inbox.join(format!("{base}.{ext}")).exists() || inbox.join(format!("{base}.json")).exists() {
        base = format!("{now}-{safe}-{n}");
        n += 1;
    }
    let copy = inbox.join(format!("{base}.{ext}"));
    let part = inbox.join(format!("{base}.{ext}.part"));
    let size = std::fs::copy(path, &part).map_err(|e| format!("Can't copy the drawing: {e}"))?;
    std::fs::rename(&part, &copy).map_err(|e| format!("Can't finish the copy: {e}"))?;
    let manifest = serde_json::json!({
        "format": "drawing-inbox/1",
        "file": format!("{base}.{ext}"),
        "original_name": name,
        "source_path": path.display().to_string(),
        "sent_at": now,
        "sender": "DXF Viewer",
        "sender_version": crate::update::VERSION,
        "size_bytes": size,
    });
    let json = inbox.join(format!("{base}.json"));
    let json_part = inbox.join(format!("{base}.json.part"));
    std::fs::write(&json_part, serde_json::to_vec_pretty(&manifest).unwrap()).map_err(|e| format!("Can't write the manifest: {e}"))?;
    std::fs::rename(&json_part, &json).map_err(|e| format!("Can't finish the manifest: {e}"))?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queues_copy_and_manifest() {
        let dir = std::env::temp_dir().join(format!("dxfv-send-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Part A.DXF");
        std::fs::write(&src, b"0\nEOF\n").unwrap();
        let inbox = dir.join("Inbox");
        let a = send_to(&inbox, &src).unwrap();
        let b = send_to(&inbox, &src).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"0\nEOF\n");
        let names: Vec<String> = std::fs::read_dir(&inbox).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.iter().filter(|n| n.ends_with(".json")).count(), 2);
        assert!(names.iter().all(|n| !n.ends_with(".part")));
        let m: serde_json::Value = serde_json::from_slice(&std::fs::read(a.with_extension("json")).unwrap()).unwrap();
        assert_eq!(m["format"], "drawing-inbox/1");
        assert_eq!(m["file"], a.file_name().unwrap().to_string_lossy().as_ref());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expands_env_vars() {
        unsafe { std::env::set_var("DXFV_TEST_VAR", "C:\\X") };
        assert_eq!(expand("%DXFV_TEST_VAR%\\Inbox"), "C:\\X\\Inbox");
        assert_eq!(expand("%NOPE_NOT_SET_42%\\a"), "%NOPE_NOT_SET_42%\\a");
        assert_eq!(expand("100%"), "100%");
    }
}
