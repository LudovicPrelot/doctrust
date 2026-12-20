//! Instructions de contrôle de transaction (docs/moteur-rust.md § R2.3 et § R3.1).
//!
//! Classement partagé par le DBAL et les pilotes, à partir des seuls mots de tête :
//! - [`is_transaction_control`] décide du refus, avant tout envoi, d'un SQL passé à
//!   `Transaction::exec` ou `Transaction::query` : `BEGIN`, `COMMIT`, `ROLLBACK`… envoyés
//!   par l'appelant fausseraient l'issue de `commit` (DOCT-120).
//! - [`leading_words`] et [`KEYWORDS`] servent aux pilotes à suivre l'état de la
//!   transaction après `Lease::exec`.
//!
//! La tête d'une instruction se lit après les blancs ASCII, les commentaires `--` et
//! `/* */` et les `;` vides, comme le moteur les lit (`SQL/Parser.rs`) : `/* */`
//! s'imbriquent et `--` finit au `\n` ou au `\r` sous PostgreSQL ; ni l'un ni l'autre sous
//! SQLite, où `--` ne finit qu'au `\n`. Un mot est une suite de caractères d'identifiant
//! (`$` admis après le premier, et tout octet non ASCII, comme dans les deux moteurs) ; un
//! littéral `'…'` ou un identifiant délimité forme un seul jeton, tout autre caractère
//! aussi. `SAVEPOINT"sp"` commence donc par `SAVEPOINT`, `COMMIT$x` et `COMMIT\u{a0}` non.
//! Les pilotes rognent le SQL par [`trim`], jamais par `str::trim`, pour lire les mêmes
//! mots que le refus.
//!
//! Instructions multiples :
//! - SQLite exécute chaque instruction de la chaîne : chacune est examinée. Le découpage
//!   suit la machine d'état de `sqlite3_complete` (`complete.c`) : un `;` hors littéral
//!   et hors commentaire termine l'instruction, sauf dans le corps d'un
//!   `CREATE [TEMP] TRIGGER … BEGIN … END`, qui reste accepté.
//! - PostgreSQL : seule la première instruction non vide compte. Le pilote passe par le
//!   protocole étendu, et le serveur refuse plusieurs commandes dans une instruction
//!   préparée (`42601`) ; découper produirait de faux refus sur `BEGIN ATOMIC … END`.

use crate::value::Platform;
use crate::SQL::Parser::{
    escape_string_prefix, is_ident, line_comment_end, skip_block_comment, skip_quoted,
};

/// Mots qui ouvrent une instruction de contrôle de transaction, dans les deux moteurs.
/// S'y ajoute `PREPARE TRANSACTION` (PostgreSQL), dont le premier mot seul ne suffit
/// pas : `PREPARE nom AS …` prépare une requête.
pub const KEYWORDS: [&str; 8] = [
    "BEGIN",
    "START",
    "COMMIT",
    "END",
    "ROLLBACK",
    "ABORT",
    "SAVEPOINT",
    "RELEASE",
];

/// Vrai si le SQL contient une instruction de contrôle de transaction que le moteur
/// exécuterait : toute instruction de la chaîne sous SQLite, la première sous PostgreSQL.
pub fn is_transaction_control(platform: Platform, sql: &str) -> bool {
    match platform {
        Platform::Sqlite => sqlite_statements(sql)
            .into_iter()
            .any(|start| heads_control(platform, &sql[start..])),
        Platform::Postgres => heads_control(platform, sql),
    }
}

/// Jetons de tête de la première instruction non vide, au plus `max` : mots en
/// majuscules ASCII, littéraux et identifiants délimités tels quels, tout autre
/// caractère seul. La lecture s'arrête au `;` qui termine l'instruction.
pub fn leading_words(platform: Platform, sql: &str, max: usize) -> Vec<String> {
    let bytes = sql.as_bytes();
    let sqlite = platform == Platform::Sqlite;
    let mut words = Vec::new();
    let mut i = skip_trivia(bytes, 0, sqlite, true);
    while words.len() < max && i < bytes.len() && bytes[i] != b';' {
        let end = token_end(bytes, i, sqlite);
        let token = &sql[i..end];
        words.push(if is_ident(bytes[i]) {
            token.to_ascii_uppercase()
        } else {
            token.to_owned()
        });
        i = skip_trivia(bytes, end, sqlite, false);
    }
    words
}

