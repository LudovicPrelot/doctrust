//! Miroir de `src/SQL/Parser.php` (doctrine/dbal @ 1b56fbfb22704712786fea81ff4bb156fcc6427e).
//!
//! Statut `ported` : `parse` découpe le SQL et signale chaque marqueur au `Visitor`, sans
//! jamais voir un marqueur écrit dans un littéral `'…'`, un identifiant `"…"` ou un
//! commentaire `--` / `/* */`. Doctrine procède par
//! expressions régulières ; ce port est un lexeur à la main, sans dépendance.
//!
//! Écarts assumés (docs/moteur-rust.md § R3.2) :
//! - `new` prend la plateforme et non `mySQLStringEscaping` : SQLite et PostgreSQL
//!   suivent tous deux l'échappement ANSI, et la syntaxe des marqueurs dépend du moteur.
//! - SQLite : identifiants `` `…` `` et `[…]` comme Doctrine ; `?NNN` est un marqueur
//!   numéroté, `:nom`, `@nom`, `#nom` et `$nom` des marqueurs nommés, même quand le nom
//!   commence par un chiffre (`:1`, `$1`) ; `a$b` est un identifiant, pas un marqueur.
//! - PostgreSQL : `$n` est un marqueur numéroté ; `?` est un opérateur (jsonb), pas un
//!   marqueur ; les chaînes dollar `$tag$…$tag$` et les chaînes `E'…'` (échappement par
//!   barre oblique inverse) sont sautées ; `[` est un indice de tableau, pas un
//!   identifiant, et `:` y borne une tranche (`a[lo:hi]`), pas un marqueur ; les
//!   commentaires `/* */` s'imbriquent (Doctrine ne les imbrique pas).
//! - Un commentaire `--` finit au `\n` sous SQLite, au `\n` ou au `\r` sous PostgreSQL,
//!   comme les moteurs (Doctrine : au `\r` ou au `\n` pour tous).
//! - `::` (conversion) n'est jamais un marqueur nommé, comme le `MULTICHAR` de Doctrine.

#[path = "Parser/Visitor.rs"]
pub mod Visitor;

use crate::value::Platform;
use Visitor::Visitor as SqlVisitor;

/// Découpe un SQL du dialecte donné en marqueurs et autres fragments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parser {
    platform: Platform,
}

impl Parser {
    pub fn new(platform: Platform) -> Self {
        Self { platform }
    }

    /// Signale au visiteur chaque fragment, dans l'ordre ; la concaténation des
    /// fragments rend le SQL d'origine.
    pub fn parse<V: SqlVisitor + ?Sized>(&self, sql: &str, visitor: &mut V) {
        let bytes = sql.as_bytes();
        let sqlite = self.platform == Platform::Sqlite;
        let mut other = 0;
        let mut i = 0;
        // Profondeur des crochets PostgreSQL : `:` y borne une tranche de tableau.
        let mut brackets = 0usize;
        while i < bytes.len() {
            let marker = match bytes[i] {
                b'\'' => {
                    let escaped = !sqlite && escape_string_prefix(bytes, i);
                    i = skip_quoted(bytes, i, b'\'', escaped);
                    continue;
                }
                b'"' => {
                    i = skip_quoted(bytes, i, b'"', false);
                    continue;
                }
                b'`' if sqlite => {
                    i = skip_quoted(bytes, i, b'`', false);
                    continue;
                }
                b'[' if sqlite => {
                    i = skip_quoted(bytes, i, b']', false);
                    continue;
                }
                b'[' => {
                    brackets += 1;
                    None
                }
                b']' => {
                    brackets = brackets.saturating_sub(1);
                    None
                }
                b'-' if bytes.get(i + 1) == Some(&b'-') => {
                    i = line_comment_end(bytes, i, sqlite);
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = skip_block_comment(bytes, i, !sqlite);
                    continue;
                }
                b':' if bytes.get(i + 1) == Some(&b':') => {
                    while bytes.get(i) == Some(&b':') {
                        i += 1;
                    }
                    continue;
                }
                b':' if sqlite => named(bytes, i, true),
                b':' if brackets > 0 => None,
                b':' => named(bytes, i, false),
                b'@' | b'#' if sqlite => named(bytes, i, true),
                b'$' if sqlite && !(i > 0 && is_ident(bytes[i - 1])) => named(bytes, i, true),
                b'$' if sqlite => None,
                b'?' if sqlite => positional(bytes, i),
                b'$' => match dollar(bytes, i) {
                    Dollar::Numbered(end, n) => Some((end, Marker::Numbered(n))),
                    Dollar::Quoted(end) => {
                        i = end;
                        continue;
                    }
                    Dollar::Other => None,
                },
                _ => None,
            };
            match marker {
                Some((end, kind)) => {
                    if other < i {
                        visitor.acceptOther(&sql[other..i]);
                    }
                    let text = &sql[i..end];
                    match kind {
                        Marker::Positional => visitor.acceptPositionalParameter(text),
                        Marker::Named => visitor.acceptNamedParameter(text),
                        Marker::Numbered(n) => visitor.accept_numbered_parameter(text, n),
                    }
                    i = end;
                    other = end;
                }
                None => i += 1,
            }
        }
        if other < bytes.len() {
            visitor.acceptOther(&sql[other..]);
        }
    }
}

