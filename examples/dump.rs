//! Prints a log as JSON for scripts/crosscheck.py: per message and numeric field, the number of
//! records, the first and last values, and the sum of all finite values.
use ardulog::{analysis::Analysis, dataflash::Log};
use serde_json::{Map, Value, json};

fn main() {
    let path = std::env::args().nth(1).expect("usage: dump <log.bin>");
    let started = std::time::Instant::now();
    let log = Log::parse(std::fs::read(path).expect("cannot read file")).expect("cannot parse");
    let a = Analysis::new(&log);
    eprintln!("parsed and analysed in {:?}; skipped {} bytes, truncated {}", started.elapsed(), log.skipped_bytes, log.truncated);
    eprintln!("{:#?}", a.summary);
    let mut out = Map::new();
    for (f, n) in log.messages() {
        let mut fields = Map::new();
        for field in &f.fields {
            if field.is_numeric() {
                let v: Vec<f64> = log.rows(&f.name).map(|r| r.num(&field.name).unwrap()).collect();
                let finite = || v.iter().filter(|x| x.is_finite());
                fields.insert(field.name.clone(), json!([v[0], v[n - 1], finite().count(), finite().sum::<f64>()]));
            } else if field.kind != b'a' {
                let v: Vec<String> = log.rows(&f.name).map(|r| r.text(&field.name).unwrap()).collect();
                fields.insert(field.name.clone(), json!(v));
            }
        }
        out.insert(f.name.clone(), json!({ "count": n, "fields": Value::Object(fields) }));
    }
    println!("{}", Value::Object(out));
}
