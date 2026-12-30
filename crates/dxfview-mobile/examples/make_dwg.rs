//! Saves a DXF as a DWG, for the phone test: `make_dwg in.dxf out.dwg`.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = acadrust::DxfReader::from_file(&a[1]).expect("open").read().expect("read");
    acadrust::DwgWriter::write_to_file(&a[2], &doc).expect("write");
}
