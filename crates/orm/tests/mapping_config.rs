//! R4.1.e : le registre se charge depuis une configuration JSON, dans des limites fixes. Les
//! fixtures de `contracts/fixtures/mappings/` font foi : le nom d'une fixture invalide est la
//! clé du catalogue qu'elle produit, sans `orm.`.

use doctrust_dbal::ValueType;
use doctrust_orm::mapping_config::{
    load, MappingConfigError, MAX_CONFIG_BYTES, MAX_ENTITIES, MAX_PROPERTIES,
};
use doctrust_orm::Mapping::ClassMetadata::{ClassMetadata, GeneratorType};
use doctrust_orm::Mapping::FieldMapping::FieldMapping;
use doctrust_orm::Mapping::JoinColumnMapping::JoinColumnMapping;
use doctrust_orm::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use doctrust_orm::Mapping::MappingException::MappingException;
use doctrust_orm::Mapping::OneToManyAssociationMapping::{
    OneToManyAssociationMapping, SortDirection,
};
use doctrust_orm::{ErrorMessage, MAX_ERRORS};
use serde_json::{json, Value as Json};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

const ID: &str = r#"{"fieldName": "id", "columnName": "id", "type": "integer", "id": true}"#;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
}

fn mappings() -> PathBuf {
    fixtures().join("mappings")
}

fn json_file(relative: &str) -> Json {
    serde_json::from_slice(&std::fs::read(fixtures().join(relative)).unwrap()).unwrap()
}

/// Fichiers d'un dossier de fixtures.
fn files(folder: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(mappings().join(folder)).unwrap();
    let files: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
    assert!(!files.is_empty(), "{folder}");
    files
}

/// Fixtures invalides : clé du catalogue attendue et fichier.
fn invalid_fixtures() -> Vec<(String, PathBuf)> {
    files("invalid")
        .into_iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_str().unwrap();
            // Le détail qui suit la clé distingue deux fixtures de la même erreur.
            let key: Vec<&str> = name.split('.').take(2).collect();
            (format!("orm.{}", key.join(".")), path)
        })
        .collect()
}

/// Erreurs d'un mapping bien formé, mais refusé.
fn errors(text: &str) -> Vec<MappingException> {
    match load(text.as_bytes()) {
        Err(MappingConfigError::Refused(errors)) => errors.errors().to_vec(),
        other => panic!("mapping refusé attendu : {other:?}"),
    }
}

/// Configuration d'une entité `Customer` : ses champs, puis le reste de son contenu.
fn customer(fields: &str, rest: &str) -> String {
    format!(
        r#"{{"entities": [{{"name": "Customer", "table": "customer", "fields": [{fields}]{rest}}}]}}"#
    )
}

/// `count` éléments d'une liste JSON, chacun écrit d'après son rang.
fn list(count: usize, item: impl Fn(usize) -> String) -> String {
    (0..count).map(item).collect::<Vec<_>>().join(", ")
}

