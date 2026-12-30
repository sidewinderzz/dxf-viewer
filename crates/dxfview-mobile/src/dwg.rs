//! DWG without a converter: acadrust reads the file, and its DXF goes through the same reader as
//! every other drawing, so blocks, dimensions and text behave the same as in a DXF.

use acadrust::io::dwg::{DwgReadOptions, DwgReader};
use dxfview_core::dxf::{self, Drawing};
use std::io::Cursor;

pub fn is_dwg(b: &[u8]) -> bool {
    b.starts_with(b"AC10") || b.starts_with(b"AC1.") || b.starts_with(b"AC2.")
}

pub fn parse(bytes: &[u8]) -> Result<Drawing, String> {
    let read = |o| DwgReader::from_stream_with_options(Cursor::new(bytes), o).read();
    let doc = match read(DwgReadOptions::default()) {
        Ok(doc) => doc,
        // Damaged: show what can be saved, unless that is nothing.
        Err(e) => read(DwgReadOptions::failsafe())
            .ok()
            .filter(|d| d.entities().next().is_some())
            .ok_or_else(|| format!("This DWG cannot be read: {e}"))?,
    };
    let out = acadrust::DxfWriter::new(&doc).write_to_vec().map_err(|e| format!("This DWG cannot be read: {e}"))?;
    drop(doc);
    let mut d = dxf::parse(&out)?;
    // The writer may save a newer version than the file; show the real one.
    d.version = String::from_utf8_lossy(&bytes[..6]).into_owned();
    Ok(d)
}
