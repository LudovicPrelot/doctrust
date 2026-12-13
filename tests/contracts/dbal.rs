//! Contrat DBAL exécutable, indépendant du moteur (docs/moteur-rust.md § R2.4).
//!
//! Ces scénarios fixent ce qu'un pilote doit garantir à travers l'API publique de
//! `doctrust-dbal` : accès aux colonnes, `NULL` typés, bornes des entiers, résultat
//! vide, propriétaire de la connexion, fin de vie du flux, transactions et chaîne
//! d'erreurs lisible par l'appelant. Ils tournent sans serveur sur le faux pilote
//! (`crates/dbal/tests/dbal_contract.rs`) et, en R3, sur SQLite et PostgreSQL depuis
//! `crates/driver-*/tests/contract.rs`.
//!
//! Utilisation : le point d'entrée déclare ce fichier comme module `dbal` à la racine
//! de sa cible de test, implémente [`Engine`] et appelle la macro :
//!
//! ```ignore
//! #[macro_use]
//! #[path = "../../../tests/contracts/dbal.rs"]
//! mod dbal;
//!
//! dbal_contract!(MyEngine::new());
//! ```
//!
//! Le moteur fournit une base isolée et vide par connecteur, avec la table du jeu
//! `ledger-v1`, versionné dans `contracts/fixtures/datasets/ledger-v1.json` (X1.1),
//! avec son schéma SQL par dialecte : `ledger_entry(id, label)`. Les données
//! sont synthétiques. Ce fichier est sous `tests/contracts/` : Cargo ne le compile
//! pas comme cible de test autonome.

#![allow(dead_code)]

use doctrust_dbal::pool::{Connector, Pool, Timer};
use doctrust_dbal::Query::Query;
use doctrust_dbal::{
    Column, ColumnError, CommitOutcome, DbError, DbErrorKind, Operation, Platform, Row, Value,
    ValueType,
};
use std::future::Future;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

/// Lignes livrées par les flux de faute avant leur échec ou leur fin.
pub const FAULT_ROWS: i64 = 3;

/// Délai d'acquisition des pools du contrat. Un emprunt qui suit un flux lâché
/// attend sa remise en état : en PostgreSQL, une annulation par une connexion
/// annexe, authentification comprise (§ R3.3, DOCT-106). Le délai est donc celui
/// des tests de lecture longue (`DEADLINE`, 2 s) : à 200 ms, le scénario
/// `an_interrupted_consumer_leaves_a_usable_connection` échouait par intermittence
/// en `Acquire`/`Timeout`. Seul `the_stream_owns_its_connection_until_freed`
/// attend son expiration.
pub const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(2);

/// Borne des lectures complètes du contrat.
const BOUND: usize = 100;

/// Valeur liée synthétique qui ne doit apparaître dans aucun message d'erreur.
const SENSITIVE: &str = "valeur-liee-synthetique";

/// Clé synthétique des doublons : PostgreSQL la recopie dans son détail
/// (`Key (id)=(…) already exists`), qui ne doit apparaître dans aucun message.
const SENSITIVE_KEY: i64 = 917_331_029;

/// Moteur soumis au contrat : un pilote et son environnement d'exécution.
pub trait Engine {
    type Connector: Connector;
    type Timer: Timer;

    /// Dialecte des requêtes du contrat.
    fn platform(&self) -> Platform;

    /// Connecteur sur une base isolée, vide, qui porte `ledger_entry`.
    fn connector(&self) -> Self::Connector;

    fn timer(&self) -> Self::Timer;

    /// Exécute le futur jusqu'à son achèvement dans l'environnement du pilote.
    fn block_on<F: Future>(&self, future: F) -> F::Output;

    /// Requête dont le flux livre `(id)` de 1 à [`FAULT_ROWS`] puis échoue.
    fn failing_stream(&self) -> Query;

    /// Requête dont le flux livre `(id)` de 1 à [`FAULT_ROWS`] en cédant la main
    /// entre deux lignes (lecture lente).
    fn slow_stream(&self) -> Query;

    /// La prochaine connexion ouverte par ce connecteur perd son lien pendant
    /// `COMMIT`.
    fn cut_next_commit(&self, connector: &Self::Connector);

    /// Connexions physiques ouvertes par ce connecteur.
    fn opened(&self, connector: &Self::Connector) -> usize;

    /// Code moteur d'une clé primaire en double (code étendu SQLite, SQLSTATE
    /// PostgreSQL), ou `None` si le pilote n'en rapporte pas.
    fn duplicate_key_code(&self) -> Option<&'static str>;
}

