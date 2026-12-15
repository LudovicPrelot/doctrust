//! Marqueurs du SQL portable des cas.
//!
//! Le corpus écrit ses paramètres en marqueurs positionnels `?`
//! (`contracts/fixtures/README.md`, conventions d'exécution). PostgreSQL les attend
//! numérotés : chaque `?` y devient `$n`, dans l'ordre. Le découpage est celui du
//! `Parser` du DBAL en grammaire SQLite, où `?` est un marqueur et où les littéraux,
//! identifiants entre guillemets et commentaires sont sautés : un `?` qui s'y trouve
//! reste intact. (En grammaire PostgreSQL, `?` est un opérateur jsonb et ne serait
//! jamais signalé.)

use doctrust_dbal::Platform;
use doctrust_dbal::SQL::Parser::Parser;
use doctrust_dbal::SQL::Parser::Visitor::Visitor;

/// Texte à exécuter sur `platform` pour le SQL portable `portable`.
pub fn for_engine(platform: Platform, portable: &str) -> String {
    if platform == Platform::Sqlite {
        return portable.to_owned();
    }
    let mut rewriter = Numbering {
        platform,
        sql: String::with_capacity(portable.len()),
        count: 0,
    };
    Parser::new(Platform::Sqlite).parse(portable, &mut rewriter);
    rewriter.sql
}

/// Recopie le SQL en numérotant les marqueurs positionnels.
struct Numbering {
    platform: Platform,
    sql: String,
    count: usize,
}

impl Visitor for Numbering {
    fn acceptPositionalParameter(&mut self, _sql: &str) {
        self.count += 1;
        let marker = self.platform.platform().placeholder(self.count);
        self.sql.push_str(&marker);
    }

    fn acceptNamedParameter(&mut self, sql: &str) {
        self.sql.push_str(sql);
    }

    fn accept_numbered_parameter(&mut self, sql: &str, _n: usize) {
        self.sql.push_str(sql);
    }

    fn acceptOther(&mut self, sql: &str) {
        self.sql.push_str(sql);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_markers_are_numbered_for_postgres() {
        assert_eq!(
            for_engine(
                Platform::Postgres,
                "INSERT INTO ledger_entry (id, label) VALUES (?, ?)"
            ),
            "INSERT INTO ledger_entry (id, label) VALUES ($1, $2)"
        );
        assert_eq!(
            for_engine(
                Platform::Postgres,
                "UPDATE t SET a = ? WHERE b >= ? AND c = ?"
            ),
            "UPDATE t SET a = $1 WHERE b >= $2 AND c = $3"
        );
    }

    #[test]
    fn sqlite_keeps_the_portable_text() {
        let sql = "SELECT id FROM ledger_entry WHERE id = ? ORDER BY id";
        assert_eq!(for_engine(Platform::Sqlite, sql), sql);
    }

    #[test]
    fn literals_identifiers_and_comments_are_left_untouched() {
        assert_eq!(
            for_engine(
                Platform::Postgres,
                "SELECT '?', \"a?\" FROM t -- ?\nWHERE x = ? /* ? */ AND y = ?"
            ),
            "SELECT '?', \"a?\" FROM t -- ?\nWHERE x = $1 /* ? */ AND y = $2"
        );
        assert_eq!(
            for_engine(Platform::Postgres, "SELECT 'l''été ?' WHERE z = ?"),
            "SELECT 'l''été ?' WHERE z = $1"
        );
    }

    #[test]
    fn a_text_without_markers_is_unchanged() {
        let sql = "SELECT id, label FROM ledger_entry ORDER BY id";
        assert_eq!(for_engine(Platform::Postgres, sql), sql);
    }
}
