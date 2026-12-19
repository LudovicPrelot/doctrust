//! R3.2.b : le nombre de marqueurs d'une requête est contrôlé contre les paramètres
//! liés avant toute exécution. Le lexeur ignore les marqueurs écrits dans les
//! littéraux, les identifiants entre guillemets, les commentaires et, en PostgreSQL,
//! les chaînes dollar. Le refus ne reprend ni le SQL ni une valeur liée.

use doctrust_dbal::Query::Query;
use doctrust_dbal::Statement::Statement;
use doctrust_dbal::SQL::Parser::Parser;
use doctrust_dbal::SQL::Parser::Visitor::Visitor;
use doctrust_dbal::{Platform, QueryError, Value};

const SENSITIVE: &str = "valeur-liee-synthetique";

fn params(n: usize) -> Vec<Value> {
    (0..n).map(|i| Value::Integer(i as i64)).collect()
}

fn check(platform: Platform, sql: &str, bound: usize) -> Result<(), QueryError> {
    Query::new(platform, sql)
        .with_params(params(bound))
        .check_parameters()
}

/// Journal des appels du lexeur, pour vérifier le découpage.
#[derive(Default)]
struct Log(Vec<String>);

impl Visitor for Log {
    fn acceptPositionalParameter(&mut self, sql: &str) {
        self.0.push(format!("P{sql}"));
    }
    fn acceptNamedParameter(&mut self, sql: &str) {
        self.0.push(format!("N{sql}"));
    }
    fn accept_numbered_parameter(&mut self, sql: &str, n: usize) {
        self.0.push(format!("#{n}{sql}"));
    }
    fn acceptOther(&mut self, _sql: &str) {}
}

fn markers(platform: Platform, sql: &str) -> Vec<String> {
    let mut log = Log::default();
    Parser::new(platform).parse(sql, &mut log);
    log.0
}

#[test]
fn the_parser_reports_markers_outside_quoted_zones_only() {
    let sql = "SELECT ? , '?', \"?\", `?`, [?] -- ?\n /* ? */ FROM t WHERE a = ?";
    assert_eq!(markers(Platform::Sqlite, sql), ["P?", "P?"]);
}

#[test]
fn sqlite_named_and_numbered_markers_are_reported() {
    assert_eq!(
        markers(Platform::Sqlite, "SELECT :a, @b, $c, ?2"),
        ["N:a", "N@b", "N$c", "#2?2"]
    );
}

#[test]
fn postgres_numbered_markers_skip_casts_strings_and_dollar_quotes() {
    let sql = "SELECT $1::int, '$2', E'\\'$3', $$ $4 $$, $tag$ $5 $tag$, $2 FROM t";
    assert_eq!(markers(Platform::Postgres, sql), ["#1$1", "#2$2"]);
}

#[test]
fn postgres_question_mark_is_an_operator_not_a_marker() {
    assert!(markers(Platform::Postgres, "SELECT data ? 'k' FROM t").is_empty());
}

#[test]
fn a_matching_count_is_accepted() {
    assert_eq!(
        check(Platform::Sqlite, "SELECT ?, ? WHERE '?' <> ?", 3),
        Ok(())
    );
    assert_eq!(check(Platform::Postgres, "SELECT $1, $2, $1", 2), Ok(()));
    assert_eq!(check(Platform::Postgres, "SELECT 1", 0), Ok(()));
}

#[test]
fn a_count_mismatch_is_refused() {
    assert_eq!(
        check(Platform::Sqlite, "SELECT ?, ?", 1),
        Err(QueryError::ParameterCount {
            declared: 2,
            bound: 1
        })
    );
    assert_eq!(
        check(Platform::Sqlite, "SELECT '?'", 1),
        Err(QueryError::ParameterCount {
            declared: 0,
            bound: 1
        })
    );
    assert_eq!(
        check(Platform::Postgres, "SELECT $1, $3", 2),
        Err(QueryError::ParameterCount {
            declared: 3,
            bound: 2
        })
    );
}

#[test]
fn a_bound_parameter_absent_from_the_sql_is_refused() {
    assert_eq!(
        check(Platform::Postgres, "SELECT $1, $3", 3),
        Err(QueryError::UnusedParameter { position: 2 })
    );
}

