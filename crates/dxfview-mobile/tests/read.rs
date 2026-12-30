use dxfview_core::dxf::Prim;
use dxfview_core::geom::{V2, v2};
use dxfview_mobile::{Session, View};
use serde_json::Value;

fn main_value(s: &Session, label: &str) -> f64 {
    let r = s.result();
    let rows = r["m"]["rows"].as_array().unwrap_or_else(|| panic!("nothing measured: {r}"));
    rows.iter().find(|x| x["label"] == label).unwrap_or_else(|| panic!("no {label}: {r}"))["v"].as_f64().unwrap()
}
fn circles(s: &Session) -> Vec<(V2, f64)> {
    s.d.entities.iter().filter_map(|e| match e.prim {
        Prim::Arc { c, r, a0, a1 } if Prim::is_full(a0, a1) => Some((c, r)),
        _ => None,
    }).collect()
}
const PX: f64 = 96.0 / 25.4;

#[test]
fn svg_circle_keeps_its_diameter_and_size_in_mm() {
    let s = Session::open(br##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
      <rect x="10" y="10" width="80" height="30" fill="none" stroke="#f00"/>
      <circle cx="30" cy="20" r="6" fill="none" stroke="#00f"/></svg>"##).unwrap();
    let c = circles(&s);
    assert_eq!(c.len(), 1);
    assert!((c[0].1 / PX - 6.0).abs() < 1e-4, "{:?}", c);
    // Y points up in drawings: 20 mm down from the top of a 50 mm page is 30 mm up.
    assert!((c[0].0 * (1.0 / PX) - v2(30.0, 30.0)).len() < 1e-3, "{:?}", c);
    let i = s.info();
    assert_eq!(i["svg"]["real"], true);
    assert_eq!(i["layers"].as_array().unwrap().len(), 2);
    let e = i["ext"].as_array().unwrap();
    assert!(((e[2].as_f64().unwrap() - e[0].as_f64().unwrap()) / PX - 80.0).abs() < 1e-3);
}

#[test]
fn svg_bezier_circle_and_rounded_corners_are_arcs() {
    // A 10 radius circle the way Illustrator saves it, and a box with 5 radius corners.
    let s = Session::open(br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><g transform="translate(20 30) scale(2)">
      <path d="M20,10c0,5.523-4.477,10-10,10S0,15.523,0,10S4.477,0,10,0S20,4.477,20,10z" stroke="black" fill="none"/></g>
      <rect x="100" y="100" width="60" height="40" rx="5" stroke="black" fill="none"/></svg>"##).unwrap();
    let c = circles(&s);
    assert_eq!(c.len(), 1);
    assert!((c[0].1 - 20.0).abs() < 0.02, "{:?}", c);
    let arcs: Vec<f64> = s.d.entities.iter().filter_map(|e| match e.prim {
        Prim::Arc { r, a0, a1, .. } if !Prim::is_full(a0, a1) => Some(r),
        _ => None,
    }).collect();
    assert_eq!(arcs.len(), 4);
    assert!(arcs.iter().all(|r| (r - 5.0).abs() < 0.01), "{arcs:?}");
    assert_eq!(s.info()["svg"]["real"], false);
}

#[test]
fn svg_ellipse_and_freeform_are_not_called_circles() {
    let s = Session::open(br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
      <ellipse cx="50" cy="50" rx="40" ry="20"/><path d="M0 100C40 60 60 180 120 100" stroke="red" fill="none"/></svg>"##).unwrap();
    assert!(s.d.entities.iter().all(|e| e.kind == "Curve"), "{:?}", s.d.entities.iter().map(|e| e.kind).collect::<Vec<_>>());
    assert_eq!(s.info()["svg"]["picture"], true);
}

#[test]
fn sample_plate_measures_like_the_pc_viewer() {
    let mut s = Session::open(include_bytes!("../../../examples/sample-plate.dxf")).unwrap();
    let c = circles(&s);
    assert!(c.len() >= 2);
    let edge = |c: (V2, f64)| c.0 + V2::polar(0.7) * c.1;
    assert!(s.tap(edge(c[0]), 1e-6, 0.5, 0.0));
    assert!((main_value(&s, "Diameter") - 2.0 * c[0].1).abs() < 1e-9);
    assert!(s.tap(edge(c[1]), 1e-6, 0.5, 0.0));
    assert!((main_value(&s, "Center to center") - c[0].0.dist(c[1].0)).abs() < 1e-9);
    // The same item again un-picks it.
    assert!(s.tap(edge(c[1]), 1e-6, 0.5, 0.0));
    assert_eq!(s.result()["picks"].as_array().unwrap().len(), 1);
    s.clear();
    assert_eq!(s.result()["m"], Value::Null);
}

#[test]
fn a_tap_on_a_small_hole_picks_the_hole_not_its_centre_mark() {
    let mut s = Session::open(include_bytes!("../../../examples/sample-plate.dxf")).unwrap();
    let hole = circles(&s).into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert!(s.tap(hole.0 + v2(0.3, 0.2), 2.0, 5.0, 6.0));
    assert!((main_value(&s, "Diameter") - 2.0 * hole.1).abs() < 1e-9);
    // With the magnifier the centre itself can be picked.
    s.clear();
    assert!(s.tap(hole.0 + v2(0.3, 0.2), 2.0, 5.0, 0.0));
    assert!(s.result()["picks"][0]["snap"].is_string());
}

#[test]
fn render_numbers_are_well_formed_and_on_screen() {
    let s = Session::open(include_bytes!("../../../examples/sample-plate.dxf")).unwrap();
    let mid = s.d.min.lerp(s.d.max, 0.5);
    for scale in [0.001, 1.0, 5.0, 1e5] {
        let mut out = vec![];
        s.render(View { center: mid, scale, w: 400.0, h: 800.0 }, &mut out);
        let mut i = 0;
        while i < out.len() {
            if out[i] == -1.0 {
                i += 2;
                continue;
            }
            let n = out[i] as usize;
            assert!(n >= 2);
            for p in out[i + 1..i + 1 + 2 * n].chunks(2) {
                assert!((-10.0..=410.0).contains(&p[0]) && (-10.0..=810.0).contains(&p[1]), "{p:?} at {scale}");
            }
            i += 1 + 2 * n;
        }
        assert_eq!(i, out.len());
    }
}

#[test]
fn junk_is_refused_with_a_reason() {
    for b in [&b""[..], b"hello there", b"AC1032 but not really a dwg", b"<svg this is broken"] {
        assert!(!Session::open(b).err().expect("must not open").is_empty());
    }
}

/// Writes the same part as DWG in every version and checks it reads back the same size.
#[test]
fn dwg_every_version_reads_natively() {
    use acadrust::types::DxfVersion;
    let src = include_bytes!("../../../examples/sample-plate.dxf");
    let want = Session::open(src).unwrap();
    for v in [DxfVersion::AC1015, DxfVersion::AC1018, DxfVersion::AC1021, DxfVersion::AC1024, DxfVersion::AC1027, DxfVersion::AC1032] {
        let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(&src[..])).unwrap().read().unwrap();
        doc.version = v;
        let bytes = acadrust::DwgWriter::write_to_vec(&doc).unwrap();
        let got = Session::open(&bytes).unwrap_or_else(|e| panic!("{v:?}: {e}"));
        assert_eq!(got.d.entities.len(), want.d.entities.len(), "{v:?}");
        assert!((got.d.min - want.d.min).len() < 1e-6 && (got.d.max - want.d.max).len() < 1e-6, "{v:?}");
        assert_eq!(got.d.insunits, want.d.insunits, "{v:?}");
        assert_eq!(got.info()["kind"], "DWG");
    }
}
