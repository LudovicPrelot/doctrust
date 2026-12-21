//! Instructions de contrôle de transaction (docs/moteur-rust.md § R2.3 et § R3.1).
//!
//! Classement partagé par le DBAL et les pilotes, à partir des seuls mots de tête :
//! - [`is_transaction_control`] décide du refus, avant tout envoi, d'un SQL passé à
//!   `Transaction::exec` ou `Transaction::query` : `BEGIN`, `COMMIT`, `ROLLBACK`… envoyés
//!   par l'appelant fausseraient l'issue de `commit` (DOCT-120).
//! - [`Control::of`] classe une instruction pour les pilotes, qui suivent l'état de la
//!   transaction après `Lease::exec` : la table des formes y suit la grammaire de chaque
//!   moteur, formes longues comprises (DOCT-121). Une instruction que le refus voit comme
//!   une instruction de contrôle n'y est jamais `Other`, et une instruction qu'il accepte
//!   y est toujours `Other`. [`Control::state_after`] en déduit l'état
//!   ([`TransactionState`]) que suivent les deux pilotes.
//!
//! La tête d'une instruction se lit après les blancs ASCII, les commentaires `--` et
//! `/* */` et les `;` vides, comme le moteur les lit (`SQL/Parser.rs`) : `/* */`
//! s'imbriquent et `--` finit au `\n` ou au `\r` sous PostgreSQL ; ni l'un ni l'autre sous
//! SQLite, où `--` ne finit qu'au `\n`. Un `/*` non fermé court jusqu'à la fin du SQL sous
//! SQLite ; PostgreSQL le refuse (« unterminated /* comment ») : il n'est pas sauté, et le
//! texte qui suit est lu en jetons. Un mot est une suite de caractères d'identifiant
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
    block_comment_end, escape_string_prefix, is_ident, line_comment_end, skip_block_comment,
    skip_quoted,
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
    let words = leading_words(platform, sql, 2);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    is_control_head(&words)
}

/// Tête d'une instruction de contrôle : un mot de [`KEYWORDS`], ou `PREPARE TRANSACTION`.
/// Seule définition, lue par le refus, dont dépend [`Control::of`].
fn is_control_head(words: &[&str]) -> bool {
    match words {
        [first, ..] if KEYWORDS.contains(first) => true,
        ["PREPARE", "TRANSACTION", ..] => true,
        _ => false,
    }
}

/// Rôle d'une instruction pour le suivi de l'état de transaction des pilotes (§ R3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Ouvre la transaction : `BEGIN` et ses formes longues.
    Begin,
    /// La valide : `COMMIT`, `END` et leurs formes longues. Le pilote PostgreSQL l'envoie
    /// sous une forme que le serveur vérifie (DOCT-119).
    Commit,
    /// L'annule : `ROLLBACK`, `ABORT` sous PostgreSQL, et leurs formes longues.
    End,
    /// Forme imbriquée émise par `transaction.rs` (`SAVEPOINT spN`, `RELEASE SAVEPOINT spN`,
    /// `ROLLBACK TO SAVEPOINT spN`) : ne change rien dans une transaction ouverte.
    Nested,
    /// Toute autre instruction de contrôle (`COMMIT AND CHAIN`, `ROLLBACK WORK TO sp`,
    /// `PREPARE TRANSACTION`…), une forme hors de la grammaire du moteur, ou plusieurs
    /// instructions : l'état devient inconnu.
    Ambiguous,
    /// Aucune instruction de contrôle.
    Other,
}

/// Mots lus au plus pour reconnaître une forme ; au-delà, une instruction de contrôle est
/// `Ambiguous`. La plus longue forme sans mode répété, `START TRANSACTION ISOLATION LEVEL
/// REPEATABLE READ, READ WRITE, NOT DEFERRABLE`, tient en 12 jetons, virgules comprises.
const MAX_FORM_WORDS: usize = 32;

/// `[WORK | TRANSACTION]` de PostgreSQL (`opt_transaction` de `gram.y`).
const PG_TRANSACTION: [&str; 2] = ["WORK", "TRANSACTION"];