fn heads_control(platform: Platform, sql: &str) -> bool {
    match leading_words(platform, sql, 2).as_slice() {
        [first, ..] if KEYWORDS.contains(&first.as_str()) => true,
        [first, second] => first == "PREPARE" && second == "TRANSACTION",
        _ => false,
    }
}

/// Blanc : espace, `\t`, `\n`, `\v`, `\f`, `\r`, comme PostgreSQL (`space` de `scan.l`).
/// SQLite refuse `\v` (jeton non reconnu) : le lire comme un blanc ne fait refuser qu'un
/// SQL que SQLite refuserait aussi. Aucun caractère non ASCII n'est un blanc : les deux
/// moteurs le lisent comme un caractère d'identifiant.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Le SQL sans ses blancs de début et de fin, au sens de [`is_space`] seulement. À
/// employer à la place de `str::trim`, qui retire aussi les blancs Unicode (U+00A0,
/// U+0085…) : `"COMMIT\u{a0}"`, un seul mot pour les moteurs comme pour
/// [`is_transaction_control`], deviendrait `COMMIT` (DOCT-120).
pub fn trim(sql: &str) -> &str {
    sql.trim_matches(|c: char| u8::try_from(c).is_ok_and(is_space))
}

/// Premier octet après les blancs et commentaires, et les `;` si `semicolons`.
fn skip_trivia(bytes: &[u8], mut i: usize, sqlite: bool, semicolons: bool) -> usize {
    while i < bytes.len() {
        match bytes[i] {
            b if is_space(b) => i += 1,
            b';' if semicolons => i += 1,
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i = line_comment_end(bytes, i, sqlite);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i, !sqlite),
            _ => break,
        }
    }
    i
}

/// Fin (exclue) d'une suite de caractères d'identifiant commencée en `start`.
fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start + 1;
    while end < bytes.len() && (is_ident(bytes[end]) || bytes[end] == b'$') {
        end += 1;
    }
    end
}

/// Fin (exclue) du jeton commencé en `start` (ni blanc, ni commentaire, ni `;`).
fn token_end(bytes: &[u8], start: usize, sqlite: bool) -> usize {
    let quote = |close: u8, backslash: bool| {
        let mut end = skip_quoted(bytes, start, close, backslash);
        // Délimiteur doublé (`'a''b'`) : le jeton continue.
        while close == bytes[start] && bytes.get(end) == Some(&close) {
            end = skip_quoted(bytes, end, close, backslash);
        }
        end
    };
    match bytes[start] {
        b if is_ident(b) => word_end(bytes, start),
        b'\'' => quote(b'\'', !sqlite && escape_string_prefix(bytes, start)),
        b'"' => quote(b'"', false),
        b'`' if sqlite => quote(b'`', false),
        b'[' if sqlite => quote(b']', false),
        _ => start + 1,
    }
}

/// Jetons de la machine d'état de `sqlite3_complete`.
const SEMI: usize = 0;
const WS: usize = 1;
const OTHER: usize = 2;
const EXPLAIN: usize = 3;
const CREATE: usize = 4;
const TEMP: usize = 5;
const TRIGGER: usize = 6;
const END: usize = 7;

/// État suivant, par état (INVALID, START, NORMAL, EXPLAIN, CREATE, TRIGGER, SEMI, END)
/// et par jeton (SEMI, WS, OTHER, EXPLAIN, CREATE, TEMP, TRIGGER, END) : table `trans`
/// de `complete.c`.
const TRANSITIONS: [[u8; 8]; 8] = [
    [1, 0, 2, 3, 4, 2, 2, 2],
    [1, 1, 2, 3, 4, 2, 2, 2],
    [1, 2, 2, 2, 2, 2, 2, 2],
    [1, 3, 3, 2, 4, 2, 2, 2],
    [1, 4, 2, 2, 2, 4, 5, 2],
    [6, 5, 5, 5, 5, 5, 5, 5],
    [6, 6, 5, 5, 5, 5, 5, 7],
    [1, 7, 5, 5, 5, 5, 5, 5],
];