#[test]
fn every_key_reaches_its_property() {
    let mut category = ClassMetadata::new("App\\Entity\\Category", "shop.category").unwrap();
    category.setIdGeneratorType(GeneratorType::Identity);
    let mut product = ClassMetadata::new("App\\Entity\\Product", "product").unwrap();
    let field = FieldMapping::new;
    for mapping in [
        FieldMapping {
            id: true,
            ..field(ValueType::Integer, "id", "id")
        },
        FieldMapping {
            nullable: true,
            notInsertable: true,
            notUpdatable: true,
            ..field(ValueType::Integer, "parentId", "parent_id")
        },
        field(ValueType::Integer, "position", "position"),
    ] {
        category.mapField(mapping).unwrap();
    }
    for mapping in [
        FieldMapping {
            id: true,
            ..field(ValueType::Text, "sku", "sku")
        },
        field(
            ValueType::Decimal {
                precision: 12,
                scale: 2,
            },
            "price",
            "price",
        ),
        FieldMapping {
            nullable: true,
            ..field(ValueType::Float, "weight", "weight")
        },
        field(ValueType::Boolean, "available", "available"),
        FieldMapping {
            nullable: true,
            ..field(ValueType::Bytes, "thumbnail", "thumbnail")
        },
        FieldMapping {
            notUpdatable: true,
            ..field(ValueType::Text, "createdBy", "created_by")
        },
        FieldMapping {
            notInsertable: true,
            ..field(ValueType::Float, "searchRank", "search_rank")
        },
    ] {
        product.mapField(mapping).unwrap();
    }
    category
        .mapManyToOne(ManyToOneAssociationMapping {
            inversedBy: Some("children".into()),
            ..ManyToOneAssociationMapping::new(
                "parent",
                "App\\Entity\\Category",
                JoinColumnMapping::new("parent_id", "id"),
            )
        })
        .unwrap();
    category
        .mapOneToMany(OneToManyAssociationMapping {
            orderBy: vec![
                ("position".into(), SortDirection::Descending),
                ("parent".into(), SortDirection::Ascending),
                ("id".into(), SortDirection::Ascending),
            ],
            ..OneToManyAssociationMapping::new("children", "App\\Entity\\Category", "parent")
        })
        .unwrap();
    product
        .mapManyToOne(ManyToOneAssociationMapping::new(
            "category",
            "App\\Entity\\Category",
            JoinColumnMapping {
                nullable: false,
                ..JoinColumnMapping::new("category_id", "id")
            },
        ))
        .unwrap();

    let source = File::open(mappings().join("valid/every-key.json")).unwrap();
    assert_eq!(load(source).unwrap().getAllMetadata(), [category, product]);
}

/// Une relation est facultative et une clé vient de l'application, sauf mention contraire.
#[test]
fn an_absent_key_takes_the_default_of_the_api() {
    let relation = r#", "manyToOne": [{"fieldName": "sponsor", "targetEntity": "Customer",
        "joinColumn": {"name": "sponsor_id", "referencedColumnName": "id"}}]"#;
    let mut expected = ClassMetadata::new("Customer", "customer").unwrap();
    expected
        .mapField(FieldMapping {
            id: true,
            ..FieldMapping::new(ValueType::Integer, "id", "id")
        })
        .unwrap();
    expected
        .mapManyToOne(ManyToOneAssociationMapping::new(
            "sponsor",
            "Customer",
            JoinColumnMapping::new("sponsor_id", "id"),
        ))
        .unwrap();
    let registry = load(customer(ID, relation).as_bytes()).unwrap();
    assert_eq!(registry.getAllMetadata(), [expected]);
}

/// À chaque niveau, le chargement suit le schéma : mêmes clés, même type pour chaque valeur,
/// mêmes noms et mêmes bornes.
#[test]
fn each_object_follows_the_schema() {
    let schema = json_file("mapping.schema.json");
    let document = json_file("mappings/valid/every-key.json");
    let samples = [
        ("null", json!(null)),
        ("boolean", json!(true)),
        ("integer", json!(1)),
        ("string", json!("id")),
        ("array", json!([])),
    ];
    // Un objet du schéma, et un objet du document qui le suit.
    for (declared, at) in [
        ("", ""),
        ("/$defs/entity", "/entities/0"),
        ("/$defs/field", "/entities/1/fields/1"),
        ("/$defs/many_to_one", "/entities/0/manyToOne/0"),
        (
            "/$defs/many_to_one/properties/joinColumn",
            "/entities/0/manyToOne/0/joinColumn",
        ),
        ("/$defs/one_to_many", "/entities/0/oneToMany/0"),
        (
            "/$defs/one_to_many/properties/orderBy/items",
            "/entities/0/oneToMany/0/orderBy/0",
        ),
    ] {
        // Le document, dont cet objet perd une clé ou en reçoit une autre valeur.
        let accepted = |key: &str, value: Option<&Json>| {
            let mut changed = document.clone();
            let object = changed.pointer_mut(at).unwrap().as_object_mut().unwrap();
            match value {
                Some(value) => object.insert(key.to_owned(), value.clone()),
                None => object.remove(key),
            };
            let loaded = load(changed.to_string().as_bytes());
            !matches!(loaded, Err(MappingConfigError::Unexpected { .. }))
        };
        let declared = schema.pointer(declared).unwrap();
        assert_eq!(declared["type"], json!("object"), "{at}");
        assert_eq!(declared["additionalProperties"], json!(false), "{at}");
        assert!(!accepted("unknown", Some(&json!(1))), "{at}/unknown");
        for (key, property) in declared["properties"].as_object().unwrap() {
            // Le champ choisi est un décimal, qui exige sa précision et son échelle.
            let required = declared["required"].as_array().unwrap();
            let required = required.contains(&json!(key)) || key == "precision" || key == "scale";
            assert_eq!(accepted(key, None), !required, "{at} sans {key}");
            for (name, sample) in &samples {
                let expected = property["type"] == json!(name);
                assert_eq!(accepted(key, Some(sample)), expected, "{at}/{key} : {name}");
            }
            for name in property["enum"].as_array().into_iter().flatten() {
                assert!(accepted(key, Some(name)), "{at}/{key} : {name}");
            }
            if property["type"] == json!("integer") {
                let minimum = property["minimum"].as_i64().unwrap();
                let maximum = property["maximum"].as_i64().unwrap();
                for value in [minimum - 1, minimum, maximum, maximum + 1] {
                    let expected = (minimum..=maximum).contains(&value);
                    let value = json!(value);
                    assert_eq!(
                        accepted(key, Some(&value)),
                        expected,
                        "{at}/{key} : {value}"
                    );
                }
            }
        }
    }
}