type EnginePool<E> = Pool<<E as Engine>::Connector, <E as Engine>::Timer>;

fn pool<E: Engine>(engine: &E, size: usize) -> EnginePool<E> {
    Pool::new(
        engine.connector(),
        engine.timer(),
        NonZeroUsize::new(size).expect("taille de pool"),
        ACQUIRE_TIMEOUT,
    )
}

/// Marqueur du paramètre `n` (à partir de 1), rendu par la plateforme (§ R3.2).
fn marker(platform: Platform, n: usize) -> String {
    platform.platform().placeholder(n)
}

fn insert(platform: Platform, id: i64, label: impl Into<Value>) -> Query {
    let sql = format!(
        "INSERT INTO ledger_entry (id, label) VALUES ({}, {})",
        marker(platform, 1),
        marker(platform, 2)
    );
    Query::new(platform, sql).with_params(vec![Value::from(id), label.into()])
}

fn columns(spec: &[(&str, ValueType)]) -> Arc<[Column]> {
    spec.iter()
        .map(|(name, value_type)| Column::new(*name, *value_type))
        .collect()
}

fn select_all(platform: Platform) -> Query {
    Query::new(platform, "SELECT id, label FROM ledger_entry ORDER BY id").expecting(columns(&[
        ("id", ValueType::Integer),
        ("label", ValueType::Text),
    ]))
}

fn select_label(platform: Platform, id: i64) -> Query {
    let sql = format!(
        "SELECT label FROM ledger_entry WHERE id = {} ORDER BY id",
        marker(platform, 1)
    );
    Query::new(platform, sql)
        .with_params(vec![Value::from(id)])
        .expecting(columns(&[("label", ValueType::Text)]))
}

fn ids(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.get(0) {
            Ok(Value::Integer(id)) => *id,
            other => panic!("identifiant entier attendu, reçu {other:?}"),
        })
        .collect()
}

/// Toutes les lignes de `ledger_entry` vues par une nouvelle session du pool.
async fn committed_ids<C: Connector, T: Timer>(pool: &Pool<C, T>, platform: Platform) -> Vec<i64> {
    let mut lease = pool.acquire().await.expect("emprunt d'observation");
    let result = lease.query(select_all(platform)).await.expect("lecture");
    ids(&result
        .fetchAllNumeric(BOUND)
        .await
        .expect("lecture complète"))
}

/// Aucune valeur liée ni texte SQL dans les formes affichées de l'erreur.
fn assert_redacted(error: &DbError) {
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(SENSITIVE), "valeur liée exposée : {shown}");
    assert!(
        !shown.contains(&SENSITIVE_KEY.to_string()),
        "clé liée exposée : {shown}"
    );
    assert!(!shown.contains("INSERT"), "SQL exposé : {shown}");
}

// --- Lignes et valeurs ---------------------------------------------------------

/// Une colonne se lit par sa position ; une position hors de la ligne est refusée.
pub fn columns_are_read_by_position<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        assert_eq!(lease.exec(insert(p, 1, "un")).await.expect("insertion"), 1);
        assert_eq!(
            lease.exec(insert(p, 2, "deux")).await.expect("insertion"),
            1
        );

        let result = lease.query(select_all(p)).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get(0), Ok(&Value::Integer(1)));
        assert_eq!(rows[0].get(1), Ok(&Value::from("un")));
        assert_eq!(rows[1].get(1), Ok(&Value::from("deux")));
        assert_eq!(
            rows[1].get(2),
            Err(ColumnError::OutOfRange { index: 2, len: 2 })
        );
    });
}

/// Deux colonnes du même nom : la lecture par nom est ambiguë, la lecture par
/// position reste possible.
pub fn duplicate_names_are_ambiguous_by_name<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        lease.exec(insert(p, 7, "sept")).await.expect("insertion");

        let query = Query::new(
            p,
            "SELECT id AS entry, label AS entry FROM ledger_entry ORDER BY id",
        )
        .expecting(columns(&[
            ("entry", ValueType::Integer),
            ("entry", ValueType::Text),
        ]));
        let result = lease.query(query).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        let row = &rows[0];
        assert_eq!(
            row.get_by_name("entry"),
            Err(ColumnError::Ambiguous {
                name: "entry".to_owned(),
                positions: vec![0, 1],
            })
        );
        assert_eq!(row.get(0), Ok(&Value::Integer(7)));
        assert_eq!(row.get(1), Ok(&Value::from("sept")));
    });
}

