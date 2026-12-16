//! Where DXF Viewer keeps its index, previews and settings. Nestor Control's picker uses the
//! same folder, so both apps share one file index and one preview cache.

use std::path::PathBuf;

/// `%LOCALAPPDATA%\DXFViewer` (the temp folder when LOCALAPPDATA is not set).
pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("DXFViewer")
}

/// Version of this library (kept in step with the DXF Viewer app).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