/// État START : un `;` qui y mène termine une instruction.
const START: u8 = 1;

/// Début de chaque instruction d'un SQL SQLite : 0, puis l'octet qui suit chaque `;`
/// terminal d'une instruction non vide. Les `;` d'instructions vides ne comptent pas :
/// chaque début est relu une fois par [`heads_control`], qui saute lui-même les `;`, et
/// l'examen reste linéaire. Un littéral ou un commentaire non fermé court jusqu'à la fin
/// du SQL.
fn sqlite_statements(sql: &str) -> Vec<usize> {
    let bytes = sql.as_bytes();
    let mut starts = vec![0];
    let mut state = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let (token, end) = match bytes[i] {
            b';' => (SEMI, i + 1),
            b if is_space(b) => (WS, i + 1),
            b'-' if bytes.get(i + 1) == Some(&b'-') => (WS, line_comment_end(bytes, i, true)),
            b'/' if bytes.get(i + 1) == Some(&b'*') => (WS, skip_block_comment(bytes, i, false)),
            b @ (b'\'' | b'"' | b'`') => (OTHER, skip_quoted(bytes, i, b, false)),
            b'[' => (OTHER, skip_quoted(bytes, i, b']', false)),
            b if is_ident(b) || b == b'$' => {
                let end = word_end(bytes, i);
                (sqlite_keyword(&bytes[i..end]), end)
            }
            _ => (OTHER, i + 1),
        };
        let next = TRANSITIONS[state][token];
        if token == SEMI && next == START && state != usize::from(START) {
            starts.push(end);
        }
        state = usize::from(next);
        i = end;
    }
    starts
}

fn sqlite_keyword(word: &[u8]) -> usize {
    let is = |keyword: &str| word.eq_ignore_ascii_case(keyword.as_bytes());
    if is("CREATE") {
        CREATE
    } else if is("TRIGGER") {
        TRIGGER
    } else if is("TEMP") || is("TEMPORARY") {
        TEMP
    } else if is("END") {
        END
    } else if is("EXPLAIN") {
        EXPLAIN
    } else {
        OTHER
    }
}

#[cfg(test)]
mod tests {
    use super::{is_transaction_control, leading_words, sqlite_statements, trim};
    use crate::value::Platform::{self, Postgres, Sqlite};

    const BOTH: [Platform; 2] = [Sqlite, Postgres];

    #[test]
    fn control_statements_are_refused_in_both_dialects() {
        for platform in BOTH {
            for sql in [
                "BEGIN",
                "begin immediate",
                "BEGIN TRANSACTION",
                "BEGIN WORK",
                "START TRANSACTION",
                "COMMIT",
                "commit work",
                "COMMIT AND CHAIN",
                "COMMIT PREPARED 'x'",
                "END",
                "end transaction;",
                "ROLLBACK",
                "rollback work",
                "ROLLBACK AND CHAIN",
                "ROLLBACK PREPARED 'x'",
                "ROLLBACK TO SAVEPOINT sp1",
                "ABORT",
                "SAVEPOINT sp1",
                "SAVEPOINT\"sp\"",
                "RELEASE sp1",
                "RELEASE SAVEPOINT sp1",
                "PREPARE TRANSACTION 'x'",
                "prepare transaction 'x'",
                "  \n\t\u{b}\u{c}COMMIT  ",
                "COMMIT;",
                ";COMMIT",
                "; ;\n;COMMIT",
                "-- fin\nCOMMIT",
                "/* fin */ COMMIT",
                "/* a */ -- b\n /* c */ROLLBACK",
                "COMMIT/* x */",
                "ROLLBACK -- annulation",
            ] {
                assert!(
                    is_transaction_control(platform, sql),
                    "{platform:?} : {sql}"
                );
            }
        }
    }