/// Un `NULL` se lie avec son type et se relit typé.
pub fn typed_nulls_round_trip<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let query = insert(p, 1, None::<&str>);
        assert_eq!(query.getTypes(), [ValueType::Integer, ValueType::Text]);
        lease.exec(query).await.expect("insertion d'un NULL typé");

        let result = lease.query(select_all(p)).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        let label = rows[0].get(1).expect("colonne label");
        assert!(label.is_null());
        assert_eq!(label, &Value::Null(ValueType::Text));
    });
}

/// Les entiers signés de 64 bits aux bornes se relisent à l'identique.
pub fn integer_bounds_round_trip<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        for id in [i64::MAX, 0, i64::MIN] {
            lease.exec(insert(p, id, "borne")).await.expect("insertion");
        }
        let result = lease.query(select_all(p)).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        assert_eq!(ids(&rows), [i64::MIN, 0, i64::MAX]);
    });
}

/// Un résultat vide n'a aucune ligne ; une ligne dont les champs sont nuls en a une.
pub fn empty_result_differs_from_null_row<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        lease
            .exec(insert(p, 1, None::<&str>))
            .await
            .expect("insertion");

        let mut empty = lease.query(select_label(p, 2)).await.expect("lecture");
        assert!(
            matches!(empty.fetchNumeric().await, Ok(None)),
            "résultat vide"
        );
        drop(empty);

        let mut nulls = lease.query(select_label(p, 1)).await.expect("lecture");
        let row = nulls
            .fetchNumeric()
            .await
            .expect("lecture")
            .expect("une ligne, même si ses champs sont nuls");
        assert_eq!(row.values(), [Value::Null(ValueType::Text)]);
        assert!(matches!(nulls.fetchNumeric().await, Ok(None)));
    });
}

/// Textes liés contenant quotes, marqueurs, commentaires et UTF-8 : chaque valeur
/// liée se relit à l'identique. (Les marqueurs écrits dans les littéraux SQL relèvent
/// des tests `dialect` de R3.2.)
pub fn quoted_and_utf8_texts_round_trip<E: Engine>(engine: &E) {
    const TEXTS: [&str; 6] = [
        "l'apostrophe ''",
        "\"doubles\" et \\ barre",
        "-- ; /* */",
        "$1 ? :nom @x",
        "éàü 漢字 🦀",
        "ligne\nà la ligne\ttabulée",
    ];
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        for (id, text) in (1..).zip(TEXTS) {
            lease
                .exec(insert(p, id, text))
                .await
                .expect("insertion liée");
        }
        let result = lease.query(select_all(p)).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        let labels: Vec<&Value> = rows
            .iter()
            .map(|row| row.get(1).expect("colonne label"))
            .collect();
        let expected: Vec<Value> = TEXTS.iter().map(|text| Value::from(*text)).collect();
        assert_eq!(labels, expected.iter().collect::<Vec<_>>());
    });
}

/// Une chaîne vide est une valeur : elle se relit vide, pas nulle.
pub fn null_differs_from_empty_text<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        lease.exec(insert(p, 1, "")).await.expect("insertion");
        lease
            .exec(insert(p, 2, None::<&str>))
            .await
            .expect("insertion");
        let result = lease.query(select_all(p)).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        assert_eq!(rows.len(), 2);
        let empty = rows[0].get(1).expect("colonne label");
        assert!(!empty.is_null(), "chaîne vide relue nulle");
        assert_eq!(empty, &Value::from(""));
        assert_eq!(rows[1].get(1), Ok(&Value::Null(ValueType::Text)));
    });
}

// --- Erreurs de contrainte ------------------------------------------------------

/// Une clé primaire en double est une violation de contrainte typée : opération,
/// catégorie, code du moteur, sans valeur liée ni SQL, et sans relance.
pub fn a_duplicate_key_is_a_typed_constraint_violation<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        lease
            .exec(insert(p, SENSITIVE_KEY, "un"))
            .await
            .expect("insertion");
        let error = lease
            .exec(insert(p, SENSITIVE_KEY, SENSITIVE))
            .await
            .expect_err("clé primaire en double");

        assert_eq!(error.operation(), Operation::Execute);
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert_eq!(error.code(), engine.duplicate_key_code());
        if engine.duplicate_key_code().is_some() {
            let fault = error.engine_fault().expect("cause du moteur");
            assert_eq!(fault.platform(), p);
        }
        assert!(!error.is_transient(), "aucune relance à tenter");
        assert_redacted(&error);
    });
}

