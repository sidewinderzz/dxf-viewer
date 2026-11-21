//! Renders the DXF/DWG icons, then embeds icons + version info + manifest into the exe with windres
//! (from w64devkit locally, or MinGW on CI). If windres is missing the build still succeeds; the exe
//! just has the default icon.

#[path = "src/icon_art.rs"]
mod icon_art;

use std::path::{Path, PathBuf};
use std::process::Command;

fn png(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_art.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let generated = manifest_dir.join("assets").join("generated");
    std::fs::create_dir_all(&generated).unwrap();

    // Window icon for the running app (raw RGBA, so the exe needs no image decoder).
    std::fs::write(out.join("icon64.rgba"), icon_art::render(icon_art::Label::Dxf, 64)).unwrap();

    for (label, name) in [(icon_art::Label::Dxf, "dxf"), (icon_art::Label::Dwg, "dwg")] {
        let big = icon_art::render(label, 256);
        let big_png = png(&big, 256);
        let ico = icon_art::ico(label, &big_png);
        std::fs::write(out.join(format!("{name}.ico")), &ico).unwrap();
        // Copies the installer script and README use.
        std::fs::write(generated.join(format!("{name}.ico")), &ico).unwrap();
        std::fs::write(generated.join(format!("{name}-256.png")), &big_png).unwrap();
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let nums: Vec<u32> = version
        .split(['.', '-', '+'])
        .take(3)
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    let commas = format!("{},{},{},0", nums[0], nums[1], nums[2]);
    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let rc = format!(
        r#"1 ICON "{dxf}"
2 ICON "{dwg}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "DXF Viewer contributors"
      VALUE "LegalCopyright", "MIT License"
      VALUE "FileDescription", "DXF Viewer"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "DXFView"
      VALUE "OriginalFilename", "DXFView.exe"
      VALUE "ProductName", "DXF Viewer"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        dxf = fwd(&out.join("dxf.ico")),
        dwg = fwd(&out.join("dwg.ico")),
        manifest = fwd(&manifest_dir.join("app.manifest")),
    );
    let rc_path = out.join("resources.rc");
    std::fs::write(&rc_path, rc).unwrap();

    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let (fmt, obj) = if msvc {
        ("res", out.join("resources.res"))
    } else {
        ("coff", out.join("resources.o"))
    };
    let candidates: Vec<String> = std::env::var("WINDRES")
        .ok()
        .into_iter()
        .chain(["x86_64-w64-mingw32-windres".into(), "windres".into()])
        .collect();
    for windres in candidates {
        let status = Command::new(&windres)
            .arg(&rc_path)
            .args(["-O", fmt, "-o"])
            .arg(&obj)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bins={}", obj.display());
            return;
        }
    }
    println!("cargo:warning=windres not found: exe will use the default icon (set WINDRES or add w64devkit to PATH)");
}
