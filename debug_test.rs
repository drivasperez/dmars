use crate::assembler::lexer::Lexer;

fn main() {
    let source = "mov 0, 1";
    let tokens_buf = Lexer::lex(source).unwrap();
    
    println!("Tokens for '{}:'", source);
    for (i, token) in tokens_buf.tokens().iter().enumerate() {
        let kind = token.kind(&tokens_buf);
        let value = token.value(&tokens_buf);
        println!("  {}: {:?} = '{}'", i, kind, value);
    }
}