/// Hors transaction, une erreur d'intégrité au milieu d'un lot n'annule pas les
/// écritures déjà faites et n'écrit rien elle-même ; la connexion continue le lot et
/// une deuxième connexion lit le résultat.
pub fn an_integrity_error_keeps_the_earlier_autocommit_write<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 2);
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        writer
            .exec(insert(p, SENSITIVE_KEY, "première"))
            .await
            .expect("insertion");
        let error = writer
            .exec(insert(p, SENSITIVE_KEY, SENSITIVE))
            .await
            .expect_err("clé primaire en double");
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert_redacted(&error);
        writer
            .exec(insert(p, 2, "suite du lot"))
            .await
            .expect("la connexion continue le lot");

        assert_eq!(committed_ids(&pool, p).await, [2, SENSITIVE_KEY]);
        let mut reader = pool.acquire().await.expect("deuxième emprunt");
        let result = reader
            .query(select_label(p, SENSITIVE_KEY))
            .await
            .expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        assert_eq!(rows[0].get(0), Ok(&Value::from("première")));
    });
}

// --- Propriétaire de la connexion et fin de vie du flux -------------------------

/// Le flux emprunte la connexion : tant qu'il vit, le pool à une connexion n'en
/// prête pas d'autre ; un flux lu jusqu'au bout la rend sans remise en état.
pub fn the_stream_owns_its_connection_until_freed<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        lease.exec(insert(p, 1, "un")).await.expect("insertion");
        let mut result = lease.query(select_all(p)).await.expect("lecture");
        assert!(result.buffer_capacity() > 0, "file intermédiaire bornée");

        let waiting = pool.acquire().await.err().expect("connexion déjà prêtée");
        assert_eq!(waiting.operation(), Operation::Acquire);
        assert_eq!(waiting.kind(), DbErrorKind::Timeout);

        while result.fetchNumeric().await.expect("lecture").is_some() {}
        result.free();
        drop(lease);

        assert_eq!(committed_ids(&pool, p).await, [1]);
        assert_eq!(engine.opened(pool.connector()), 1, "même connexion");
    });
}

/// Une lecture lente est attendue ligne à ligne, sans perte.
pub fn a_slow_read_is_awaited<E: Engine>(engine: &E) {
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let result = lease.query(engine.slow_stream()).await.expect("lecture");
        let rows = result
            .fetchAllNumeric(BOUND)
            .await
            .expect("lecture complète");
        assert_eq!(ids(&rows), (1..=FAULT_ROWS).collect::<Vec<_>>());
    });
}

/// Un flux peut livrer des lignes puis échouer : l'erreur est terminale et une
/// lecture complète ne livre rien. La connexion sert ensuite le prochain emprunteur.
pub fn an_error_after_rows_is_terminal<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        let mut result = lease
            .query(engine.failing_stream())
            .await
            .expect("ouverture");
        for _ in 0..FAULT_ROWS {
            assert!(result.fetchNumeric().await.expect("ligne").is_some());
        }
        let error = result
            .fetchNumeric()
            .await
            .expect_err("échec après les lignes");
        assert_eq!(error.operation(), Operation::Fetch);
        assert!(result.has_failed());
        assert!(
            matches!(result.fetchNumeric().await, Ok(None)),
            "erreur terminale"
        );
        drop(result);

        let whole = lease
            .query(engine.failing_stream())
            .await
            .expect("ouverture");
        let error = whole
            .fetchAllNumeric(BOUND)
            .await
            .expect_err("aucune ligne livrée sans fin réussie");
        assert_eq!(error.operation(), Operation::Fetch);
        drop(lease);

        assert!(committed_ids(&pool, p).await.is_empty());
    });
}

/// Un consommateur qui abandonne le flux en cours : la session est remise en état
/// avant le prochain emprunt, qui lit toutes les lignes sur la même connexion.
pub fn an_interrupted_consumer_leaves_a_usable_connection<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.block_on(async {
        let mut lease = pool.acquire().await.expect("emprunt");
        for id in 1..=FAULT_ROWS {
            lease.exec(insert(p, id, "ligne")).await.expect("insertion");
        }
        let mut result = lease.query(select_all(p)).await.expect("lecture");
        assert!(result.fetchNumeric().await.expect("ligne").is_some());
        drop(result);
        drop(lease);

        assert_eq!(
            committed_ids(&pool, p).await,
            (1..=FAULT_ROWS).collect::<Vec<_>>()
        );
        assert_eq!(
            engine.opened(pool.connector()),
            1,
            "remise en état, pas remplacement"
        );
    });
}