impl Control {
    /// Classement d'une instruction selon la grammaire du moteur (DOCT-121). Ce que
    /// [`is_transaction_control`] accepte est `Other`, sans autre lecture : les deux
    /// classements ne divergent pas, et un `;` dans une écriture (littéral, commentaire,
    /// seconde commande que PostgreSQL refuse) n'en fait pas une instruction de contrôle.
    /// Sinon, la suite des mots que lit [`leading_words`] (blancs et commentaires sautés,
    /// littéraux et identifiants délimités en un seul jeton, casse ignorée) doit former
    /// une instruction entière de la table : jamais un préfixe, pour que `ROLLBACK WORK TO
    /// sp` ou `COMMIT WORK AND CHAIN` ne passent pas pour une fin de transaction.
    /// Plusieurs instructions, ou une forme hors de la table, donnent `Ambiguous` : le
    /// classement reste pessimiste.
    pub fn of(platform: Platform, sql: &str) -> Control {
        if !is_transaction_control(platform, sql) {
            return Control::Other;
        }
        let statement = trim(sql).trim_end_matches(';');
        if statement.contains(';') {
            return Control::Ambiguous;
        }
        let words = leading_words(platform, statement, MAX_FORM_WORDS + 1);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let form = match platform {
            Platform::Sqlite => sqlite_form(&words),
            Platform::Postgres => postgres_form(&words),
        };
        match form {
            Some(control) if words.len() <= MAX_FORM_WORDS => control,
            _ => Control::Ambiguous,
        }
    }

    /// État de transaction suivi par un pilote après l'instruction, d'après l'état
    /// antérieur et son issue (§ R3.1). Table commune aux deux pilotes ; chacun qualifie
    /// à part l'issue d'un `Control::Commit` en échec.
    pub fn state_after(self, before: TransactionState, succeeded: bool) -> TransactionState {
        match (self, succeeded) {
            (Control::Begin, true) => TransactionState::Open,
            (Control::Begin, false) => before,
            (Control::Commit | Control::End, true) => TransactionState::Closed,
            (Control::Commit | Control::End, false) => TransactionState::Unknown,
            (Control::Nested, _) if before == TransactionState::Open => TransactionState::Open,
            (Control::Nested | Control::Ambiguous, _) => TransactionState::Unknown,
            (Control::Other, _) => before,
        }
    }
}

/// État de la transaction tel que la session d'un pilote l'a suivi (§ R3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionState {
    Closed,
    Open,
    /// Issue non établie (`COMMIT` ou `ROLLBACK` en échec, instruction ambiguë ou lâchée
    /// en vol) : la transaction peut être close ou non.
    Unknown,
}

/// Les mots qui suivent un mot facultatif de `options`.
fn after_optional<'w, 's>(words: &'w [&'s str], options: &[&str]) -> &'w [&'s str] {
    match words {
        [first, rest @ ..] if options.contains(first) => rest,
        _ => words,
    }
}

/// Formes émises par `transaction.rs`, dans les deux moteurs.
fn nested_form(words: &[&str]) -> Option<Control> {
    match words {
        ["SAVEPOINT", _] | ["RELEASE", "SAVEPOINT", _] | ["ROLLBACK", "TO", "SAVEPOINT", _] => {
            Some(Control::Nested)
        }
        _ => None,
    }
}

/// Grammaire SQLite (`parse.y`) : `BEGIN [DEFERRED | IMMEDIATE | EXCLUSIVE]
/// [TRANSACTION]`, `COMMIT | END [TRANSACTION]`, `ROLLBACK [TRANSACTION]`. Ni `WORK`, ni
/// `CHAIN`, ni `ABORT`, ni `START`. `TRANSACTION nom` reste hors de la table.
fn sqlite_form(words: &[&str]) -> Option<Control> {
    let bare = |rest: &[&str]| after_optional(rest, &["TRANSACTION"]).is_empty();
    match words {
        ["BEGIN", rest @ ..]
            if bare(after_optional(
                rest,
                &["DEFERRED", "IMMEDIATE", "EXCLUSIVE"],
            )) =>
        {
            Some(Control::Begin)
        }
        ["COMMIT" | "END", rest @ ..] if bare(rest) => Some(Control::Commit),
        ["ROLLBACK", rest @ ..] if bare(rest) => Some(Control::End),
        _ => nested_form(words),
    }
}

