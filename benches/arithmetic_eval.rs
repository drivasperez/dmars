use criterion::{Criterion, criterion_group, criterion_main};
use dmars::asm::arith::error::ArithmeticError;
use dmars::asm::arith::eval::ArithmeticEvaluator;
use dmars::asm::arith::lexer::Lexer;
use std::hint::black_box;

fn eval_expression(input: &str) -> Result<i64, ArithmeticError> {
    let buf = Lexer::lex(input).unwrap();
    ArithmeticEvaluator::evaluate(input, &buf)
}

fn essential_benchmarks(c: &mut Criterion) {
    // Basic arithmetic
    c.bench_function("simple addition", |b| {
        b.iter(|| eval_expression(black_box("2 + 3")))
    });

    // Complex expression with precedence
    c.bench_function("complex arithmetic", |b| {
        b.iter(|| eval_expression(black_box("2 + (2 + 2 * (2 + 2 * 3 - 1) - 1)")))
    });

    // Parser complexity
    c.bench_function("nested parentheses", |b| {
        b.iter(|| eval_expression(black_box("((2 + 3) * 4) / (5 - 2)")))
    });

    // Logical operations
    c.bench_function("comparison operations", |b| {
        b.iter(|| eval_expression(black_box("5 > 3 && 2 < 4 || 1 == 1")))
    });

    // Register performance
    c.bench_function("simple register assignment", |b| {
        b.iter(|| eval_expression(black_box("a = 5")))
    });

    c.bench_function("register use", |b| {
        b.iter(|| eval_expression(black_box("(a = 2) * a")))
    });

    // Error handling
    c.bench_function("division by zero", |b| {
        b.iter(|| {
            let _ = eval_expression(black_box("5 / 0"));
        })
    });

    // Scalability test
    c.bench_function("many registers", |b| {
        b.iter(|| {
            eval_expression(black_box(
                "(a=1)+(b=2)+(c=3)+(d=4)+(e=5)+(f=6)+(g=7)+(h=8)+(i=9)+(j=10)",
            ))
        })
    });
}

criterion_group!(benches, essential_benchmarks);
criterion_main!(benches);