// --- Transactions et chaîne d'erreurs ------------------------------------------

/// Les écritures d'une transaction ne sont visibles d'une autre connexion qu'après
/// `commit` ; un `rollback` n'en laisse aucune.
pub fn commit_publishes_and_rollback_discards<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 2);
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, 1, "validée"))
            .await
            .expect("insertion");
        assert!(committed_ids(&pool, p).await.is_empty(), "non validée");
        transaction.commit().await.expect("commit");
        assert_eq!(committed_ids(&pool, p).await, [1]);

        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, 2, "annulée"))
            .await
            .expect("insertion");
        transaction.rollback().await.expect("rollback");
        drop(writer);
        assert_eq!(committed_ids(&pool, p).await, [1]);
    });
}

/// Le rollback d'un savepoint annule ses seules écritures ; la transaction extérieure
/// garde les siennes et les valide.
pub fn a_savepoint_rollback_keeps_the_outer_writes<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 2);
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, 1, "extérieure"))
            .await
            .expect("insertion");
        let mut inner = transaction.savepoint().await.expect("savepoint");
        inner
            .exec(insert(p, 2, "intérieure"))
            .await
            .expect("insertion");
        inner.rollback().await.expect("rollback du savepoint");
        transaction
            .exec(insert(p, 3, "après"))
            .await
            .expect("insertion");
        transaction.commit().await.expect("commit");
        drop(writer);
        assert_eq!(committed_ids(&pool, p).await, [1, 3]);
    });
}

/// Un échec dans un savepoint, suivi de son rollback : la transaction extérieure
/// garde les écritures de l'appelant, continue et les valide.
pub fn a_failed_savepoint_keeps_the_outer_writes<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 2);
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, SENSITIVE_KEY, "extérieure"))
            .await
            .expect("insertion");
        let mut inner = transaction.savepoint().await.expect("savepoint");
        inner
            .exec(insert(p, 2, "intérieure, annulée"))
            .await
            .expect("insertion dans le savepoint");
        let failure = inner
            .exec(insert(p, SENSITIVE_KEY, SENSITIVE))
            .await
            .expect_err("clé primaire en double");
        let error = inner.rollback_after(failure).await;
        assert_eq!(error.operation(), Operation::Execute);
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert!(error.cleanup().is_none(), "rollback du savepoint confirmé");
        assert_redacted(&error);

        transaction
            .exec(insert(p, 3, "après"))
            .await
            .expect("la transaction extérieure continue");
        transaction.commit().await.expect("commit");
        drop(writer);
        assert_eq!(committed_ids(&pool, p).await, [3, SENSITIVE_KEY]);
    });
}

/// Un échec SQL dans une transaction : l'appelant attend le rollback et reçoit
/// l'erreur d'origine, lisible (opération, catégorie) sans valeur liée ; rien n'est
/// écrit et la connexion reste utilisable.
pub fn a_sql_failure_is_followed_by_rollback<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 2);
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, 1, "première"))
            .await
            .expect("insertion");
        let failure = transaction
            .exec(insert(p, 1, SENSITIVE))
            .await
            .expect_err("clé primaire en double");
        let error = transaction.rollback_after(failure).await;

        assert_eq!(error.operation(), Operation::Execute);
        assert_eq!(error.kind(), DbErrorKind::ConstraintViolation);
        assert!(error.cleanup().is_none(), "rollback confirmé");
        assert!(!error.is_transient(), "aucune relance à tenter");
        assert_redacted(&error);

        assert!(committed_ids(&pool, p).await.is_empty());
        let mut again = writer.begin(p).await.expect("connexion réutilisable");
        again
            .exec(insert(p, 1, "reprise"))
            .await
            .expect("insertion");
        again.commit().await.expect("commit");
        drop(writer);
        assert_eq!(committed_ids(&pool, p).await, [1]);
    });
}