#[test]
fn unsupported_markers_are_refused() {
    for (platform, sql) in [
        (Platform::Sqlite, "SELECT :name"),
        (Platform::Sqlite, "SELECT ?1"),
        // SQLite lie aussi `:1`, `@1`, `$1` et `#a` : ils ne doivent pas passer le
        // contrôle pour un `?` déclaré (revue DOCT-22).
        (Platform::Sqlite, "SELECT ?, $1"),
        (Platform::Sqlite, "SELECT :1"),
        (Platform::Sqlite, "SELECT @1"),
        (Platform::Sqlite, "SELECT #a"),
        (Platform::Postgres, "SELECT :name"),
        (Platform::Postgres, "SELECT $0"),
        (Platform::Postgres, "SELECT $1, $0"),
    ] {
        assert_eq!(
            check(platform, sql, 1),
            Err(QueryError::UnsupportedMarker),
            "{sql}"
        );
    }
}

#[test]
fn the_statement_checks_its_markers_when_building_the_query() {
    let mut statement = Statement::new(Platform::Sqlite, "SELECT ?, ?");
    statement.bindValue(1, SENSITIVE).unwrap();
    assert_eq!(
        statement.query().unwrap_err(),
        QueryError::ParameterCount {
            declared: 2,
            bound: 1
        }
    );
    statement.bindValue(2, 2_i64).unwrap();
    assert!(statement.query().is_ok());
}

#[test]
fn the_refusal_names_neither_the_sql_nor_a_bound_value() {
    let sql = format!("SELECT ?, '{SENSITIVE}'");
    let error = Query::new(Platform::Sqlite, sql)
        .with_params(vec![SENSITIVE.into(), SENSITIVE.into()])
        .check_parameters()
        .unwrap_err();
    for text in [error.to_string(), format!("{error:?}")] {
        assert!(!text.contains(SENSITIVE), "{text}");
        assert!(!text.contains("SELECT"), "{text}");
    }
    assert_eq!(
        error.to_string(),
        "marqueurs déclarés : 1, paramètres liés : 2"
    );
}

#[test]
fn postgres_array_slices_are_not_named_markers() {
    assert_eq!(
        check(
            Platform::Postgres,
            "SELECT a[lo:hi], a[:hi], a[$1] FROM t",
            1
        ),
        Ok(())
    );
}

#[test]
fn postgres_nested_comments_hide_their_markers() {
    assert_eq!(
        markers(Platform::Postgres, "SELECT 1 /* a /* b */ $2 */, $1"),
        ["#1$1"]
    );
}

/// Un commentaire `--` finit comme dans chaque moteur : au `\n` ou au `\r` sous
/// PostgreSQL, au seul `\n` sous SQLite (DOCT-120).
#[test]
fn a_line_comment_ends_where_the_engine_ends_it() {
    assert_eq!(
        markers(Platform::Postgres, "SELECT $1 -- c\r, $2"),
        ["#1$1", "#2$2"]
    );
    assert_eq!(
        markers(Platform::Sqlite, "SELECT ? -- c\r, ?\n FROM t WHERE a = ?"),
        ["P?", "P?"]
    );
}

#[test]
fn a_dollar_inside_a_sqlite_identifier_is_not_a_marker() {
    assert!(markers(Platform::Sqlite, "SELECT a$b FROM t").is_empty());
}

/// PostgreSQL : le message `Bind` porte au plus 65535 paramètres. Au-delà, refus avant
/// exécution ; SQLite laisse sa limite, propre à sa compilation, au moteur.
#[test]
fn postgres_refuses_more_parameters_than_bind_carries() {
    let numbered = |n: usize| {
        (1..=n)
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let limit = Query::POSTGRES_PARAMETER_LIMIT;
    assert_eq!(limit, 65535);
    let sql = format!("SELECT {}", numbered(limit));
    assert_eq!(check(Platform::Postgres, &sql, limit), Ok(()));
    let sql = format!("SELECT {}", numbered(limit + 1));
    let error = check(Platform::Postgres, &sql, limit + 1).expect_err("au-delà de la limite");
    assert_eq!(
        error,
        QueryError::TooManyParameters {
            bound: limit + 1,
            limit
        }
    );
    assert_eq!(
        error.to_string(),
        "paramètres liés : 65536, au plus 65535 pour ce moteur : découper la requête"
    );
    let sql = format!("SELECT {}", vec!["?"; limit + 1].join(","));
    assert_eq!(check(Platform::Sqlite, &sql, limit + 1), Ok(()));
}