/// Le schéma prend les noms de types du corpus : un type ajouté là doit l'être ici.
#[test]
fn every_type_of_the_corpus_has_its_name() {
    let corpus = json_file("case.schema.json");
    for name in corpus["$defs"]["value_type"]["enum"].as_array().unwrap() {
        let size = match name.as_str() {
            Some("decimal") => r#", "precision": 12, "scale": 2"#,
            _ => "",
        };
        let field = format!(
            r#"{ID}, {{"fieldName": "value", "columnName": "value", "type": {name}{size}}}"#
        );
        let loaded = load(customer(&field, "").as_bytes());
        assert!(
            !matches!(loaded, Err(MappingConfigError::Unexpected { .. })),
            "{name}"
        );
    }
}

#[test]
fn each_valid_fixture_is_accepted() {
    for path in files("valid") {
        if let Err(refused) = load(File::open(&path).unwrap()) {
            panic!("{} : {refused}", path.display());
        }
    }
}

#[test]
fn each_invalid_fixture_is_refused_for_the_error_in_its_name() {
    for (expected, path) in invalid_fixtures() {
        let refused = load(File::open(&path).unwrap()).unwrap_err();
        let key = match &refused {
            MappingConfigError::Refused(errors) => {
                assert_eq!(errors.total(), 1, "{} : {refused}", path.display());
                errors.errors()[0].message().key()
            }
            other => other.message().key(),
        };
        assert_eq!(key, expected, "{} : {refused}", path.display());
    }
}

/// Une demande faite au registre a ses propres erreurs, que le chargement ne produit pas.
#[test]
fn every_error_of_a_mapping_has_its_invalid_fixture() {
    const REQUESTS: [&str; 5] = [
        "orm.mapping.class_is_not_a_valid_entity_or_mapped_super_class",
        "orm.mapping.mapping_not_found",
        "orm.mapping.no_field_name_found_for_column",
        "orm.mapping.no_id_defined",
        "orm.mapping.no_single_association_join_column_found",
    ];
    let declared: BTreeSet<String> = ErrorMessage::ALL
        .iter()
        .map(|message| message.key())
        .filter(|key| key.starts_with("orm.mapping."))
        // En-tête commun à toutes les erreurs.
        .filter(|key| *key != ErrorMessage::MappingRefused.key() && !REQUESTS.contains(key))
        .map(str::to_owned)
        .collect();
    let covered: BTreeSet<String> = invalid_fixtures()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.starts_with("orm.mapping."))
        .collect();
    assert_eq!(covered, declared);
}