/// La connexion tombe pendant `COMMIT` : l'issue est inconnue, la cause du pilote
/// est jointe, rien n'est relancé et la session est invalidée ; l'appelant vérifie
/// l'état dans une nouvelle connexion.
pub fn a_commit_with_unknown_outcome_invalidates_the_session<E: Engine>(engine: &E) {
    let p = engine.platform();
    let pool = pool(engine, 1);
    engine.cut_next_commit(pool.connector());
    engine.block_on(async {
        let mut writer = pool.acquire().await.expect("emprunt");
        let mut transaction = writer.begin(p).await.expect("begin");
        transaction
            .exec(insert(p, 1, SENSITIVE))
            .await
            .expect("insertion");
        let error = transaction.commit().await.expect_err("connexion perdue");

        assert_eq!(error.operation(), Operation::Commit);
        assert_eq!(error.kind(), DbErrorKind::ConnectionLost);
        assert_eq!(error.commit_outcome(), Some(CommitOutcome::Unknown));
        assert!(!error.is_transient(), "effet non établi : pas de relance");
        assert!(error.causes().next().is_some(), "erreur du pilote en cause");
        assert_redacted(&error);
        drop(writer);

        let state = committed_ids(&pool, p).await;
        assert!(
            state.is_empty() || state == [1],
            "état vérifiable : {state:?}"
        );
        assert_eq!(engine.opened(pool.connector()), 2, "nouvelle connexion");
    });
}

/// Déclare un test par scénario du contrat pour le moteur donné. Le fichier du
/// contrat doit être le module `dbal` de la racine de la cible de test.
///
/// - `dbal_contract!(engine)` : `engine` implémente [`Engine`], évalué par test.
/// - `dbal_contract!(optional engine, server_feature = "feature")` : moteur sur
///   serveur. Hors de cette feature, chaque test est déclaré `#[ignore]` et s'annonce
///   ignoré au lieu de passer à vide. `engine` est un `Option<E>`, dont le
///   constructeur échoue explicitement, sous la feature, si le DSN manque.
/// - `…, without_connection_loss = "raison"` : écart de capacité d'un moteur sans
///   lien à perdre (SQLite embarqué) ; le scénario d'issue inconnue au `COMMIT` est
///   déclaré `#[ignore]` avec cette raison, visible dans la sortie de `cargo test`.
#[macro_export]
macro_rules! dbal_contract {
    (@run (always $engine:expr) $scenario:ident) => {
        $crate::dbal::$scenario(&$engine)
    };
    (@run (optional $engine:expr) $scenario:ident) => {
        if let Some(engine) = $engine {
            $crate::dbal::$scenario(&engine)
        }
    };
    (@test $mode:tt (ungated) $scenario:ident $(#[$attr:meta])*) => {
        #[test]
        $(#[$attr])*
        fn $scenario() {
            $crate::dbal_contract!(@run $mode $scenario);
        }
    };
    (@test $mode:tt (feature $feature:literal) $scenario:ident $(#[$attr:meta])*) => {
        #[test]
        #[cfg_attr(
            not(feature = $feature),
            ignore = "moteur sur serveur : activer la feature de test du pilote et fournir son DSN (docs/moteur-rust.md § R3.3)"
        )]
        $(#[$attr])*
        fn $scenario() {
            $crate::dbal_contract!(@run $mode $scenario);
        }
    };
    (@contract $mode:tt $gate:tt $(, $reason:literal)?) => {
        $crate::dbal_contract!(
            @scenarios $mode $gate;
            columns_are_read_by_position,
            duplicate_names_are_ambiguous_by_name,
            typed_nulls_round_trip,
            integer_bounds_round_trip,
            empty_result_differs_from_null_row,
            quoted_and_utf8_texts_round_trip,
            null_differs_from_empty_text,
            a_duplicate_key_is_a_typed_constraint_violation,
            an_integrity_error_keeps_the_earlier_autocommit_write,
            the_stream_owns_its_connection_until_freed,
            a_slow_read_is_awaited,
            an_error_after_rows_is_terminal,
            an_interrupted_consumer_leaves_a_usable_connection,
            commit_publishes_and_rollback_discards,
            a_savepoint_rollback_keeps_the_outer_writes,
            a_failed_savepoint_keeps_the_outer_writes,
            a_sql_failure_is_followed_by_rollback,
        );

        $crate::dbal_contract!(
            @test $mode $gate a_commit_with_unknown_outcome_invalidates_the_session
            $(#[ignore = $reason])?
        );
    };
    (@scenarios $mode:tt $gate:tt; $($scenario:ident),+ $(,)?) => {
        $( $crate::dbal_contract!(@test $mode $gate $scenario); )+
    };
    (optional $engine:expr, server_feature = $feature:literal $(,)?) => {
        $crate::dbal_contract!(@contract (optional $engine) (feature $feature));
    };
    ($engine:expr $(, without_connection_loss = $reason:literal)? $(,)?) => {
        $crate::dbal_contract!(@contract (always $engine) (ungated) $(, $reason)?);
    };
}