    #[test]
    fn other_statements_are_accepted_in_both_dialects() {
        for platform in BOTH {
            for sql in [
                "",
                "  ",
                ";",
                "-- COMMIT",
                "/* COMMIT */",
                "-- COMMIT\nSELECT 1",
                "/* ROLLBACK */ SELECT 1",
                "SELECT 'COMMIT'",
                "SELECT 1 AS \"COMMIT\"",
                "\"COMMIT\"",
                "'COMMIT'",
                "INSERT INTO t (begin_at, end_date) VALUES (1, 2)",
                "UPDATE rollbacks SET n = 1",
                "SELECT * FROM commit_log",
                "COMMITS",
                "BEGINNING",
                "END_DATE = 1",
                "COMMIT$x",
                "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
                "PREPARE q AS SELECT 1",
                "PREPARE",
                "INSERT OR ROLLBACK INTO t VALUES (1)",
                "EXPLAIN QUERY PLAN SELECT 1",
                "WITH x AS (SELECT 1) SELECT * FROM x",
                // Un caractère non ASCII est un caractère d'identifiant, jamais un blanc :
                // un seul mot, que les moteurs refusent en erreur de syntaxe.
                "COMMIT\u{a0}",
                "\u{a0}END",
                "\u{85}COMMIT",
                "END\u{2028}",
            ] {
                assert!(
                    !is_transaction_control(platform, sql),
                    "{platform:?} : {sql}"
                );
            }
        }
    }

    #[test]
    fn comments_nest_under_postgres_only() {
        let hides = "/* a /* b */ COMMIT */ SELECT 1";
        assert!(!is_transaction_control(Postgres, hides));
        assert!(is_transaction_control(Sqlite, hides));
        let closes = "/* a /* b */ */ COMMIT";
        assert!(is_transaction_control(Postgres, closes));
        assert!(!is_transaction_control(Sqlite, closes));
    }

    #[test]
    fn a_line_comment_ends_at_a_carriage_return_under_postgres_only() {
        // PostgreSQL : `non_newline [^\n\r]` ; SQLite : le commentaire court jusqu'au `\n`.
        assert!(is_transaction_control(Postgres, "-- x\rCOMMIT"));
        assert!(!is_transaction_control(Sqlite, "-- x\rCOMMIT"));
        for platform in BOTH {
            assert!(is_transaction_control(platform, "-- x\r\nCOMMIT"));
        }
        assert_eq!(leading_words(Postgres, "-- x\rcommit", 5), ["COMMIT"]);
        assert!(leading_words(Sqlite, "-- x\rcommit", 5).is_empty());
    }

    #[test]
    fn only_ascii_blanks_are_trimmed() {
        assert_eq!(trim(" \t\u{b}\u{c}COMMIT\r\n"), "COMMIT");
        assert_eq!(trim("\u{a0}COMMIT \n"), "\u{a0}COMMIT");
        assert_eq!(trim("END\u{2028}"), "END\u{2028}");
        assert_eq!(trim(""), "");
    }

    #[test]
    fn empty_sqlite_statements_add_no_start() {
        assert_eq!(sqlite_statements("a;;;b;"), [0, 2, 6]);
        // Linéaire : une longue suite de `;` est relue une fois, pas une fois par `;`.
        let mut sql = ";".repeat(200_000);
        assert!(!is_transaction_control(Sqlite, &sql));
        sql.push_str("COMMIT");
        assert!(is_transaction_control(Sqlite, &sql));
        let mut sql = "SELECT 1;".repeat(20_000);
        sql.push_str(&" ;".repeat(100_000));
        assert!(!is_transaction_control(Sqlite, &sql));
    }

