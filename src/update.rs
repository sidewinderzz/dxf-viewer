//! Self-update: four seconds after startup and every four hours,
//! look in the local update folder first (default `Downloads\DXF-Viewer-Updates`), then GitHub
//! Releases. A newer `DXF-Viewer-X.Y.Z-setup.exe` is copied/downloaded into a verified cache and
//! offered with a "Restart and update" button, which runs the installer silently and reopens the
//! current drawing.
//!
//! GitHub requests work anonymously for a public repo; for a private repo save a read-only token
//! (Help → Updates) or set `DXF_VIEWER_GITHUB_TOKEN`. Storage downloads never carry the token. Network
//! I/O goes through the `curl` that ships with Windows 10/11, so the exe needs no TLS stack.

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const REPO: &str = "sidewinderzz/dxf-viewer";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const ASSET_PREFIX: &str = "DXF-Viewer-";
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(4);
const CHECK_EVERY: Duration = Duration::from_secs(4 * 3600);

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    /// GitHub had nothing we could see (no releases, private without token, checks disabled…). Not an error.
    NoGitHub(String),
    Downloading(String),
    Ready { version: String, path: PathBuf, notes: String },
    Error(String),
}

pub struct Updater {
    state: Arc<Mutex<Status>>,
    busy: Arc<AtomicBool>,
    check_error: Arc<Mutex<Option<String>>>,
    started: Instant,
    last_check: Option<Instant>,
    check_now: bool,
    pub show: bool,
    announced: Option<String>,
    token_draft: String,
    token_note: Option<String>,
    token_open: Option<bool>,
    settings: UpdateSettings,
    folder_draft: String,
    settings_note: Option<String>,
}

impl Updater {
    pub fn new() -> Self {
        let settings = UpdateSettings::load();
        Updater {
            state: Arc::new(Mutex::new(Status::Idle)),
            busy: Arc::new(AtomicBool::new(false)),
            check_error: Arc::new(Mutex::new(None)),
            started: Instant::now(),
            last_check: None,
            check_now: false,
            show: false,
            announced: None,
            token_draft: String::new(),
            token_note: None,
            token_open: None,
            folder_draft: settings.folder.to_string_lossy().into_owned(),
            settings,
            settings_note: None,
        }
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().clone()
    }

    /// Call once per frame: starts the launch / periodic check and pops the window open when an update is ready.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Status::Ready { version, .. } = self.status()
            && self.announced.as_deref() != Some(version.as_str())
        {
            self.announced = Some(version);
            self.show = true;
        }
        let due = match self.last_check {
            None => self.started.elapsed() >= FIRST_CHECK_AFTER,
            Some(t) => t.elapsed() >= CHECK_EVERY,
        };
        if (due || self.check_now) && !self.busy.load(Ordering::SeqCst) {
            self.check_now = false;
            self.last_check = Some(Instant::now());
            self.spawn_check(ctx.clone());
        }
        // Wake up for the first check and for background status changes without spinning.
        let next = match self.last_check {
            None => FIRST_CHECK_AFTER.saturating_sub(self.started.elapsed()),
            Some(_) if self.busy.load(Ordering::SeqCst) => Duration::from_millis(500),
            Some(t) => CHECK_EVERY.saturating_sub(t.elapsed()),
        };
        ctx.request_repaint_after(next.max(Duration::from_millis(100)));
    }

    fn spawn_check(&self, ctx: egui::Context) {
        let previous = self.status();
        let token = token();
        let settings = UpdateSettings::load();
        self.busy.store(true, Ordering::SeqCst);
        *self.check_error.lock().unwrap() = None;
        *self.state.lock().unwrap() = Status::Checking;
        let (state, busy) = (self.state.clone(), self.busy.clone());
        let check_error = self.check_error.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let cache = data_dir().join("updates");
                if settings.local_enabled
                    && let Some(ready) = check_local_folder(&settings.folder, VERSION, &cache)?
                {
                    return Ok(Some(ready));
                }
                if !settings.github_enabled {
                    return Ok(Some(Status::NoGitHub("GitHub checks are turned off.".into())));
                }
                check_and_download(&api_base(), token.as_deref(), VERSION, &state, &ctx, &cache)
            })();
            let (next, warning) = finish_check(previous, result);
            *state.lock().unwrap() = next;
            *check_error.lock().unwrap() = warning;
            busy.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }
}

