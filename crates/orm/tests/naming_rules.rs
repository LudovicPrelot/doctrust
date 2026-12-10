//! K1.2.c : les règles de `contracts/compat/php/naming.json` se compilent telles quelles
//! sous `clippy -D warnings` : identifiant PHP conservé avec `#[allow(non_snake_case)]`
//! limité à la méthode calquée, mot réservé en identifiant brut, `__construct` en `new`.

use std::path::Path;

/// Type d'essai : seules ses méthodes calquées portent l'exception de nommage.
struct Calque {
    calls: Vec<&'static str>,
}

impl Calque {
    /// `__construct` (règle runtime) → `new`.
    fn new() -> Self {
        Self { calls: Vec::new() }
    }

    /// `wrapInTransaction` (règle kept) : identifiant PHP conservé.
    #[allow(non_snake_case)]
    fn wrapInTransaction<T>(&mut self, func: impl FnOnce(&mut Self) -> T) -> T {
        self.calls.push("wrapInTransaction");
        func(self)
    }

    /// `where` (règle raw_identifier) → `r#where`, variadique → `Vec`.
    fn r#where(&mut self, predicates: Vec<&'static str>) -> &mut Self {
        self.calls.extend(predicates);
        self
    }
}

fn rule_of(symbol: &str, method: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/compat/php/naming.json");
    let naming =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let start = naming
        .find(&format!("\"name\": \"{}\",", symbol.replace('\\', "\\\\")))
        .unwrap_or_else(|| panic!("{symbol} absent de naming.json"));
    let methods = &naming[start..];
    let at = methods
        .find(&format!("\"php\": \"{method}\","))
        .unwrap_or_else(|| panic!("{symbol}::{method} absent de naming.json"));
    let entry = &methods[at..];
    let rust = entry
        .split("\"rust\": ")
        .nth(1)
        .and_then(|s| s.split(',').next());
    let rule = entry
        .split("\"rule\": \"")
        .nth(1)
        .and_then(|s| s.split('"').next());
    format!("{} {}", rust.unwrap_or("?"), rule.unwrap_or("?"))
}

#[test]
fn naming_rules_compile_and_match_the_contract() {
    let mut calque = Calque::new();
    let n = calque.wrapInTransaction(|c| c.r#where(vec!["a", "b"]).calls.len());
    assert_eq!(n, 3);
    assert_eq!(calque.calls, ["wrapInTransaction", "a", "b"]);

    assert_eq!(
        rule_of("Doctrine\\ORM\\EntityManagerInterface", "wrapInTransaction"),
        "\"wrapInTransaction\" kept"
    );
    assert_eq!(
        rule_of("Doctrine\\ORM\\QueryBuilder", "where"),
        "\"r#where\" raw_identifier"
    );
    assert_eq!(
        rule_of("Doctrine\\ORM\\Tools\\SchemaTool", "__construct"),
        "\"new\" runtime"
    );
}
