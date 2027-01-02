//! R4.1.e : le mapping `commerce-v1` décrit les entités et les colonnes du jeu du même nom,
//! et chaque colonne se relit dans le type qu'il déclare, sur SQLite et PostgreSQL. Données
//! synthétiques.

use doctrust_dbal::pool::Connector;
use doctrust_dbal::Driver::Connection::Connection as _;
use doctrust_dbal::Query::Query;
use doctrust_dbal::Result::Result as DbalResult;
use doctrust_dbal::{Column, Platform, Value, ValueType};
use doctrust_orm::mapping_config::load;
use doctrust_orm::Mapping::AssociationMapping::AssociationMapping;
use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
use doctrust_orm::Mapping::ClassMetadataFactory::ClassMetadataFactory;
use doctrust_orm::Mapping::OneToManyAssociationMapping::SortDirection;
use serde_json::{json, Map, Value as Json};
use std::fs::File;
use std::path::{Path, PathBuf};

fn fixture(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/fixtures")
        .join(relative)
}

fn registry() -> ClassMetadataFactory {
    load(File::open(fixture("mappings/valid/commerce-v1.json")).unwrap()).unwrap()
}

fn dataset() -> Json {
    let text = std::fs::read(fixture("datasets/commerce-v1.json")).unwrap();
    serde_json::from_slice(&text).unwrap()
}