// A transient check/download failure must not discard a previously verified installer.
fn finish_check(previous: Status, result: Result<Option<Status>, String>) -> (Status, Option<String>) {
    match result {
        Ok(Some(ready)) => (ready, None),
        Ok(None) => (Status::UpToDate, None),
        Err(error) if matches!(previous, Status::Ready { .. }) => (previous, Some(error)),
        Err(error) => (Status::Error(error), None),
    }
}

// ------------------------------------------------------------------ paths, token, settings

pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("DXFViewer")
}

fn token_path() -> PathBuf {
    data_dir().join("github-token.txt")
}

fn token() -> Option<String> {
    let t = std::env::var("DXF_VIEWER_GITHUB_TOKEN")
        .ok()
        .or_else(|| std::fs::read_to_string(token_path()).ok())?;
    let t = t.trim().to_string();
    (!t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(t)
}

fn api_base() -> String {
    std::env::var("DXF_VIEWER_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".into())
}

pub fn default_local_folder() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(data_dir)
        .join("Downloads")
        .join("DXF-Viewer-Updates")
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct UpdateSettings {
    local_enabled: bool,
    folder: PathBuf,
    github_enabled: bool,
}
impl Default for UpdateSettings {
    fn default() -> Self {
        Self { local_enabled: true, folder: default_local_folder(), github_enabled: true }
    }
}
impl UpdateSettings {
    fn load() -> Self {
        std::fs::read(data_dir().join("update-settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self) -> Result<(), String> {
        if !self.folder.is_absolute() {
            return Err("Choose an absolute update folder path.".into());
        }
        if self.local_enabled {
            std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        }
        std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
        std::fs::write(
            data_dir().join("update-settings.json"),
            serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
}

fn local_version(name: &str) -> Option<&str> {
    let version = name.strip_prefix(ASSET_PREFIX)?.strip_suffix("-setup.exe")?;
    let parts: Vec<_> = version.split('.').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok()))
    .then_some(version)
}

fn check_local_folder(folder: &Path, current: &str, cache: &Path) -> Result<Option<Status>, String> {
    use sha2::{Digest, Sha256};
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read local update folder {}: {e}", folder.display())),
    };
    let mut newest: Option<(String, PathBuf)> = None;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(version) = name.to_str().and_then(local_version) else { continue };
        if is_newer(version, current) && newest.as_ref().is_none_or(|(v, _)| is_newer(version, v)) {
            newest = Some((version.into(), entry.path()));
        }
    }
    let Some((version, source)) = newest else { return Ok(None) };
    let before = std::fs::metadata(&source).map_err(|e| e.to_string())?;
    if !(64..=256 * 1024 * 1024).contains(&before.len()) {
        return Err("Local installer is empty, incomplete or too large.".into());
    }
    let bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
    let after = std::fs::metadata(&source).map_err(|e| e.to_string())?;
    if before.len() != bytes.len() as u64 || before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("Local installer changed while reading; finish copying it and check again.".into());
    }
    if !bytes.starts_with(b"MZ") {
        return Err("Local installer is not a Windows executable.".into());
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let dest_dir = cache.join("local").join(&digest);
    std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let dest = dest_dir.join(source.file_name().ok_or("Missing installer filename")?);
    if !dest.exists() {
        let part = dest.with_extension("exe.part");
        std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    }
    if !checksum_ok(&dest, Some(&format!("sha256:{digest}"))) {
        return Err("Cached local installer failed its checksum.".into());
    }
    Ok(Some(Status::Ready {
        version,
        path: dest,
        notes: format!(
            "Local update from {}. User-provided installer; not authenticated by GitHub. SHA256: {digest}",
            source.display()
        ),
    }))
}

// ------------------------------------------------------------------ version compare

pub fn parse_version(s: &str) -> Option<Vec<u32>> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split(['-', '+']).next()?;
    let v: Option<Vec<u32>> = s.split('.').map(|p| p.parse().ok()).collect();
    v.filter(|v| !v.is_empty())
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

// ------------------------------------------------------------------ curl plumbing

fn curl(args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("curl");
    let mut visible = Vec::new();
    let mut config = String::new();
    let mut i = 0;
    while i < args.len() {
        // Keep the token out of the process command line: pass auth headers through a stdin config.
        if args[i] == "-H" && args.get(i + 1).is_some_and(|h| h.starts_with("Authorization:")) {
            config.push_str(&format!("header = \"{}\"\n", args[i + 1].replace('\\', "\\\\").replace('"', "\\\"")));
            i += 2;
        } else {
            visible.push(args[i]);
            i += 1;
        }
    }
    cmd.args(["-sS", "--connect-timeout", "15", "--max-time", "900", "--config", "-"])
        .args(visible)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("Could not run curl: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("Missing curl input")?
        .write_all(config.as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "Network request failed (curl exit {:?}). Check the connection and retry.",
            out.status.code()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn headers(token: Option<&str>, accept: &str) -> Vec<String> {
    let mut h = vec![
        "-H".into(),
        format!("Accept: {accept}"),
        "-H".into(),
        "User-Agent: DXF-Viewer-updater".into(),
    ];
    if let Some(token) = token {
        h.push("-H".into());
        h.push(format!("Authorization: Bearer {token}"));
    }
    h
}

/// GET a GitHub API url. Returns (http status, redirect url); the body goes to `body_to`.
fn api_get(url: &str, token: Option<&str>, accept: &str, body_to: &Path) -> Result<(u16, String), String> {
    let h = headers(token, accept);
    let mut args: Vec<&str> = h.iter().map(|s| s.as_str()).collect();
    let body = body_to.to_string_lossy().to_string();
    args.extend(["-o", &body, "-w", "%{http_code} %{redirect_url}", url]);
    let out = curl(&args)?;
    let (code, redirect) = out.split_once(' ').unwrap_or((out.as_str(), ""));
    Ok((code.trim().parse().unwrap_or(0), redirect.trim().to_string()))
}

fn explain(code: u16, has_token: bool) -> String {
    match code {
        401 => "GitHub rejected the access token (expired or mistyped). Make a new one and paste it in.".into(),
        403 => "GitHub refused the request (token lacks access, or rate limit). Try again later.".into(),
        404 => format!("GitHub answered HTTP {code}."),
        c => format!("GitHub answered HTTP {c}{}.", if has_token { "" } else { " (no token)" }),
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    /// "sha256:<hex>" as GitHub reports it for uploaded assets.
    #[serde(default)]
    digest: Option<String>,
}

fn check_and_download(
    api: &str,
    token: Option<&str>,
    current: &str,
    state: &Arc<Mutex<Status>>,
    ctx: &egui::Context,
    download_dir: &Path,
) -> Result<Option<Status>, String> {
    let dir = download_dir.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let body_file = dir.join("release.json");
    let (code, _) = api_get(
        &format!("{api}/repos/{REPO}/releases/latest"),
        token,
        "application/vnd.github+json",
        &body_file,
    )?;
    if code == 404 {
        let _ = std::fs::remove_file(&body_file);
        return Ok(Some(Status::NoGitHub(if token.is_some() {
            format!("No published GitHub release is visible for {REPO}.")
        } else {
            format!("No public GitHub release for {REPO}. If the repository is private, add a read-only token below.")
        })));
    }
    if code != 200 {
        let _ = std::fs::remove_file(&body_file);
        return Err(explain(code, token.is_some()));
    }
    let rel: Release = serde_json::from_str(&std::fs::read_to_string(&body_file).map_err(|e| e.to_string())?)
        .map_err(|e| format!("unreadable release info: {e}"))?;
    let _ = std::fs::remove_file(&body_file);
    let version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&version, current) {
        return Ok(None);
    }
    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.ends_with("-setup.exe"))
        .ok_or_else(|| format!("release {} has no setup.exe attached", rel.tag_name))?;
    *state.lock().unwrap() = Status::Downloading(version.clone());
    ctx.request_repaint();

    if !safe_asset_name(&asset.name) {
        return Err("Invalid installer asset name".into());
    }
    let dest = dir.join(&asset.name);
    let notes = rel.body.trim().chars().take(600).collect::<String>();
    if std::fs::metadata(&dest).map(|m| m.len() == asset.size).unwrap_or(false)
        && checksum_ok(&dest, asset.digest.as_deref())
    {
        return Ok(Some(Status::Ready { version, path: dest, notes }));
    }
    // Ask the API for the download (it answers with a redirect to a signed URL), then fetch that
    // URL with no token, since the storage host would reject it.
    let (code, redirect) = api_get(
        &format!("{api}/repos/{REPO}/releases/assets/{}", asset.id),
        token,
        "application/octet-stream",
        &dir.join("redirect.tmp"),
    )?;
    let _ = std::fs::remove_file(dir.join("redirect.tmp"));
    let part = dir.join(format!("{}.part", asset.name));
    let part_s = part.to_string_lossy().to_string();
    if (300..400).contains(&code) && !redirect.is_empty() {
        let out = curl(&["-L", "-o", &part_s, "-w", "%{http_code}", &redirect])?;
        if out.trim() != "200" {
            let _ = std::fs::remove_file(&part);
            return Err(format!("download failed (HTTP {})", out.trim()));
        }
    } else if code == 200 {
        let h = headers(token, "application/octet-stream");
        let mut args: Vec<&str> = h.iter().map(|s| s.as_str()).collect();
        let url = format!("{api}/repos/{REPO}/releases/assets/{}", asset.id);
        args.extend(["-o", &part_s, url.as_str()]);
        curl(&args)?;
    } else {
        return Err(explain(code, token.is_some()));
    }
    let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let is_exe = std::fs::read(&part).map(|b| b.starts_with(b"MZ")).unwrap_or(false);
    if len != asset.size || !is_exe {
        let _ = std::fs::remove_file(&part);
        return Err(format!("download was incomplete ({len} of {} bytes)", asset.size));
    }
    if !checksum_ok(&part, asset.digest.as_deref()) {
        let _ = std::fs::remove_file(&part);
        return Err("downloaded installer failed its checksum, so it was discarded".into());
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.path() != dest && e.path().extension().is_some_and(|x| x == "exe") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(Some(Status::Ready { version, path: dest, notes }))
}

/// True when the file matches the reported sha256 (or when none was reported).
fn checksum_ok(path: &Path, digest: Option<&str>) -> bool {
    use sha2::{Digest, Sha256};
    let Some(want) = digest.and_then(|d| d.strip_prefix("sha256:")) else { return true };
    let Ok(bytes) = std::fs::read(path) else { return false };
    let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    got.eq_ignore_ascii_case(want)
}

fn safe_asset_name(name: &str) -> bool {
    name.starts_with(ASSET_PREFIX)
        && name.ends_with("-setup.exe")
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

// ------------------------------------------------------------------ UI

impl Updater {
    pub fn set_error(&mut self, error: String) {
        *self.state.lock().unwrap() = Status::Error(error);
    }

    pub fn chip(&mut self, ui: &mut egui::Ui) {
        let (label, hot) = match self.status() {
            Status::Ready { version, .. } => (format!("Update {version} ready"), true),
            Status::Downloading(v) => (format!("Downloading {v}…"), false),
            _ => (format!("v{VERSION}"), false),
        };
        let text = if hot { RichText::new(label).color(crate::theme::ACCENT).strong() } else { RichText::new(label) };
        if ui.small_button(text).on_hover_text("Updates").clicked() {
            self.show = true;
        }
    }

    /// Returns the installer path when the user clicks "Restart and update".
    pub fn window(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        if !self.show {
            return None;
        }
        let mut open = true;
        let mut install = None;
        egui::Window::new("DXF Viewer updates")
            .open(&mut open)
            .collapsible(false)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(format!("DXF Viewer {VERSION}")).strong());
                match &self.status() {
                    Status::Ready { version, path, notes } => {
                        ui.label(format!("Version {version} is ready to install."));
                        ui.label(RichText::new(notes).small());
                        ui.label("The viewer closes, installs the update and reopens this drawing.");
                        if ui.button(RichText::new("Restart and update").strong()).clicked() {
                            install = Some(path.clone());
                        }
                    }
                    Status::Idle => {
                        ui.label("Checks a few seconds after startup and every four hours.");
                    }
                    Status::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking the local folder and GitHub…");
                        });
                    }
                    Status::Downloading(v) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("Downloading {v}…"));
                        });
                    }
                    Status::UpToDate => {
                        ui.label("You are on the latest version.");
                    }
                    Status::NoGitHub(msg) => {
                        ui.label("No newer installer in the local folder.");
                        ui.label(RichText::new(msg).weak());
                    }
                    Status::Error(e) => {
                        ui.label(RichText::new(e).color(crate::theme::ERR));
                    }
                }
                if let Some(error) = self.check_error.lock().unwrap().as_ref() {
                    ui.label(
                        RichText::new(format!("Latest check failed: {error}. The update found earlier is still available."))
                            .color(crate::theme::WARN),
                    );
                }
                if ui.add_enabled(!self.busy.load(Ordering::SeqCst), egui::Button::new("Check now")).clicked() {
                    self.check_now = true;
                }
                ui.separator();
                egui::CollapsingHeader::new("Local update folder").default_open(true).show(ui, |ui| {
                    ui.checkbox(&mut self.settings.local_enabled, "Check this folder first");
                    ui.add(egui::TextEdit::singleline(&mut self.folder_draft).desired_width(f32::INFINITY));
                    ui.horizontal(|ui| {
                        if ui.button("Browse…").clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            self.folder_draft = folder.to_string_lossy().into_owned();
                        }
                        if ui.button("Open folder").clicked() {
                            let _ = std::fs::create_dir_all(&self.folder_draft);
                            let _ = Command::new("explorer").arg(&self.folder_draft).spawn();
                        }
                    });
                    ui.label(
                        RichText::new(
                            "Drop DXF-Viewer-X.Y.Z-setup.exe here (scripts/build.ps1 does this for you). \
                             Only newer versions are offered. Local installers are not authenticated, so use a folder you trust.",
                        )
                        .small(),
                    );
                });
                egui::CollapsingHeader::new("GitHub releases").default_open(false).show(ui, |ui| {
                    ui.checkbox(&mut self.settings.github_enabled, format!("Check github.com/{REPO}"));
                    let have = token().is_some();
                    egui::CollapsingHeader::new(if have { "Access token saved" } else { "Access token (private repo only)" })
                        .default_open(false)
                        .open(self.token_open.take())
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Only needed if {REPO} is private: GitHub → Settings → Developer settings → \
                                     Fine-grained token, repository {REPO}, Contents: Read-only."
                                ))
                                .small(),
                            );
                            ui.add(egui::TextEdit::singleline(&mut self.token_draft).password(true).desired_width(f32::INFINITY));
                            if ui
                                .add_enabled(!self.token_draft.trim().is_empty(), egui::Button::new("Save token & check"))
                                .clicked()
                            {
                                let value = self.token_draft.trim().to_string();
                                self.token_draft.clear();
                                if !value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                                    self.set_error("Token contains invalid characters.".into());
                                } else {
                                    match std::fs::create_dir_all(data_dir()).and_then(|_| std::fs::write(token_path(), value)) {
                                        Ok(()) => {
                                            self.token_note = Some("Saved locally; checking for updates.".into());
                                            self.token_open = Some(false);
                                            self.check_now = true;
                                        }
                                        Err(e) => self.set_error(format!("Token could not be saved: {e}")),
                                    }
                                }
                            }
                            if have && ui.button("Remove saved token").clicked() {
                                match std::fs::remove_file(token_path()) {
                                    Ok(()) => self.token_note = Some("Local token removed.".into()),
                                    Err(e) => self.set_error(e.to_string()),
                                }
                            }
                            if let Some(note) = &self.token_note {
                                ui.label(note);
                            }
                        });
                });
                if ui.button("Save settings & check").clicked() {
                    self.settings.folder = PathBuf::from(self.folder_draft.trim());
                    match self.settings.save() {
                        Ok(()) => {
                            self.settings_note = Some("Saved. Checking for updates.".into());
                            self.check_now = true;
                        }
                        Err(e) => self.settings_note = Some(e),
                    }
                }
                if let Some(note) = &self.settings_note {
                    ui.label(note);
                }
                ui.collapsing("Changes in this version", |ui| {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.label(include_str!("../CHANGELOG.md"));
                    });
                });
            });
        self.show = open;
        install
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "dxfviewer-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ))
    }

    #[test]
    fn local_folder_selects_numeric_newest_and_caches_an_immutable_copy() {
        let root = temp("local-update");
        let source = root.join("source");
        let cache = root.join("cache");
        std::fs::create_dir_all(&source).unwrap();
        let mut payload = vec![0u8; 128];
        payload[..2].copy_from_slice(b"MZ");
        for name in [
            "DXF-Viewer-0.1.9-setup.exe",
            "DXF-Viewer-0.1.10-setup.exe",
            "DXF-Viewer-99.0.0-setup.exe.part",
            "Other-99.0.0-setup.exe",
        ] {
            std::fs::write(source.join(name), &payload).unwrap();
        }
        let Some(Status::Ready { version, path, .. }) = check_local_folder(&source, "0.1.8", &cache).unwrap() else {
            panic!("No local installer")
        };
        assert_eq!(version, "0.1.10");
        assert!(path.starts_with(&cache));
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        std::fs::write(source.join("DXF-Viewer-0.1.10-setup.exe"), b"incomplete").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        assert!(check_local_folder(&source, "0.1.8", &cache).is_err());
        assert!(check_local_folder(&source, "0.1.10", &cache).unwrap().is_none());
        assert!(check_local_folder(&root.join("missing"), "0.1.8", &cache).unwrap().is_none());
        for name in ["DXF-Viewer-1.0-setup.exe", "DXF-Viewer-1.0.0-beta-setup.exe", "DXF-Viewer-../x-setup.exe"] {
            assert!(local_version(name).is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recheck_keeps_ready_update_on_failure() {
        let ready = |v: &str| Status::Ready { version: v.into(), path: format!("DXF-Viewer-{v}-setup.exe").into(), notes: String::new() };
        assert_eq!(finish_check(ready("0.1.1"), Ok(Some(ready("0.1.2")))), (ready("0.1.2"), None));
        assert_eq!(finish_check(ready("0.1.1"), Err("offline".into())), (ready("0.1.1"), Some("offline".into())));
        assert_eq!(finish_check(Status::Idle, Err("x".into())), (Status::Error("x".into()), None));
        assert_eq!(finish_check(ready("0.1.1"), Ok(None)), (Status::UpToDate, None));
    }

    #[test]
    fn version_and_asset_validation() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(safe_asset_name("DXF-Viewer-0.2.0-setup.exe"));
        assert!(!safe_asset_name("../../bad-setup.exe"));
    }

    #[test]
    fn github_redirect_keeps_token_off_storage_host_and_checks_digest() {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let payload = b"MZ-local-updater-test-payload".to_vec();
        let digest = format!("{:x}", Sha256::digest(&payload));
        let expected = payload.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut buffer = [0; 8192];
                let n = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..n]);
                let (status, extra, body) = if request.starts_with(&format!("GET /repos/{REPO}/releases/latest ")) {
                    assert!(request.contains("Bearer test_token"));
                    (
                        "200 OK",
                        String::new(),
                        format!(
                            r#"{{"tag_name":"v99.0.0","assets":[{{"id":1,"name":"DXF-Viewer-99.0.0-setup.exe","size":{},"digest":"sha256:{}"}}]}}"#,
                            payload.len(),
                            digest
                        )
                        .into_bytes(),
                    )
                } else if request.starts_with(&format!("GET /repos/{REPO}/releases/assets/1 ")) {
                    assert!(request.contains("Bearer test_token"));
                    ("302 Found", format!("Location: http://127.0.0.1:{port}/blob\r\n"), vec![])
                } else {
                    assert!(request.starts_with("GET /blob "));
                    assert!(!request.contains("Bearer"));
                    ("200 OK", String::new(), payload.clone())
                };
                write!(stream, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let dir = temp("gh-update");
        let state = Arc::new(Mutex::new(Status::Idle));
        let result = check_and_download(
            &format!("http://127.0.0.1:{port}"),
            Some("test_token"),
            "0.1.0",
            &state,
            &egui::Context::default(),
            &dir,
        )
        .unwrap();
        let Some(Status::Ready { path, .. }) = result else { panic!("No downloaded installer") };
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        assert!(!checksum_ok(&path, Some("sha256:bad")));
        server.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
