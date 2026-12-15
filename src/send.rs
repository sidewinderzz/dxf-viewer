//! "Send to …": drops a copy of a drawing into another app's inbox folder (e.g. a CAM, nesting
//! or machine-control program), which picks it up from there.
//!
//! Targets come from two places (`%VAR%` is expanded in paths):
//! - `%LOCALAPPDATA%\DXFViewer\send-targets.json`, a list you edit by hand:
//!   `[{"name": "My CAM", "inbox": "%LOCALAPPDATA%\\MyCam\\Inbox"}]`.
//! - `%LOCALAPPDATA%\DXFViewer\send-targets.d\*.json`, where other programs register themselves
//!   (one target, or a list, per file), so their Send button appears with no setup. A registering
//!   program should also give `"exe"`, its own path: the target is then hidden once it is
//!   uninstalled, even if the file is left behind.
//!
//! A target is shown only while the folder that holds its inbox (and its `exe`, if given) exists.
//! The hand-edited list wins when both name the same program.
//!
//! Inbox contract (`drawing-inbox/1`):
//! - Each send writes `<unix-time>-<name>.<ext>` (a copy of the drawing), then
//!   `<unix-time>-<name>.json`, a manifest. Both are written under a `.part` name and renamed, the
//!   manifest last, so a manifest only appears once its drawing is complete.
//! - Manifest: `{"format":"drawing-inbox/1","file":"<copy name>","original_name","source_path",
//!   "sent_at":<unix secs>,"sender":"DXF Viewer","sender_version","size_bytes"}`.
//! - The receiving app lists what arrived; it should never act on a file by itself.
//!
//! Batch-folder targets (`"batch"` set) match programs that take a folder per send instead:
//! - The send is built in `<inbox>\<unix-time>-<name>.partial\` (the drawing under its own name
//!   plus the manifest file named by `batch.manifest`), then the folder is renamed to drop
//!   `.partial`, so it only appears complete.
//! - The manifest is `batch.fields` plus `"document": <name>` and
//!   `"items": [{"file": <file name>, "name": <name>, "qty": 1}]`.
//! - `"extensions": ["dxf"]` limits which drawings a target is offered for.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub inbox: String,
    /// File extensions this target takes (empty = any drawing).
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Send as a batch folder with this manifest instead of a flat copy + `drawing-inbox/1` JSON.
    #[serde(default)]
    pub batch: Option<Batch>,
    /// The receiving program's exe: the target is hidden when it no longer exists.
    #[serde(default)]
    pub exe: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Batch {
    /// Manifest file name inside the batch folder.
    pub manifest: String,
    /// Fixed manifest fields (format name, version, source, ...).
    #[serde(default)]
    pub fields: serde_json::Map<String, serde_json::Value>,
}

impl Target {
    pub fn inbox_path(&self) -> PathBuf {
        PathBuf::from(expand(&self.inbox))
    }
    /// Whether this target takes `path` (by extension).
    pub fn accepts(&self, path: &str) -> bool {
        self.extensions.is_empty()
            || Path::new(path).extension().is_some_and(|e| self.extensions.iter().any(|x| e.eq_ignore_ascii_case(x.trim_start_matches('.'))))
    }
    /// The program is installed: the folder that holds its inbox exists, and so does its exe.
    fn present(&self) -> bool {
        self.inbox_path().parent().is_some_and(|p| p.is_dir()) && self.exe.as_deref().is_none_or(|e| Path::new(&expand(e)).is_file())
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

/// Folder where other programs register themselves as send targets.
pub fn registry_dir() -> PathBuf {
    crate::update::data_dir().join("send-targets.d")
}

/// A file holding one target or a list of them.
fn read_targets(path: &Path) -> Vec<Target> {
    let Ok(b) = std::fs::read(path) else { return vec![] };
    serde_json::from_slice::<Vec<Target>>(&b).or_else(|_| serde_json::from_slice::<Target>(&b).map(|t| vec![t])).unwrap_or_default()
}

/// The hand-edited list, then every registration (by file name), one per program name, installed only.
fn load_targets(config: &Path, registry: &Path) -> Vec<Target> {
    let mut all = read_targets(config);
    if let Ok(rd) = std::fs::read_dir(registry) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).collect();
        files.sort();
        for f in files {
            all.extend(read_targets(&f));
        }
    }
    let mut seen = std::collections::HashSet::new();
    all.into_iter().filter(|t| !t.name.trim().is_empty() && seen.insert(t.name.to_lowercase())).filter(Target::present).collect()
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
    let v = load_targets(&config_path(), &registry_dir());
    *c = Some((Instant::now(), v.clone()));
    v
}

/// Copies `path` into the target's inbox with its manifest. Returns the queued copy's path.
pub fn send(target: &Target, path: &Path) -> Result<PathBuf, String> {
    if !target.accepts(&path.display().to_string()) {
        return Err(format!("{} doesn't take this kind of file.", target.name));
    }
    match &target.batch {
        Some(b) => send_batch(&target.inbox_path(), path, b),
        None => send_to(&target.inbox_path(), path),
    }
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect()
}