/// Le message situe le défaut par sa ligne et sa colonne, sans recopier la configuration.
#[test]
fn a_defect_is_located_without_its_content() {
    let malformed = |line, column| MappingConfigError::Malformed { line, column };
    let unexpected = |line, column| MappingConfigError::Unexpected { line, column };
    let relation = |value: &str| {
        customer(
            ID,
            &format!(",\n\"manyToOne\": [{{\"inversedBy\": {value}}}]"),
        )
    };
    // Un champ entier, dont une clé réservée aux décimaux est nulle.
    let field = |key: &str| {
        let field = r#"{"fieldName": "size", "columnName": "size", "type": "integer","#;
        customer(&format!("{field}\n\"{key}\": null}}"), "")
    };
    for (text, expected) in [
        (String::new(), malformed(1, 0)),
        ("{\"entities\": [\nsecret".into(), malformed(2, 1)),
        ("{\"entities\": []}\n\"secret\"".into(), malformed(2, 1)),
        (
            "{\"entities\": [],\n\"secret\": 1}".into(),
            unexpected(2, 8),
        ),
        (
            "{\"entities\": [],\n\"entities\": []}".into(),
            unexpected(2, 10),
        ),
        ("{}".into(), unexpected(1, 2)),
        ("{\"entities\":\n\"secret\"}".into(), unexpected(2, 8)),
        // Un objet ne s'écrit pas comme la liste de ses valeurs. Les autres niveaux ont leur
        // fixture.
        ("[[]]".into(), unexpected(1, 0)),
        ("{\"entities\": [\n[\"secret\"]]}".into(), unexpected(2, 0)),
        (field("precision"), unexpected(2, 17)),
        (field("scale"), unexpected(2, 13)),
        (relation("null"), unexpected(2, 33)),
        (relation("12"), unexpected(2, 31)),
        // Ni un nom comme un objet dont il est la clé, ni dans une autre casse.
        (
            "{\"entities\": [{\n\"generatorType\": {\"NONE\": null}}]}".into(),
            unexpected(2, 17),
        ),
        (
            "{\"entities\": [{\n\"generatorType\": \"identity\"}]}".into(),
            unexpected(2, 27),
        ),
    ] {
        let refused = load(text.as_bytes()).unwrap_err();
        assert_eq!(refused, expected, "{text}");
        assert!(!refused.to_string().contains("secret"), "{refused}");
    }
}

/// Un nom bien formé situe l'erreur ; un nom refusé pour sa forme n'est pas repris.
#[test]
fn every_declaration_is_checked_before_the_registry() {
    let text = r#"{"entities": [
        {"name": "", "table": "secret", "fields": [{"fieldName": "", "columnName": "", "type": "uuid"}]},
        {"name": "Customer", "table": "customer", "fields": [
            {"fieldName": "id", "columnName": "id", "type": "uuid", "id": true},
            {"fieldName": "birthday", "columnName": "birthday", "type": "date"},
            {"fieldName": "name", "columnName": "na\u0000me", "type": "text"},
            {"fieldName": "label", "columnName": "label", "type": "text"},
            {"fieldName": "label", "columnName": "title", "type": "text"}
        ], "manyToOne": [
            {"fieldName": "label", "targetEntity": "Unknown",
             "joinColumn": {"name": "label_id", "referencedColumnName": "id"}},
            {"fieldName": "sponsor", "targetEntity": "Unknown",
             "joinColumn": {"name": "sponsor_id", "referencedColumnName": "id"}}
        ], "oneToMany": [
            {"fieldName": "label", "targetEntity": "Unknown", "mappedBy": "customer"},
            {"fieldName": "orders", "targetEntity": "Unknown", "mappedBy": "\n"}
        ]},
        {"name": "SalesOrder", "table": "a.b.c", "fields": []}
    ]}"#;
    let unsupported = |field: &str, r#type| MappingException::UnsupportedType {
        entity: "Customer".into(),
        field: field.into(),
        r#type,
    };
    let duplicate = || MappingException::DuplicateFieldMapping {
        entity: "Customer".into(),
        field: "label".into(),
    };
    // Ni la clé absente, ni les entités visées inconnues : ces erreurs relèvent du registre.
    assert_eq!(
        errors(text),
        [
            MappingException::InvalidEntityName,
            unsupported("id", ValueType::Uuid),
            unsupported("birthday", ValueType::Date),
            MappingException::InvalidColumnName {
                entity: "Customer".into(),
                field: "name".into(),
            },
            duplicate(),
            duplicate(),
            duplicate(),
            MappingException::InvalidAssociationProperty {
                entity: "Customer".into(),
                field: "orders".into(),
                property: "mappedBy",
            },
            MappingException::InvalidTableName {
                entity: "SalesOrder".into(),
            },
        ]
    );
}