enum Marker {
    Positional,
    Named,
    Numbered(usize),
}

enum Dollar {
    Numbered(usize, usize),
    Quoted(usize),
    Other,
}

pub(crate) fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn ident_end(bytes: &[u8], from: usize) -> usize {
    let mut end = from;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    end
}

fn digits_end(bytes: &[u8], from: usize) -> usize {
    let mut end = from;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    end
}

fn number(bytes: &[u8], from: usize, to: usize) -> usize {
    // Les octets sont des chiffres ASCII : la conversion ne peut échouer que par dépassement.
    std::str::from_utf8(&bytes[from..to])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(usize::MAX)
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

/// Fin (exclue) d'un commentaire `--` ouvert en `start` : avant le `\n` sous SQLite,
/// avant le `\n` ou le `\r` sous PostgreSQL (`non_newline` de `scan.l`), comme les
/// moteurs ; jusqu'à la fin du SQL sinon.
pub(crate) fn line_comment_end(bytes: &[u8], start: usize, sqlite: bool) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| b == b'\n' || (!sqlite && b == b'\r'))
        .map_or(bytes.len(), |end| start + end)
}

/// Fin (exclue) d'une zone ouverte en `start` et fermée par `close` ; jusqu'à la fin du
/// SQL si elle n'est pas fermée. Un délimiteur doublé ferme puis rouvre la zone.
pub(crate) fn skip_quoted(bytes: &[u8], start: usize, close: u8, backslash: bool) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if backslash => i += 2,
            b if b == close => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// `E'…'` ou `e'…'` de PostgreSQL, hors identifiant (`table'…'` n'en est pas un).
pub(crate) fn escape_string_prefix(bytes: &[u8], quote: usize) -> bool {
    quote >= 1
        && matches!(bytes[quote - 1], b'E' | b'e')
        && (quote < 2 || !is_ident(bytes[quote - 2]))
}

/// Marqueur nommé : préfixe (`:`, et en SQLite `@`, `#`, `$`) suivi de caractères
/// d'identifiant. SQLite lie aussi un nom qui commence par un chiffre (`:1`, `$1`), comme
/// le `NAMED_PARAMETER` de Doctrine ; en PostgreSQL (`digits` faux), `:1` n'en est pas un.
fn named(bytes: &[u8], start: usize, digits: bool) -> Option<(usize, Marker)> {
    let first = *bytes.get(start + 1)?;
    if !is_ident(first) || (!digits && first.is_ascii_digit()) {
        return None;
    }
    Some((ident_end(bytes, start + 1), Marker::Named))
}

/// Fin (exclue) d'un commentaire `/* … */` ouvert en `start` ; jusqu'à la fin du SQL
/// s'il n'est pas fermé. PostgreSQL imbrique les commentaires (`nested`), pas SQLite.
pub(crate) fn skip_block_comment(bytes: &[u8], start: usize, nested: bool) -> usize {
    block_comment_end(bytes, start, nested).unwrap_or(bytes.len())
}

/// Fin (exclue) d'un commentaire `/* … */` ouvert en `start`, ou `None` s'il n'est pas
/// fermé (imbriqué ou non selon `nested`, comme [`skip_block_comment`]).
pub(crate) fn block_comment_end(bytes: &[u8], start: usize, nested: bool) -> Option<usize> {
    if !nested {
        return find(bytes, start + 2, b"*/").map(|end| end + 2);
    }
    let mut depth = 0usize;
    let mut i = start;
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            (b'/', b'*') => {
                depth += 1;
                i += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// `?` seul, ou `?NNN` numéroté ; `??` n'est pas un marqueur (Doctrine).
fn positional(bytes: &[u8], start: usize) -> Option<(usize, Marker)> {
    let end = digits_end(bytes, start + 1);
    if end > start + 1 {
        return Some((end, Marker::Numbered(number(bytes, start + 1, end))));
    }
    let doubled = (start > 0 && bytes[start - 1] == b'?') || bytes.get(start + 1) == Some(&b'?');
    (!doubled).then_some((start + 1, Marker::Positional))
}

/// `$n`, chaîne dollar `$tag$…$tag$`, ou `$` dans un identifiant PostgreSQL.
fn dollar(bytes: &[u8], start: usize) -> Dollar {
    if start > 0 && is_ident(bytes[start - 1]) {
        return Dollar::Other;
    }
    let digits = digits_end(bytes, start + 1);
    if digits > start + 1 {
        return Dollar::Numbered(digits, number(bytes, start + 1, digits));
    }
    let tag_end = if bytes.get(start + 1).is_some_and(|b| is_ident(*b)) {
        ident_end(bytes, start + 1)
    } else {
        start + 1
    };
    if bytes.get(tag_end) != Some(&b'$') {
        return Dollar::Other;
    }
    let tag = &bytes[start..=tag_end];
    Dollar::Quoted(find(bytes, tag_end + 1, tag).map_or(bytes.len(), |close| close + tag.len()))
}

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/SQL/Parser.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();