/// Grammaire PostgreSQL (`TransactionStmt` de `gram.y`) : `COMMIT | END [WORK |
/// TRANSACTION] [AND NO CHAIN]`, `ROLLBACK | ABORT [WORK | TRANSACTION] [AND NO CHAIN]`,
/// `BEGIN [WORK | TRANSACTION] [modes]` et `START TRANSACTION [modes]`. `AND CHAIN`
/// rouvre une transaction : hors de la table.
fn postgres_form(words: &[&str]) -> Option<Control> {
    let no_chain = |rest: &[&str]| {
        matches!(
            after_optional(rest, &PG_TRANSACTION),
            [] | ["AND", "NO", "CHAIN"]
        )
    };
    match words {
        ["COMMIT" | "END", rest @ ..] if no_chain(rest) => Some(Control::Commit),
        ["ROLLBACK" | "ABORT", rest @ ..] if no_chain(rest) => Some(Control::End),
        ["BEGIN", rest @ ..] if transaction_modes(after_optional(rest, &PG_TRANSACTION)) => {
            Some(Control::Begin)
        }
        ["START", "TRANSACTION", rest @ ..] if transaction_modes(rest) => Some(Control::Begin),
        _ => nested_form(words),
    }
}

/// Liste de modes PostgreSQL (`transaction_mode_list_or_empty`) : vide, ou des modes
/// séparés par une virgule ou par un blanc. Une virgule en tête, en fin ou doublée la
/// rend invalide.
fn transaction_modes(words: &[&str]) -> bool {
    if words.is_empty() {
        return true;
    }
    let Some(mut rest) = transaction_mode(words) else {
        return false;
    };
    while !rest.is_empty() {
        let next = match rest {
            [",", after @ ..] => after,
            _ => rest,
        };
        match transaction_mode(next) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    true
}

/// Un mode PostgreSQL (`transaction_mode_item`) en tête de `words`, et les mots qui le
/// suivent.
fn transaction_mode<'w, 's>(words: &'w [&'s str]) -> Option<&'w [&'s str]> {
    match words {
        ["ISOLATION", "LEVEL", "SERIALIZABLE", rest @ ..]
        | ["ISOLATION", "LEVEL", "REPEATABLE", "READ", rest @ ..]
        | ["ISOLATION", "LEVEL", "READ", "COMMITTED" | "UNCOMMITTED", rest @ ..]
        | ["READ", "ONLY" | "WRITE", rest @ ..]
        | ["DEFERRABLE", rest @ ..]
        | ["NOT", "DEFERRABLE", rest @ ..] => Some(rest),
        _ => None,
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
            b'/' if bytes.get(i + 1) == Some(&b'*') => match block_comment_end(bytes, i, !sqlite) {
                Some(end) => i = end,
                // SQLite lit un commentaire non fermé jusqu'à la fin du SQL. PostgreSQL le
                // refuse (« unterminated /* comment ») : il reste du texte, dont les jetons
                // empêchent toute forme d'être reconnue (DOCT-121).
                None if sqlite => i = bytes.len(),
                None => break,
            },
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
    use super::{
        is_transaction_control, leading_words, sqlite_statements, trim, Control, TransactionState,
    };
    use crate::value::Platform::{self, Postgres, Sqlite};

    const BOTH: [Platform; 2] = [Sqlite, Postgres];

    /// Refusées dans les deux dialectes (DOCT-120).
    const CONTROL_STATEMENTS: &[&str] = &[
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
    ];

    /// Acceptées dans les deux dialectes (DOCT-120).
    const OTHER_STATEMENTS: &[&str] = &[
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
        // Un `;` hors d'une instruction de contrôle ne la rend pas ambiguë (DOCT-121).
        "INSERT INTO t VALUES (1, 'a;b')",
        "SELECT 1 -- ;",
        "SELECT 1; SELECT 2",
        // Commentaire non fermé : sauté jusqu'à la fin, ou refusé par le serveur.
        "/* COMMIT",
    ];

    #[test]
    fn control_statements_are_refused_in_both_dialects() {
        for platform in BOTH {
            for sql in CONTROL_STATEMENTS {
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
            for sql in OTHER_STATEMENTS {
                assert!(
                    !is_transaction_control(platform, sql),
                    "{platform:?} : {sql}"
                );
            }
        }
    }

    /// DOCT-121 : la table des pilotes ne diverge pas du refus de DOCT-120. Ce que le refus
    /// voit comme une instruction de contrôle n'est jamais `Other` (l'état est suivi, au
    /// pire inconnu) ; ce qu'il accepte est toujours `Other` : ni reconnu (le pilote
    /// PostgreSQL substituerait un vrai `COMMIT` à une instruction que le serveur
    /// refuserait), ni ambigu (une écriture remettrait la session en état, et dans une
    /// transaction PostgreSQL, `lastInsertId` perdrait son savepoint).
    #[test]
    fn the_driver_table_never_diverges_from_the_guard() {
        for platform in BOTH {
            for sql in CONTROL_STATEMENTS {
                assert_ne!(
                    Control::of(platform, sql),
                    Control::Other,
                    "{platform:?} : {sql}"
                );
            }
            for sql in OTHER_STATEMENTS {
                assert_eq!(
                    Control::of(platform, sql),
                    Control::Other,
                    "{platform:?} : {sql}"
                );
            }
        }
    }

    /// DOCT-121 : un `;` ne rend ambiguë qu'une instruction de contrôle. Sous SQLite, qui
    /// exécute chaque instruction, `SELECT 1; BEGIN` ouvre une transaction ; sous
    /// PostgreSQL, le serveur refuse plusieurs commandes dans une instruction préparée
    /// (`42601`) et n'exécute rien.
    #[test]
    fn a_semicolon_makes_only_a_control_statement_ambiguous() {
        for platform in BOTH {
            for sql in ["INSERT INTO t VALUES (1, 'a;b')", "SELECT 1 -- ;"] {
                assert_eq!(
                    Control::of(platform, sql),
                    Control::Other,
                    "{platform:?} : {sql}"
                );
            }
            for sql in ["SAVEPOINT \"a;b\"", "COMMIT; SELECT 1"] {
                assert_eq!(
                    Control::of(platform, sql),
                    Control::Ambiguous,
                    "{platform:?} : {sql}"
                );
            }
        }
        assert_eq!(Control::of(Sqlite, "SELECT 1; BEGIN"), Control::Ambiguous);
        assert_eq!(Control::of(Postgres, "SELECT 1; BEGIN"), Control::Other);
    }

    /// DOCT-121 : PostgreSQL refuse un `/*` non fermé (« unterminated /* comment ») ; il
    /// n'est pas sauté, et ses jetons empêchent toute forme d'être reconnue. SQLite le lit
    /// comme un commentaire jusqu'à la fin du SQL. Le refus de DOCT-120 n'en change pas.
    #[test]
    fn an_unterminated_comment_is_skipped_under_sqlite_only() {
        for sql in ["COMMIT /* x", "COMMIT WORK /* a /* b */", "BEGIN /*/"] {
            assert_eq!(Control::of(Postgres, sql), Control::Ambiguous, "{sql}");
        }
        assert_eq!(
            Control::of(Postgres, "COMMIT /* a /* b */ */"),
            Control::Commit
        );
        for sql in ["COMMIT /* x", "COMMIT /* a /* b */", "COMMIT /*/"] {
            assert_eq!(Control::of(Sqlite, sql), Control::Commit, "{sql}");
        }
        for platform in BOTH {
            assert!(is_transaction_control(platform, "COMMIT /* x"));
            assert!(!is_transaction_control(platform, "/* COMMIT"));
            assert!(!is_transaction_control(platform, "SELECT 1 /* COMMIT"));
        }
        assert_eq!(
            leading_words(Postgres, "commit /* x", 5),
            ["COMMIT", "/", "*", "X"]
        );
        assert_eq!(leading_words(Sqlite, "commit /* x", 5), ["COMMIT"]);
    }

    /// DOCT-121 : formes longues selon la grammaire de chaque moteur, casse ignorée, `;`
    /// final, blancs et commentaires sautés. Toute forme reconnue est aussi refusée dans
    /// une `Transaction`.
    #[test]
    fn long_forms_follow_the_grammar_of_each_engine() {
        use Control::{Ambiguous, Begin, Commit, End, Nested};
        let both = [
            ("BEGIN", Begin),
            ("begin transaction;", Begin),
            ("COMMIT", Commit),
            ("commit transaction", Commit),
            ("END TRANSACTION;", Commit),
            ("/* fin */ END", Commit),
            ("ROLLBACK", End),
            ("rollback transaction -- annulation", End),
            ("SAVEPOINT sp1", Nested),
            ("RELEASE SAVEPOINT sp1", Nested),
            ("ROLLBACK TO SAVEPOINT sp1", Nested),
        ];
        let sqlite = [
            ("BEGIN DEFERRED", Begin),
            ("begin immediate transaction", Begin),
            ("BEGIN EXCLUSIVE TRANSACTION;", Begin),
            // Absentes de la grammaire SQLite.
            ("COMMIT WORK", Ambiguous),
            ("END WORK", Ambiguous),
            ("ROLLBACK WORK", Ambiguous),
            ("COMMIT AND NO CHAIN", Ambiguous),
            ("ROLLBACK TRANSACTION AND NO CHAIN", Ambiguous),
            ("ABORT", Ambiguous),
            ("START TRANSACTION", Ambiguous),
            ("BEGIN WORK", Ambiguous),
            ("BEGIN TRANSACTION READ ONLY", Ambiguous),
            // Hors de la table : nom de transaction, ordre des mots.
            ("COMMIT TRANSACTION t1", Ambiguous),
            ("BEGIN TRANSACTION IMMEDIATE", Ambiguous),
        ];
        let postgres = [
            ("COMMIT WORK", Commit),
            ("commit and no chain", Commit),
            ("COMMIT TRANSACTION AND NO CHAIN;", Commit),
            ("END WORK", Commit),
            ("end transaction and no chain", Commit),
            ("ROLLBACK WORK", End),
            ("rollback and no chain", End),
            ("ABORT", End),
            ("abort transaction", End),
            ("ABORT WORK AND NO CHAIN", End),
            ("BEGIN WORK", Begin),
            ("START TRANSACTION", Begin),
            ("start transaction read only;", Begin),
            ("BEGIN ISOLATION LEVEL SERIALIZABLE", Begin),
            (
                "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ WRITE, NOT DEFERRABLE",
                Begin,
            ),
            (
                "START TRANSACTION ISOLATION LEVEL READ COMMITTED READ ONLY DEFERRABLE",
                Begin,
            ),
            ("BEGIN WORK ISOLATION LEVEL READ UNCOMMITTED", Begin),
            // `AND CHAIN` rouvre une transaction.
            ("COMMIT AND CHAIN", Ambiguous),
            ("END WORK AND CHAIN", Ambiguous),
            ("ROLLBACK TRANSACTION AND CHAIN", Ambiguous),
            ("ABORT AND CHAIN", Ambiguous),
            // Absentes de la grammaire PostgreSQL.
            ("BEGIN IMMEDIATE", Ambiguous),
            ("begin deferred transaction", Ambiguous),
        ];
        let cases = BOTH
            .iter()
            .flat_map(|&platform| both.iter().map(move |&(sql, kind)| (platform, sql, kind)))
            .chain(sqlite.iter().map(|&(sql, kind)| (Sqlite, sql, kind)))
            .chain(postgres.iter().map(|&(sql, kind)| (Postgres, sql, kind)));
        for (platform, sql, expected) in cases {
            assert_eq!(Control::of(platform, sql), expected, "{platform:?} : {sql}");
            assert!(
                is_transaction_control(platform, sql),
                "{platform:?} : {sql}"
            );
        }
    }

    /// DOCT-121 : jamais un préfixe. Une forme suivie d'autres mots, ou incomplète, reste
    /// `Ambiguous` : `ROLLBACK WORK TO sp` n'est pas une fin de transaction.
    #[test]
    fn a_prefix_of_a_longer_statement_is_never_recognised() {
        for platform in BOTH {
            for sql in [
                "ROLLBACK WORK TO sp1",
                "ROLLBACK TRANSACTION TO SAVEPOINT sp1",
                "COMMIT WORK AND CHAIN",
                "COMMIT PREPARED 'x'",
                "ROLLBACK PREPARED 'x'",
                "COMMIT WORK WORK",
                "COMMIT TRANSACTION WORK",
                "END AND NO",
                "BEGIN ISOLATION LEVEL",
                "BEGIN ISOLATION LEVEL READ",
                "BEGIN READ ONLY,",
                "BEGIN , READ ONLY",
                "BEGIN READ ONLY,, READ WRITE",
                "START TRANSACTION READ",
                "START",
                "BEGIN TRANSACTION (",
                "RELEASE sp1",
                "SAVEPOINT",
                "PREPARE TRANSACTION 'x'",
            ] {
                assert_eq!(
                    Control::of(platform, sql),
                    Control::Ambiguous,
                    "{platform:?} : {sql}"
                );
            }
        }
    }

    /// Table d'état commune aux pilotes : une instruction reconnue fixe l'état si elle
    /// réussit ; une fin de transaction en échec, une forme imbriquée hors transaction
    /// ouverte ou une instruction ambiguë le rendent inconnu ; une autre instruction n'y
    /// touche pas. Le `COMMIT` vérifié de PostgreSQL change la forme envoyée, pas le suivi.
    #[test]
    fn the_state_after_a_statement_follows_its_role() {
        use Control::{Ambiguous, Begin, Commit, End, Nested, Other};
        use TransactionState::{Closed, Open, Unknown};
        for before in [Closed, Open, Unknown] {
            assert_eq!(Begin.state_after(before, true), Open);
            assert_eq!(Begin.state_after(before, false), before);
            for end in [Commit, End] {
                assert_eq!(end.state_after(before, true), Closed, "{end:?}");
                assert_eq!(end.state_after(before, false), Unknown, "{end:?}");
            }
            for succeeded in [true, false] {
                assert_eq!(Ambiguous.state_after(before, succeeded), Unknown);
                assert_eq!(Other.state_after(before, succeeded), before);
                let nested = if before == Open { Open } else { Unknown };
                assert_eq!(Nested.state_after(before, succeeded), nested, "{before:?}");
            }
        }
    }

    /// Une forme plus longue que la borne de lecture n'est pas lue en entier : `Ambiguous`.
    /// À la borne exacte (32 jetons : `BEGIN`, 15 fois `READ ONLY`, `DEFERRABLE`), elle est
    /// reconnue.
    #[test]
    fn a_form_longer_than_the_bound_is_ambiguous() {
        let fits = format!("BEGIN{} DEFERRABLE", " READ ONLY".repeat(15));
        assert_eq!(leading_words(Postgres, &fits, 40).len(), 32);
        assert_eq!(Control::of(Postgres, &fits), Control::Begin);
        let longer = format!("{fits} DEFERRABLE");
        assert_eq!(Control::of(Postgres, &longer), Control::Ambiguous);
        assert_eq!(
            Control::of(Postgres, "INSERT INTO t VALUES (1)"),
            Control::Other
        );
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
