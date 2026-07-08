use std::fs;
use std::path::PathBuf;
fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("warriors/corpus");
    let mut stack = vec![root];
    let mut paths = Vec::new();
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|s| s.to_str()) == Some("red") {
                paths.push(p);
            }
        }
    }
    paths.sort();
    let mut buckets = std::collections::BTreeMap::<String, Vec<String>>::new();
    for p in &paths {
        let src = fs::read_to_string(p).unwrap();
        if let Err(e) = dmars::asm::assemble(&src) {
            let msg = format!("{e}");
            let key: String = msg.chars().take(90).collect();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            buckets.entry(key).or_default().push(name);
        }
    }
    for (k, v) in buckets.iter() {
        println!("{:4}: {k}", v.len());
        for name in v.iter().take(3) {
            println!("        {name}");
        }
        if v.len() > 3 {
            println!("        (+{} more)", v.len() - 3);
        }
    }
}