/// Colonnes d'une entité, celles de ses champs puis de ses relations : nom, type, nullité.
fn columns(
    registry: &ClassMetadataFactory,
    class: &ClassMetadata,
) -> Vec<(String, ValueType, bool)> {
    let fields = class.getFieldNames().into_iter().map(|name| {
        let field = class.getFieldMapping(name).unwrap();
        (field.columnName.clone(), field.r#type, field.nullable)
    });
    let relations = class.getAssociationMappings().into_iter();
    let joins = relations.filter_map(|relation| match relation {
        AssociationMapping::ManyToOne(owning) => {
            let target = registry.getMetadataFor(&owning.targetEntity).unwrap();
            let key = target.getSingleIdentifierFieldName().unwrap();
            let column = &owning.joinColumn;
            Some((
                column.name.clone(),
                target.getTypeOfField(key).unwrap(),
                column.nullable,
            ))
        }
        AssociationMapping::OneToMany(_) => None,
    });
    fields.chain(joins).collect()
}

/// Entité, sous la forme de `entities` dans un jeu.
fn described_entity(class: &ClassMetadata) -> Json {
    let fields: Map<String, Json> = class
        .getFieldNames()
        .into_iter()
        .filter(|name| !class.isIdentifier(name))
        .map(|name| {
            let column = class.getColumnName(name).unwrap().as_str();
            (name.to_owned(), json!(column))
        })
        .collect();
    let (mut to_one, mut to_many) = (Map::new(), Map::new());
    for relation in class.getAssociationMappings() {
        match relation {
            AssociationMapping::ManyToOne(owning) => to_one.insert(
                owning.fieldName.clone(),
                json!({
                    "entity": owning.targetEntity,
                    "column": owning.joinColumn.name,
                    "optional": owning.joinColumn.nullable,
                }),
            ),
            AssociationMapping::OneToMany(inverse) => {
                // Un jeu ne trie que dans l'ordre croissant.
                let ascending = |(name, direction): &(String, SortDirection)| {
                    assert_eq!(*direction, SortDirection::Ascending, "{name}");
                    name.clone()
                };
                let sort: Vec<String> = inverse.orderBy.iter().map(ascending).collect();
                to_many.insert(
                    inverse.fieldName.clone(),
                    json!({
                        "entity": inverse.targetEntity,
                        "mapped_by": inverse.mappedBy,
                        "order_by": sort,
                    }),
                )
            }
        };
    }
    let mut entity = json!({
        "table": class.getTableName().as_str(),
        "id": class.getSingleIdentifierColumnName().unwrap().as_str(),
        "fields": fields,
    });
    for (kind, relations) in [("to_one", to_one), ("to_many", to_many)] {
        if !relations.is_empty() {
            entity[kind] = Json::Object(relations);
        }
    }
    entity
}

/// Table d'une entité, sous la forme de `tables` dans un jeu.
fn described_table(registry: &ClassMetadataFactory, class: &ClassMetadata) -> Json {
    let mut described = Map::new();
    for (name, r#type, nullable) in columns(registry, class) {
        let name_of_type = r#type.to_string().to_lowercase();
        described.insert(name, json!({"type": name_of_type, "nullable": nullable}));
    }
    let key = class.getSingleIdentifierColumnName().unwrap().as_str();
    if class.usesIdGenerator() {
        described[key]["generated"] = json!(true);
    }
    for relation in class.getAssociationMappings() {
        if let AssociationMapping::ManyToOne(owning) = relation {
            let column = &owning.joinColumn;
            let target = registry.getMetadataFor(&owning.targetEntity).unwrap();
            let table = target.getTableName().as_str();
            described[&column.name]["references"] =
                json!(format!("{table}.{}", column.referencedColumnName));
        }
    }
    json!({"columns": described, "primary_key": [key]})
}

#[test]
fn the_mapping_describes_the_dataset() {
    let (registry, mut dataset) = (registry(), dataset());
    let (mut entities, mut tables) = (Map::new(), Map::new());
    for class in registry.getAllMetadata() {
        entities.insert(class.getName().to_owned(), described_entity(class));
        let table = class.getTableName().as_str().to_owned();
        tables.insert(table, described_table(&registry, class));
    }
    assert_eq!(Json::Object(entities), dataset["entities"]);
    // Le mapping ne déclare pas les index.
    for table in dataset["tables"].as_object_mut().unwrap().values_mut() {
        table.as_object_mut().unwrap().remove("indexes");
    }
    assert_eq!(Json::Object(tables), dataset["tables"]);
}

/// Valeur d'une ligne du jeu, qui n'a que des entiers, des textes et un entier nul.
fn value(json: &Json) -> Value {
    match json {
        Json::Number(number) => Value::Integer(number.as_i64().unwrap()),
        Json::String(text) => Value::from(text.as_str()),
        null => {
            assert_eq!(*null, json!({"null": "integer"}));
            Value::Null(ValueType::Integer)
        }
    }
}

/// Crée les tables du jeu, y insère ses lignes et relit chaque entité par son mapping : la
/// lecture échoue si une valeur n'est pas du type déclaré. Les tables disparaissent avec la
/// session.
fn read_back(driver: &impl Connector, platform: Platform, engine: &str) {
    let (registry, dataset) = (registry(), dataset());
    assert_eq!(
        registry.getAllMetadata().len(),
        dataset["tables"].as_object().unwrap().len()
    );
    let quoted = |names: &[&str]| {
        let quote = |name: &&str| platform.platform().quoteSingleIdentifier(name);
        names.iter().map(quote).collect::<Vec<_>>().join(", ")
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut session = driver.connect().await.unwrap();
        for sql in dataset["dialects"][engine]["schema"].as_array().unwrap() {
            let query = Query::new(platform, sql.as_str().unwrap());
            session.exec(query).await.unwrap();
        }
        // Les entités sont déclarées dans l'ordre que demandent les clés étrangères.
        for class in registry.getAllMetadata() {
            let table = class.getTableName().as_str();
            let rows = &dataset["initial_state"][table];
            let names = rows["columns"].as_array().unwrap().iter();
            let names: Vec<&str> = names.map(|name| name.as_str().unwrap()).collect();
            let markers: Vec<String> = (1..=names.len())
                .map(|n| platform.platform().placeholder(n))
                .collect();
            let insert = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                quoted(&[table]),
                quoted(&names),
                markers.join(", ")
            );
            for row in rows["values"].as_array().unwrap() {
                let values = row.as_array().unwrap().iter().map(value).collect();
                let query = Query::new(platform, insert.as_str()).with_params(values);
                session.exec(query).await.unwrap();
            }
        }
        for class in registry.getAllMetadata() {
            let table = class.getTableName().as_str();
            let columns = columns(&registry, class);
            let names: Vec<&str> = columns.iter().map(|(name, ..)| name.as_str()).collect();
            let expected: Vec<Column> = columns
                .iter()
                .map(|(name, r#type, _)| Column::new(name, *r#type))
                .collect();
            let select = format!("SELECT {} FROM {}", quoted(&names), quoted(&[table]));
            let query = Query::new(platform, select).expecting(expected.into());
            let result = DbalResult::new(session.query(query).await.unwrap());
            let rows = result.fetchAllNumeric(10).await.unwrap();
            assert!(!rows.is_empty(), "{table}");
            // Le jeu a une ligne sans valeur pour chaque colonne facultative.
            for (index, (name, _, nullable)) in columns.iter().enumerate() {
                let null = rows.iter().any(|row| row.values()[index].is_null());
                assert_eq!(null, *nullable, "{table}.{name}");
            }
        }
    });
}

#[test]
fn every_column_is_read_in_its_declared_type_on_sqlite() {
    let driver = doctrust_driver_sqlite::Driver::SQLite3::Driver::Driver::memory();
    read_back(&driver, Platform::Sqlite, "sqlite");
}

/// Les tables vont dans le schéma temporaire de la session.
#[test]
#[cfg_attr(
    not(feature = "test-postgres"),
    ignore = "serveur PostgreSQL : feature test-postgres et ORM_TEST_POSTGRES_URL"
)]
fn every_column_is_read_in_its_declared_type_on_postgres() {
    let url = std::env::var("ORM_TEST_POSTGRES_URL").expect(
        "ORM_TEST_POSTGRES_URL absente : lancer `sh tools/db/postgres-test.sh up` puis passer \
         son fichier par --env-file (docs/moteur-rust.md § R3.3)",
    );
    let driver = doctrust_driver_postgres::Driver::PgSQL::Driver::Driver::from_url(&url)
        .unwrap()
        .with_search_path("pg_temp");
    read_back(&driver, Platform::Postgres, "postgres");
}
