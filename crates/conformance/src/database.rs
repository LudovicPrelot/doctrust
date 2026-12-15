//! Base fraîche d'un cas : création, chargement du jeu, lecture d'état, panne
//! injectée et suppression.
//!
//! - SQLite : un fichier neuf du dossier temporaire, en WAL, supprimé avec ses
//!   journaux.
//! - PostgreSQL : un schéma neuf de la base désignée par `ORM_TEST_POSTGRES_URL`,
//!   supprimé par `DROP SCHEMA … CASCADE`. Le DSN ne sort jamais du programme : les
//!   erreurs du DBAL sont expurgées.
//!
//! La suppression explicite rend son échec ; la garde `Drop` ne sert qu'en cas de
//! panique. Un programme tué (`SIGKILL`) laisse sa base, ce qu'aucune garde ne couvre.

use crate::canonical::{self, CanonicalError};
use crate::fixture::{Dataset, Dialect, Generator, Table};
use doctrust_dbal::pool::{Connector, Timer};
use doctrust_dbal::transaction::Transaction;
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{Column, DbError, Platform, Value, ValueType};
use doctrust_driver_postgres::Driver::PgSQL::Driver::Driver as PgDriver;
use doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver as SqliteDriver;
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::runtime::Runtime;

/// Moteur visé par `--engine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Sqlite,
    Postgres,
}

impl Engine {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sqlite" => Some(Engine::Sqlite),
            "postgres" => Some(Engine::Postgres),
            _ => None,
        }
    }

    /// Nom du moteur dans le corpus (`engines`, `dialects`, SQL par moteur).
    pub fn name(self) -> &'static str {
        match self {
            Engine::Sqlite => "sqlite",
            Engine::Postgres => "postgres",
        }
    }

    pub fn platform(self) -> Platform {
        match self {
            Engine::Sqlite => Platform::Sqlite,
            Engine::Postgres => Platform::Postgres,
        }
    }

    /// Capacité du corpus (`requires`) disponible sur ce moteur. SQLite embarqué n'a
    /// pas de lien à perdre pendant `COMMIT` : pas de `fault-injection` (R3.3).
    pub fn supports(self, capability: &str) -> bool {
        match capability {
            "transactions" | "savepoints" | "returning" | "deferred-constraints" => true,
            "fault-injection" => self == Engine::Postgres,
            _ => false,
        }
    }
}

/// Connecteur qui joue `connection_setup` du jeu sur chaque connexion qu'il ouvre et
/// compte ses ouvertures (connexion `available` ou `replaced` après `acquire`).
pub struct SetupConnector<C> {
    inner: C,
    platform: Platform,
    setup: Vec<String>,
    opened: AtomicUsize,
}

impl<C> SetupConnector<C> {
    pub fn new(inner: C, platform: Platform, setup: Vec<String>) -> Self {
        Self {
            inner,
            platform,
            setup,
            opened: AtomicUsize::new(0),
        }
    }

    /// Connexions ouvertes avec succès par ce connecteur.
    pub fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }
}

impl<C: Connector> SetupConnector<C> {
    /// Session préparée par `connection_setup`, hors du compte des ouvertures : le
    /// chargement et la lecture d'état ne passent pas par le pool.
    pub async fn open(&self) -> Result<C::Session, DbError> {
        let mut session = self.inner.connect().await?;
        for sql in &self.setup {
            session
                .exec(Query::new(self.platform, sql.as_str()))
                .await?;
        }
        Ok(session)
    }
}

impl<C: Connector> Connector for SetupConnector<C> {
    type Session = C::Session;

    async fn connect(&self) -> Result<C::Session, DbError> {
        let session = self.open().await?;
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(session)
    }
}

/// Base fraîche d'un moteur.
pub trait Fresh {
    type Driver: Connector;
    type Timer: Timer;

    /// Nouveau pilote vers la base fraîche.
    fn driver(&self) -> Result<Self::Driver, DbError>;

    fn timer(&self) -> Self::Timer;

    /// Le prochain `COMMIT` qui écrit dans une table du jeu perd sa connexion.
    fn cut_next_commit(&self, rt: &Runtime, tables: &[&str]) -> Result<(), String>;

