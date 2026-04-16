use std::fs;
use std::path::PathBuf;
fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("warriors/corpus");
    let mut stack = vec![root];
    let mut paths = Vec::new();
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { stack.push(p); }
            else if p.extension().and_then(|s| s.to_str()) == Some("red") { paths.push(p); }
        }
    }
    paths.sort();
    let mut buckets = std::collections::BTreeMap::<String, usize>::new();
    for p in &paths {
        let src = fs::read_to_string(p).unwrap();
        match dmars::asm::assemble(&src) {
            Ok(_) => {}
            Err(e) => {
                let msg = format!("{e}");
                let key = if msg.contains("FOR not yet") { "FOR".to_string() }
                    else if let Some(idx) = msg.find(':') { msg[..idx].to_string() }
                    else { msg };
                *buckets.entry(key.chars().take(70).collect()).or_default() += 1;
            }
        }
    }
    for (k, v) in buckets.iter().rev() { println!("{v:4}: {k}"); }
}