fn send_batch(inbox: &Path, path: &Path, batch: &Batch) -> Result<PathBuf, String> {
    std::fs::create_dir_all(inbox).map_err(|e| format!("Can't create the inbox folder: {e}"))?;
    let name = path.file_name().map(|n| safe_name(&n.to_string_lossy())).ok_or("Not a file")?;
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let manifest_name = safe_name(&batch.manifest);
    if manifest_name.is_empty() || manifest_name.eq_ignore_ascii_case(&name) {
        return Err("The send target's manifest name isn't usable.".into());
    }
    let now = crate::index::now_secs();
    let mut base = format!("{now}-{}", safe_name(&stem));
    let mut n = 2;
    while inbox.join(&base).exists() || inbox.join(format!("{base}.partial")).exists() {
        base = format!("{now}-{}-{n}", safe_name(&stem));
        n += 1;
    }
    let tmp = inbox.join(format!("{base}.partial"));
    let build = || -> Result<(), String> {
        std::fs::create_dir_all(&tmp).map_err(|e| format!("Can't create the send folder: {e}"))?;
        std::fs::copy(path, tmp.join(&name)).map_err(|e| format!("Can't copy the drawing: {e}"))?;
        let mut m = batch.fields.clone();
        m.entry("document").or_insert_with(|| stem.clone().into());
        m.insert("items".into(), serde_json::json!([{ "file": name, "name": stem, "qty": 1 }]));
        std::fs::write(tmp.join(&manifest_name), serde_json::to_vec_pretty(&m).unwrap()).map_err(|e| format!("Can't write the manifest: {e}"))?;
        std::fs::rename(&tmp, inbox.join(&base)).map_err(|e| format!("Can't finish the send: {e}"))
    };
    if let Err(e) = build() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(inbox.join(&base).join(&name))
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
    fn batch_folder_with_manifest_and_extension_filter() {
        let dir = std::env::temp_dir().join(format!("dxfv-batch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Gusset 3.dxf");
        std::fs::write(&src, b"0\nEOF\n").unwrap();
        let inbox = dir.join("Inbox");
        let target: Target = serde_json::from_str(&format!(
            r#"{{"name":"Nester","inbox":{},"extensions":["dxf"],
                "batch":{{"manifest":"send.json","fields":{{"format":"some-send","version":1,"source":"DXF Viewer","focus":true}}}}}}"#,
            serde_json::to_string(&inbox.display().to_string()).unwrap()
        ))
        .unwrap();
        assert!(target.accepts("C:\\a\\b.DXF") && !target.accepts("C:\\a\\b.dwg"));
        let copy = send(&target, &src).unwrap();
        let folder = copy.parent().unwrap();
        assert!(!folder.display().to_string().ends_with(".partial"));
        assert_eq!(std::fs::read(&copy).unwrap(), b"0\nEOF\n");
        let m: serde_json::Value = serde_json::from_slice(&std::fs::read(folder.join("send.json")).unwrap()).unwrap();
        assert_eq!(m["format"], "some-send");
        assert_eq!(m["version"], 1);
        assert_eq!(m["focus"], true);
        assert_eq!(m["document"], "Gusset 3");
        assert_eq!(m["items"], serde_json::json!([{"file": "Gusset 3.dxf", "name": "Gusset 3", "qty": 1}]));
        // nothing half-built is left behind, and a DWG is refused
        let names: Vec<String> = std::fs::read_dir(&inbox).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 1);
        assert!(send(&target, &dir.join("x.dwg")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn registered_targets_show_while_their_program_is_installed() {
        let dir = std::env::temp_dir().join(format!("dxfv-registry-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (app, reg) = (dir.join("App"), dir.join("send-targets.d"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&reg).unwrap();
        let exe = app.join("app.exe");
        std::fs::write(&exe, b"x").unwrap();
        let js = |s: &Path| serde_json::to_string(&s.display().to_string()).unwrap();
        // A registered program (single object), one whose exe is gone, and a hand-edited override.
        std::fs::write(reg.join("a.json"), format!(r#"{{"name":"Nester","inbox":{},"exe":{}}}"#, js(&app.join("Inbox")), js(&exe))).unwrap();
        std::fs::write(reg.join("b.json"), format!(r#"[{{"name":"Gone","inbox":{},"exe":{}}}]"#, js(&app.join("Inbox")), js(&app.join("missing.exe")))).unwrap();
        std::fs::write(reg.join("notes.txt"), b"ignored").unwrap();
        let names = |v: Vec<Target>| v.into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(names(load_targets(&dir.join("none.json"), &reg)), ["Nester"]);
        let config = dir.join("send-targets.json");
        std::fs::write(&config, format!(r#"[{{"name":"nester","inbox":{}}}]"#, js(&app.join("Other")))).unwrap();
        let v = load_targets(&config, &reg);
        assert_eq!(v.len(), 1);
        assert!(v[0].inbox.ends_with("Other"), "the hand-edited entry wins");
        std::fs::remove_file(&exe).unwrap();
        std::fs::remove_file(&config).unwrap();
        assert!(load_targets(&config, &reg).is_empty(), "hidden once the program is uninstalled");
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