    /// Supprime la base ; rend la raison d'un échec.
    fn remove(&mut self, rt: &Runtime) -> Result<(), String>;
}

/// Attente maximale d'un verrou par une session PostgreSQL hors pool (administration,
/// lecture d'état) : un verrou que garde la transaction du bail, sur le même fil,
/// donne une erreur au lieu de bloquer le programme.
const LOCK_TIMEOUT: &str = "SET lock_timeout = '5s'";

/// Instant présent en nanosecondes : rend uniques les noms de base d'un même pid.
fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
}

/// Fichier SQLite neuf du dossier temporaire.
pub struct SqliteFile {
    path: PathBuf,
    removed: bool,
}

/// Suffixes des fichiers d'une base SQLite : la base, ses journaux WAL et rollback.
const SQLITE_FILES: [&str; 4] = ["", "-wal", "-shm", "-journal"];

impl SqliteFile {
    /// Crée le fichier, vide : il ne peut pas désigner une base existante.
    pub fn create() -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "doctrust-conformance-{}-{}.sqlite",
            std::process::id(),
            nanos()
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            path,
            removed: false,
        })
    }

    /// Supprime la base et ses journaux. Sous Windows, un fichier encore ouvert par
    /// le fil d'une connexion qui se ferme résiste un instant : on réessaie.
    fn remove_files(path: &Path) -> Result<(), String> {
        for suffix in SQLITE_FILES {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            let file = PathBuf::from(file);
            let mut attempt = 0;
            loop {
                match std::fs::remove_file(&file) {
                    Ok(()) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                    Err(e) if attempt == 40 => {
                        return Err(format!("suppression de {} : {e}", file.display()))
                    }
                    Err(_) => {
                        attempt += 1;
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Fresh for SqliteFile {
    type Driver = SqliteDriver;
    type Timer = doctrust_driver_sqlite::TokioTimer;

    fn driver(&self) -> Result<SqliteDriver, DbError> {
        Ok(SqliteDriver::file(&self.path))
    }

    fn timer(&self) -> Self::Timer {
        doctrust_driver_sqlite::TokioTimer
    }

    fn cut_next_commit(&self, _rt: &Runtime, _tables: &[&str]) -> Result<(), String> {
        Err("fault-injection indisponible sous SQLite".to_owned())
    }

    fn remove(&mut self, _rt: &Runtime) -> Result<(), String> {
        self.removed = true;
        Self::remove_files(&self.path)
    }
}

impl Drop for SqliteFile {
    fn drop(&mut self) {
        if !self.removed {
            if let Err(reason) = Self::remove_files(&self.path) {
                eprintln!("doctrust-conformance: nettoyage en échec : {reason}");
            }
        }
    }
}

/// Schéma PostgreSQL neuf, sur la base du DSN.
pub struct PostgresSchema {
    url: String,
    name: String,
    removed: bool,
}

impl PostgresSchema {
    /// Crée le schéma par une session d'administration. Son nom part sur stderr :
    /// un schéma laissé par un programme tué se retrouve.
    pub fn create(rt: &Runtime, url: String) -> Result<Self, DbError> {
        let name = format!("x12_{}_{}", std::process::id(), nanos());
        eprintln!("doctrust-conformance: schéma PostgreSQL {name}");
        let quoted = quote(Platform::Postgres, &name);
        admin(rt, &url, &[format!("CREATE SCHEMA {quoted}")])?;
        Ok(Self {
            url,
            name,
            removed: false,
        })
    }

    fn drop_schema(&self, rt: &Runtime) -> Result<(), String> {
        let quoted = quote(Platform::Postgres, &self.name);
        admin(
            rt,
            &self.url,
            &[format!("DROP SCHEMA IF EXISTS {quoted} CASCADE")],
        )
        .map_err(|error| format!("suppression du schéma {} : {error}", self.name))
    }
}

/// Exécute `statements` dans l'ordre sur une session hors pool ; s'arrête à la
/// première erreur, rendue sans DSN (erreurs expurgées du DBAL).
fn admin(rt: &Runtime, url: &str, statements: &[String]) -> Result<(), DbError> {
    rt.block_on(async {
        let mut session = PgDriver::from_url(url)?.connect().await?;
        session
            .exec(Query::new(Platform::Postgres, LOCK_TIMEOUT))
            .await?;
        for sql in statements {
            session
                .exec(Query::new(Platform::Postgres, sql.as_str()))
                .await?;
        }
        Ok(())
    })
}

impl Fresh for PostgresSchema {
    type Driver = PgDriver;
    type Timer = doctrust_driver_postgres::TokioTimer;

    fn driver(&self) -> Result<PgDriver, DbError> {
        Ok(PgDriver::from_url(&self.url)?.with_search_path(&self.name))
    }

    fn timer(&self) -> Self::Timer {
        doctrust_driver_postgres::TokioTimer
    }

    /// Recette de R3.3 (`crates/driver-postgres/tests/contract.rs`) étendue à toutes
    /// les tables du jeu : un trigger de contrainte différé termine la session qui
    /// valide la première écriture, avant la validation.
    fn cut_next_commit(&self, rt: &Runtime, tables: &[&str]) -> Result<(), String> {
        let schema = quote(Platform::Postgres, &self.name);
        let mut statements = vec![
            format!("CREATE SEQUENCE {schema}.cut_once"),
            format!(
                "CREATE FUNCTION {schema}.cut_commit() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN \
                     IF nextval('{schema}.cut_once') = 1 THEN \
                         PERFORM pg_terminate_backend(pg_backend_pid()); \
                     END IF; \
                     RETURN NULL; \
                 END $$"
            ),
        ];
        for table in tables {
            let table = quote(Platform::Postgres, table);
            statements.push(format!(
                "CREATE CONSTRAINT TRIGGER cut_commit AFTER INSERT OR UPDATE OR DELETE \
                 ON {schema}.{table} DEFERRABLE INITIALLY DEFERRED FOR EACH ROW \
                 EXECUTE FUNCTION {schema}.cut_commit()"
            ));
        }
        admin(rt, &self.url, &statements).map_err(|error| format!("panne non posée : {error}"))
    }

    fn remove(&mut self, rt: &Runtime) -> Result<(), String> {
        self.removed = true;
        self.drop_schema(rt)
    }
}

impl Drop for PostgresSchema {
    fn drop(&mut self) {
        if self.removed {
            return;
        }
        let outcome = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("environnement Tokio : {e}"))
            .and_then(|rt| self.drop_schema(&rt));
        if let Err(reason) = outcome {
            eprintln!("doctrust-conformance: nettoyage en échec : {reason}");
        }
    }
}

/// Identifiant cité par la plateforme.
pub fn quote(platform: Platform, identifier: &str) -> String {
    platform.platform().quoteSingleIdentifier(identifier)
}

/// `INSERT` d'une ligne de `table`, marqueurs de la plateforme.
pub fn insert_sql(platform: Platform, table: &str, columns: &[String]) -> String {
    let names: Vec<String> = columns.iter().map(|c| quote(platform, c)).collect();
    let markers: Vec<String> = (1..=columns.len())
        .map(|n| platform.platform().placeholder(n))
        .collect();
    format!(
        "INSERT INTO {} ({}) VALUES ({})",
        quote(platform, table),
        names.join(", "),
        markers.join(", ")
    )
}

/// Lecture d'état d'une table : colonnes déclarées, ordre de la clé primaire.
pub fn state_sql(platform: Platform, table: &str, spec: &Table) -> String {
    let columns: Vec<String> = spec
        .columns
        .iter()
        .map(|(name, _)| quote(platform, name))
        .collect();
    let order: Vec<String> = spec
        .primary_key
        .iter()
        .map(|c| quote(platform, c))
        .collect();
    format!(
        "SELECT {} FROM {} ORDER BY {}",
        columns.join(", "),
        quote(platform, table),
        order.join(", ")
    )
}

/// Lignes d'un générateur, colonnes dans l'ordre du jeu.
pub fn generated_rows(generator: &Generator) -> Result<Vec<Vec<Value>>, CanonicalError> {
    let none = HashMap::new();
    (0..generator.count)
        .map(|i| {
            generator
                .columns
                .iter()
                .map(|(column, rule)| {
                    if let Some(value) = &rule.value {
                        return canonical::decode(value, &none);
                    }
                    if let Some(from) = rule.from {
                        let step = rule.step.unwrap_or(1);
                        let offset = i64::try_from(i).ok().and_then(|i| i.checked_mul(step));
                        return offset
                            .and_then(|offset| from.checked_add(offset))
                            .map(Value::Integer)
                            .ok_or_else(|| {
                                CanonicalError::Malformed(format!("{column} : clé hors i64"))
                            });
                    }
                    match rule.cycle.as_deref() {
                        Some(cycle) if !cycle.is_empty() => {
                            canonical::decode(&cycle[i % cycle.len()], &none)
                        }
                        _ => Err(CanonicalError::Malformed(format!(
                            "{column} : règle sans value, from ni cycle"
                        ))),
                    }
                })
                .collect()
        })
        .collect()
}

/// Insertions du jeu, état initial puis lignes générées : `INSERT` et valeurs liées.
/// Calculées avant tout événement : une valeur sans forme DBAL refuse le cas.
pub fn rows(
    platform: Platform,
    dataset: &Dataset,
) -> Result<Vec<(String, Vec<Value>)>, CanonicalError> {
    let none = HashMap::new();
    let mut rows: Vec<(String, Vec<Value>)> = Vec::new();
    for (table, initial) in &dataset.initial_state {
        let sql = insert_sql(platform, table, &initial.columns);
        for values in &initial.values {
            let values = values
                .iter()
                .map(|value| canonical::decode(value, &none))
                .collect::<Result<_, _>>()?;
            rows.push((sql.clone(), values));
        }
    }
    for generator in &dataset.generate {
        let columns: Vec<String> = generator.columns.iter().map(|(c, _)| c.clone()).collect();
        let sql = insert_sql(platform, &generator.table, &columns);
        for values in generated_rows(generator)? {
            rows.push((sql.clone(), values));
        }
    }
    Ok(rows)
}

/// Charge le jeu : `schema`, puis `rows` et `after_initial_state` dans une
/// transaction.
pub fn load<C: Connector>(
    rt: &Runtime,
    platform: Platform,
    connector: &SetupConnector<C>,
    dialect: &Dialect,
    rows: &[(String, Vec<Value>)],
) -> Result<(), DbError> {
    rt.block_on(async {
        let mut session = connector.open().await?;
        for sql in &dialect.schema {
            session.exec(Query::new(platform, sql.as_str())).await?;
        }
        let mut tx = Transaction::begin(&mut session, platform).await?;
        for (sql, values) in rows {
            tx.exec(Query::new(platform, sql.as_str()).with_params(values.clone()))
                .await?;
        }
        for sql in &dialect.after_initial_state {
            tx.exec(Query::new(platform, sql.as_str())).await?;
        }
        tx.commit().await?;
        Ok(())
    })
}

/// État de toutes les tables du jeu, lu par une nouvelle session hors transaction.
pub async fn read_state<C: Connector>(
    connector: &SetupConnector<C>,
    platform: Platform,
    dataset: &Dataset,
) -> Result<Map<String, Json>, DbError> {
    let mut session = connector.open().await?;
    if platform == Platform::Postgres {
        session.exec(Query::new(platform, LOCK_TIMEOUT)).await?;
    }
    let mut state = Map::new();
    for (table, spec) in &dataset.tables {
        let mut query = Query::new(platform, state_sql(platform, table, spec));
        // `expecting` type toutes les colonnes ou aucune : une seule colonne décimale
        // (précision inconnue du jeu) laisse toute la table aux types du pilote.
        let typed: Option<Vec<Column>> = spec
            .columns
            .iter()
            .map(|(name, column)| state_type(&column.value_type).map(|t| Column::new(name, t)))
            .collect();
        if let Some(columns) = typed {
            query = query.expecting(Arc::from(columns));
        }
        let mut result = DbalResult::new(session.query(query).await?);
        let mut values = Vec::new();
        while let Some(row) = result.fetchNumeric().await? {
            values.push(Json::Array(
                row.values().iter().map(canonical::encode).collect(),
            ));
        }
        let columns: Vec<&str> = spec.columns.iter().map(|(name, _)| name.as_str()).collect();
        state.insert(table.clone(), json!({"columns": columns, "values": values}));
    }
    Ok(state)
}

/// Type d'une colonne du jeu pour la lecture d'état ; `None` pour un décimal, dont le
/// jeu ne donne ni précision ni échelle.
fn state_type(name: &str) -> Option<ValueType> {
    match canonical::value_type(name)? {
        ValueType::Decimal { .. } => None,
        other => Some(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMERCE: &str = include_str!("../../../contracts/fixtures/datasets/commerce-v1.json");

    #[test]
    fn engines_and_their_capabilities() {
        assert_eq!(Engine::parse("sqlite"), Some(Engine::Sqlite));
        assert_eq!(Engine::parse("postgres"), Some(Engine::Postgres));
        assert_eq!(Engine::parse("mysql"), None);
        assert_eq!(Engine::Postgres.platform(), Platform::Postgres);
        for capability in [
            "transactions",
            "savepoints",
            "returning",
            "deferred-constraints",
        ] {
            assert!(Engine::Sqlite.supports(capability), "{capability}");
            assert!(Engine::Postgres.supports(capability), "{capability}");
        }
        assert!(!Engine::Sqlite.supports("fault-injection"));
        assert!(Engine::Postgres.supports("fault-injection"));
        assert!(!Engine::Postgres.supports("orm"));
        assert!(!Engine::Sqlite.supports("inconnue"));
    }

    #[test]
    fn inserts_use_the_platform_markers() {
        let columns = ["id".to_owned(), "label".to_owned()];
        assert_eq!(
            insert_sql(Platform::Postgres, "ledger_entry", &columns),
            r#"INSERT INTO "ledger_entry" ("id", "label") VALUES ($1, $2)"#
        );
        let sqlite = insert_sql(Platform::Sqlite, "ledger_entry", &columns);
        assert!(
            sqlite.starts_with(r#"INSERT INTO "ledger_entry" ("id", "label") VALUES ("#),
            "{sqlite}"
        );
    }

    #[test]
    fn the_state_is_read_in_declared_order_by_primary_key() {
        let dataset: Dataset = serde_json::from_str(COMMERCE).expect("jeu");
        let (table, spec) = &dataset.tables[2];
        assert_eq!(
            state_sql(Platform::Sqlite, table, spec),
            r#"SELECT "id", "order_id", "sku", "quantity" FROM "order_line" ORDER BY "id""#
        );
    }

    #[test]
    fn generated_rows_follow_value_from_and_cycle() {
        let dataset: Dataset = serde_json::from_str(COMMERCE).expect("jeu");
        let rows = generated_rows(&dataset.generate[0]).expect("lignes");
        assert_eq!(rows.len(), 200);
        assert_eq!(
            rows[0],
            [Value::Integer(1000), Value::Integer(3), Value::Integer(100)]
        );
        assert_eq!(
            rows[4],
            [Value::Integer(1004), Value::Integer(3), Value::Integer(200)]
        );
        assert_eq!(rows[199][0], Value::Integer(1199));
    }

    #[test]
    fn a_step_spaces_the_generated_keys() {
        let generator: Generator = serde_json::from_str(
            r#"{"table": "t", "count": 3, "columns": {"id": {"from": 10, "step": 5}, "flag": {"value": {"null": "text"}}}}"#,
        )
        .expect("générateur");
        let rows = generated_rows(&generator).expect("lignes");
        let ids: Vec<&Value> = rows.iter().map(|row| &row[0]).collect();
        assert_eq!(
            ids,
            [
                &Value::Integer(10),
                &Value::Integer(15),
                &Value::Integer(20)
            ]
        );
        assert_eq!(rows[2][1], Value::Null(ValueType::Text));
    }

    #[test]
    fn state_types_come_from_the_dataset() {
        assert_eq!(state_type("integer"), Some(ValueType::Integer));
        assert_eq!(state_type("text"), Some(ValueType::Text));
        assert_eq!(state_type("decimal"), None);
    }
}