#[test]
fn the_size_is_bounded_before_the_json_is_parsed() {
    let mut text = customer(ID, "");
    text.push_str(&" ".repeat(MAX_CONFIG_BYTES - text.len()));
    assert_eq!(load(text.as_bytes()).unwrap().getAllMetadata().len(), 1);
    text.push(' ');
    assert_eq!(
        load(text.as_bytes()).unwrap_err(),
        MappingConfigError::TooLarge
    );
    // Une source sans fin n'est pas lue au-delà de la limite.
    assert_eq!(
        load(std::io::repeat(b' ')).unwrap_err(),
        MappingConfigError::TooLarge
    );
}

#[test]
fn the_number_of_entities_is_bounded() {
    let entities = |count| {
        let items = list(count, |n| {
            format!(r#"{{"name": "E{n}", "table": "e{n}", "fields": [{ID}]}}"#)
        });
        load(format!(r#"{{"entities": [{items}]}}"#).as_bytes())
    };
    let registry = entities(MAX_ENTITIES).unwrap();
    assert_eq!(registry.getAllMetadata().len(), MAX_ENTITIES);
    assert_eq!(
        entities(MAX_ENTITIES + 1).unwrap_err(),
        MappingConfigError::TooManyEntities
    );
}

/// Les champs et les relations des deux côtés comptent ensemble.
#[test]
fn the_number_of_properties_of_an_entity_is_bounded() {
    let entity = |fields: usize, ones: usize, manys: usize| {
        let fields = list(fields - 1, |n| {
            format!(r#"{{"fieldName": "f{n}", "columnName": "f{n}", "type": "text"}}"#)
        });
        let ones = list(ones, |n| {
            format!(
                r#"{{"fieldName": "one{n}", "targetEntity": "Node", "joinColumn":
                {{"name": "one{n}_id", "referencedColumnName": "id"}}}}"#
            )
        });
        let manys = list(manys, |n| {
            format!(r#"{{"fieldName": "many{n}", "targetEntity": "Node", "mappedBy": "one{n}"}}"#)
        });
        load(
            format!(
                r#"{{"entities": [{{"name": "First", "table": "first", "fields": [{ID}]}},
                {{"name": "Node", "table": "node", "fields": [{ID}, {fields}],
                "manyToOne": [{ones}], "oneToMany": [{manys}]}}]}}"#
            )
            .as_bytes(),
        )
    };
    let (ones, manys) = (400, 300);
    let fields = MAX_PROPERTIES - ones - manys;
    let registry = entity(fields, ones, manys).unwrap();
    let node = registry.getMetadataFor("Node").unwrap();
    assert_eq!(
        node.getFieldNames().len() + node.getAssociationNames().len(),
        MAX_PROPERTIES
    );
    for refused in [
        entity(fields + 1, ones, manys),
        entity(fields, ones + 1, manys),
        entity(fields, ones, manys + 1),
    ] {
        assert_eq!(
            refused.unwrap_err(),
            MappingConfigError::TooManyProperties { position: 2 }
        );
    }
}

#[test]
fn the_number_of_declaration_errors_is_bounded() {
    let nameless = r#"{"fieldName": "", "columnName": "name", "type": "text"}"#;
    let fields = list(MAX_ERRORS + 1, |_| nameless.to_owned());
    let Err(MappingConfigError::Refused(refused)) = load(customer(&fields, "").as_bytes()) else {
        panic!("mapping refusé attendu");
    };
    assert_eq!(refused.total(), MAX_ERRORS + 1);
    assert_eq!(refused.errors().len(), MAX_ERRORS);
}

#[test]
fn an_unreadable_source_is_an_error() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(ErrorKind::PermissionDenied.into())
        }
    }
    assert_eq!(
        load(Broken).unwrap_err(),
        MappingConfigError::Unreadable(ErrorKind::PermissionDenied)
    );
}