    #[test]
    fn every_sqlite_statement_is_examined() {
        for sql in [
            "INSERT INTO t VALUES (1); COMMIT",
            "INSERT INTO t VALUES (1);COMMIT;",
            "SELECT 1; END",
            "SELECT 1;\n-- puis\nROLLBACK",
            "SELECT 1; /* puis */ begin",
            "SELECT 1;;; SAVEPOINT sp9",
            "SELECT 'a''b'; COMMIT",
            "CREATE TABLE t (a); RELEASE sp1",
            "CREATE TEMP TABLE t (a); COMMIT",
            "CREATE TRIGGER tr AFTER INSERT ON a BEGIN DELETE FROM b; END; COMMIT",
            "CREATE TRIGGER tr AFTER INSERT ON a BEGIN DELETE FROM b; END; END",
        ] {
            assert!(is_transaction_control(Sqlite, sql), "{sql}");
        }
        for sql in [
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)",
            "SELECT ';COMMIT'",
            "SELECT \";COMMIT\"",
            "SELECT `;COMMIT`",
            "SELECT [a;COMMIT]",
            "SELECT 1 -- ; COMMIT",
            "SELECT 1 /* ; COMMIT */",
            "SELECT 'a'';COMMIT'",
            "SELECT 1; SELECT 2;",
            "CREATE TRIGGER tr AFTER INSERT ON a BEGIN DELETE FROM b; END",
            "CREATE TEMP TRIGGER tr AFTER INSERT ON a BEGIN \
             INSERT INTO b VALUES (1); UPDATE c SET n = n + 1; END;",
            "create temporary trigger tr before delete on a begin \
             select case when 1 then 2 end; end; select 1",
            "EXPLAIN CREATE TRIGGER tr AFTER INSERT ON a BEGIN DELETE FROM b; END",
            "SELECT 'unclosed; COMMIT",
            "SELECT 1 /* unclosed; COMMIT",
        ] {
            assert!(!is_transaction_control(Sqlite, sql), "{sql}");
        }
    }

    #[test]
    fn only_the_first_postgres_statement_counts() {
        // Le serveur refuse plusieurs commandes dans une instruction préparée (42601).
        for sql in [
            "SELECT 1; COMMIT",
            "INSERT INTO t VALUES (1); ROLLBACK",
            "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; END",
            "DO $$BEGIN COMMIT; END$$",
            "SELECT E'\\'; COMMIT'",
        ] {
            assert!(!is_transaction_control(Postgres, sql), "{sql}");
        }
        assert!(is_transaction_control(Postgres, ";; COMMIT; SELECT 1"));
    }

    #[test]
    fn leading_words_keep_delimited_tokens_whole() {
        let words = |platform, sql| leading_words(platform, sql, 5);
        assert_eq!(words(Sqlite, "  begin immediate;"), ["BEGIN", "IMMEDIATE"]);
        assert_eq!(
            words(Postgres, "/* x */ rollback to savepoint sp1"),
            ["ROLLBACK", "TO", "SAVEPOINT", "SP1"]
        );
        assert_eq!(
            words(Sqlite, "SAVEPOINT \"my sp\""),
            ["SAVEPOINT", "\"my sp\""]
        );
        assert_eq!(words(Sqlite, "SAVEPOINT [my sp]"), ["SAVEPOINT", "[my sp]"]);
        assert_eq!(
            words(Postgres, "SAVEPOINT 'a''b' x"),
            ["SAVEPOINT", "'a''b'", "X"]
        );
        assert_eq!(words(Sqlite, "SAVEPOINT\"sp\""), ["SAVEPOINT", "\"sp\""]);
        assert_eq!(
            words(Postgres, "INSERT INTO t VALUES (1)"),
            ["INSERT", "INTO", "T", "VALUES", "("]
        );
        assert_eq!(words(Postgres, ";; COMMIT; BEGIN"), ["COMMIT"]);
        assert_eq!(words(Postgres, "commit -- fin"), ["COMMIT"]);
        assert!(words(Sqlite, " -- rien\n").is_empty());
        assert!(leading_words(Sqlite, "COMMIT", 0).is_empty());
    }
}
