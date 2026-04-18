use std::collections::HashMap;

pub enum SymbolValue {
    Label(usize),
    Text(String),
    ForCounter(usize),
}

pub struct SymbolTable {
    symbols: HashMap<String, SymbolValue>,
    scopes: Vec<HashMap<String, SymbolValue>>, // for nested for-loops
}

impl SymbolTable {
    pub fn new() -> Self {
        SymbolTable {
            symbols: HashMap::new(),
            scopes: vec![HashMap::new()],
        }
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub fn lookup(&self, name: &str) -> Option<&SymbolValue> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.get(name) {
                return Some(value);
            }
        }

        self.symbols.get(name)
    }

    pub fn define(&mut self, name: String, value: SymbolValue) {
        self.scopes
            .last_mut()
            .unwrap_or(&mut self.symbols)
            .insert(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_symbol_table() {
        let table = SymbolTable::new();
        assert!(table.lookup("nonexistent").is_none());
    }

    #[test]
    fn test_define_and_lookup_label() {
        let mut table = SymbolTable::new();
        table.define("main".to_string(), SymbolValue::Label(100));

        match table.lookup("main") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 100),
            _ => panic!("Expected Label(100)"),
        }
    }

    #[test]
    fn test_define_and_lookup_text() {
        let mut table = SymbolTable::new();
        table.define(
            "message".to_string(),
            SymbolValue::Text("Hello World".to_string()),
        );

        match table.lookup("message") {
            Some(SymbolValue::Text(text)) => assert_eq!(text, "Hello World"),
            _ => panic!("Expected Text"),
        }
    }

    #[test]
    fn test_define_and_lookup_for_counter() {
        let mut table = SymbolTable::new();
        table.define("i".to_string(), SymbolValue::ForCounter(5));

        match table.lookup("i") {
            Some(SymbolValue::ForCounter(count)) => assert_eq!(*count, 5),
            _ => panic!("Expected ForCounter(5)"),
        }
    }

    #[test]
    fn test_lookup_nonexistent_symbol() {
        let table = SymbolTable::new();
        assert!(table.lookup("undefined").is_none());
    }

    #[test]
    fn test_symbol_override_in_global_scope() {
        let mut table = SymbolTable::new();
        table.define("var".to_string(), SymbolValue::Label(10));
        table.define("var".to_string(), SymbolValue::Label(20));

        match table.lookup("var") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 20),
            _ => panic!("Expected Label(20)"),
        }
    }

    #[test]
    fn test_push_and_pop_scope() {
        let mut table = SymbolTable::new();
        table.define("global".to_string(), SymbolValue::Label(100));

        // Push a new scope
        table.push_scope();
        table.define("local".to_string(), SymbolValue::Label(200));

        // Both should be accessible
        assert!(table.lookup("global").is_some());
        assert!(table.lookup("local").is_some());

        // Pop the scope
        table.pop_scope();

        // Only global should be accessible
        assert!(table.lookup("global").is_some());
        assert!(table.lookup("local").is_none());
    }

    #[test]
    fn test_nested_scopes() {
        let mut table = SymbolTable::new();
        table.define("level0".to_string(), SymbolValue::Label(0));

        // First nested scope
        table.push_scope();
        table.define("level1".to_string(), SymbolValue::Label(1));

        // Second nested scope
        table.push_scope();
        table.define("level2".to_string(), SymbolValue::Label(2));

        // All should be accessible
        match table.lookup("level0") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 0),
            _ => panic!("Expected level0"),
        }
        match table.lookup("level1") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 1),
            _ => panic!("Expected level1"),
        }
        match table.lookup("level2") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 2),
            _ => panic!("Expected level2"),
        }

        // Pop one scope
        table.pop_scope();
        assert!(table.lookup("level0").is_some());
        assert!(table.lookup("level1").is_some());
        assert!(table.lookup("level2").is_none());

        // Pop second scope
        table.pop_scope();
        assert!(table.lookup("level0").is_some());
        assert!(table.lookup("level1").is_none());
        assert!(table.lookup("level2").is_none());
    }

    #[test]
    fn test_symbol_shadowing() {
        let mut table = SymbolTable::new();
        table.define("var".to_string(), SymbolValue::Label(100));

        // Shadow in nested scope
        table.push_scope();
        table.define("var".to_string(), SymbolValue::Label(200));

        // Should get the shadowed value
        match table.lookup("var") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 200),
            _ => panic!("Expected shadowed value"),
        }

        // Pop scope, should get original value
        table.pop_scope();
        match table.lookup("var") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 100),
            _ => panic!("Expected original value"),
        }
    }

    #[test]
    fn test_multiple_symbol_types_in_scopes() {
        let mut table = SymbolTable::new();

        // Global scope
        table.define("global_label".to_string(), SymbolValue::Label(100));
        table.define(
            "global_text".to_string(),
            SymbolValue::Text("global".to_string()),
        );

        // Nested scope
        table.push_scope();
        table.define("local_counter".to_string(), SymbolValue::ForCounter(10));
        table.define("local_label".to_string(), SymbolValue::Label(200));

        // Verify all are accessible
        assert!(matches!(
            table.lookup("global_label"),
            Some(SymbolValue::Label(100))
        ));
        assert!(matches!(
            table.lookup("global_text"),
            Some(SymbolValue::Text(_))
        ));
        assert!(matches!(
            table.lookup("local_counter"),
            Some(SymbolValue::ForCounter(10))
        ));
        assert!(matches!(
            table.lookup("local_label"),
            Some(SymbolValue::Label(200))
        ));

        table.pop_scope();

        // Only global symbols accessible
        assert!(table.lookup("global_label").is_some());
        assert!(table.lookup("global_text").is_some());
        assert!(table.lookup("local_counter").is_none());
        assert!(table.lookup("local_label").is_none());
    }

    #[test]
    fn test_scope_isolation() {
        let mut table = SymbolTable::new();

        // Create and pop a scope
        table.push_scope();
        table.define("temp".to_string(), SymbolValue::Label(50));
        table.pop_scope();

        // Create another scope
        table.push_scope();
        // temp should not exist in new scope
        assert!(table.lookup("temp").is_none());

        table.define("temp".to_string(), SymbolValue::Label(75));
        match table.lookup("temp") {
            Some(SymbolValue::Label(addr)) => assert_eq!(*addr, 75),
            _ => panic!("Expected Label(75)"),
        }
    }

    #[test]
    fn test_deep_nesting() {
        let mut table = SymbolTable::new();

        // Create deeply nested scopes
        for i in 0..10 {
            table.push_scope();
            table.define(format!("var{}", i), SymbolValue::Label(i * 10));
        }

        // All should be accessible
        for i in 0..10 {
            match table.lookup(&format!("var{}", i)) {
                Some(SymbolValue::Label(addr)) => assert_eq!(*addr, i * 10),
                _ => panic!("Expected var{}", i),
            }
        }

        // Pop all scopes
        for i in (0..10).rev() {
            table.pop_scope();
            // Only variables from remaining scopes should be accessible
            for j in 0..=i {
                if j < i {
                    assert!(table.lookup(&format!("var{}", j)).is_some());
                } else {
                    assert!(table.lookup(&format!("var{}", j)).is_none());
                }
            }
        }
    }
}
