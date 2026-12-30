//! `cargo run -p dxfview-mobile --example check -- file…` prints what the Android reader sees.
fn main() {
    for f in std::env::args().skip(1) {
        let b = std::fs::read(&f).expect("read");
        let t = std::time::Instant::now();
        match dxfview_mobile::Session::open(&b) {
            Ok(s) => {
                let mut kinds = std::collections::BTreeMap::new();
                s.d.entities.iter().for_each(|e| *kinds.entry(e.kind).or_insert(0) += 1);
                let i = s.info();
                println!("{f}\n  {} {} units={} ext={} {kinds:?} skipped={} {} ms", i["kind"], i["version"], i["units"], i["ext"], i["skipped"], t.elapsed().as_millis());
            }
            Err(e) => println!("{f}\n  ERROR {e}"),
        }
    }
}
