use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use dmars::asm::preprocessor::lexer::Lexer;
use std::hint::black_box;

fn load_warrior(name: &str) -> String {
    let warriors_dir = std::env::current_dir().unwrap().join("warriors");
    let warrior_path = warriors_dir.join(format!("{}.red", name));
    std::fs::read_to_string(warrior_path).unwrap()
}

fn lex_warrior(content: &str) -> Vec<dmars::asm::preprocessor::lexer::PToken> {
    let mut lexer = Lexer::new(content);
    lexer.lex_to_end().unwrap();
    lexer.tokens()
}

fn warrior_benchmarks(c: &mut Criterion) {
    let warriors = [
        "aeka",
        "flashpaper",
        "pspace",
        "rave",
        "test_eval",
        "validate",
    ];

    // Load all warriors once
    let warrior_contents: Vec<(String, String)> = warriors
        .iter()
        .map(|name| (name.to_string(), load_warrior(name)))
        .collect();

    // Benchmark each warrior individually
    for (name, content) in &warrior_contents {
        c.bench_with_input(
            BenchmarkId::new("lex_warrior", name),
            content,
            |b, content| b.iter(|| lex_warrior(black_box(content))),
        );
    }

    // Group benchmark for comparison
    c.bench_function("lex_all_warriors", |b| {
        b.iter(|| {
            for (_, content) in &warrior_contents {
                lex_warrior(black_box(content));
            }
        })
    });

    // Benchmark warrior sizes for context
    let mut group = c.benchmark_group("warrior_characteristics");
    for (name, content) in &warrior_contents {
        group.bench_with_input(
            BenchmarkId::new("char_count", name),
            content,
            |b, content| b.iter(|| black_box(content.len())),
        );

        group.bench_with_input(
            BenchmarkId::new("line_count", name),
            content,
            |b, content| b.iter(|| black_box(content.lines().count())),
        );
    }
    group.finish();
}

criterion_group!(benches, warrior_benchmarks);
criterion_main!(benches);
