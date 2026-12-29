//! R4.1.a : une entité déclare sa table et ses champs. Un nom en double, un nom mal formé
//! et un type hors de la matrice des valeurs sont refusés, et un refus laisse la
//! métadonnée inchangée. Les tests portés de `ClassMetadataTest` sont reliés à leur
//! référence dans `contracts/compat/php/file-map.json`.

use doctrust_dbal::{Identifier, ValueType};
use doctrust_orm::Mapping::ClassMetadata::{ClassMetadata, MAX_NAME_BYTES};
use doctrust_orm::Mapping::FieldMapping::FieldMapping;
use doctrust_orm::Mapping::MappingException::MappingException;

fn text(field: &str, column: &str) -> FieldMapping {
    FieldMapping::new(ValueType::Text, field, column)
}

/// Entité à deux champs, dont les colonnes ne portent pas le nom du champ.
fn customer() -> ClassMetadata {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    customer
        .mapField(FieldMapping::new(ValueType::Integer, "id", "customer_id"))
        .unwrap();
    customer.mapField(text("name", "full_name")).unwrap();
    customer
}

fn names(columns: Vec<&Identifier>) -> Vec<&str> {
    columns.into_iter().map(Identifier::as_str).collect()
}

#[test]
fn an_entity_keeps_its_table_and_its_fields_in_declaration_order() {
    let mut customer = customer();
    customer
        .mapField(FieldMapping {
            nullable: true,
            ..FieldMapping::new(
                ValueType::Decimal {
                    precision: 10,
                    scale: 2,
                },
                "credit",
                "credit",
            )
        })
        .unwrap();

    assert_eq!(customer.getName(), "Customer");
    assert_eq!(customer.getTableName().as_str(), "customer");
    assert_eq!(customer.getSchemaName(), None);
    assert_eq!(customer.getFieldNames(), ["id", "name", "credit"]);
    assert_eq!(
        names(customer.getColumnNames(None).unwrap()),
        ["customer_id", "full_name", "credit"]
    );
    assert_eq!(
        customer.getColumnName("name").unwrap().as_str(),
        "full_name"
    );
    assert_eq!(customer.getFieldForColumn("full_name"), Ok("name"));
    assert_eq!(customer.getTypeOfField("id"), Some(ValueType::Integer));
    assert!(customer.hasField("credit"));

    let mapping = customer.getFieldMapping("credit").unwrap();
    assert_eq!(mapping.fieldName, "credit");
    assert_eq!(mapping.columnName, "credit");
    assert!(mapping.nullable && !mapping.notInsertable && !mapping.notUpdatable);
}

/// `setPrimaryTable` de Doctrine coupe `schéma.table` au premier point et lit les accents
/// graves de la table comme une demande d'échappement. Ici, ceux du schéma aussi.
#[test]
fn a_dotted_table_name_gives_the_schema_and_backticks_are_dropped() {
    for (declared, schema, table) in [
        ("non_reserved", None, "non_reserved"),
        ("`reserved`", None, "reserved"),
        ("custom.non_reserved", Some("custom"), "non_reserved"),
        ("custom.`reserved`", Some("custom"), "reserved"),
        ("`custom`.`reserved`", Some("custom"), "reserved"),
    ] {
        let entity = ClassMetadata::new("Entity", declared).unwrap();
        assert_eq!(
            entity.getSchemaName().map(Identifier::as_str),
            schema,
            "{declared}"
        );
        assert_eq!(entity.getTableName().as_str(), table, "{declared}");
    }
    let mut entity = customer();
    entity.mapField(text("group", "`group`")).unwrap();
    assert_eq!(entity.getColumnName("group").unwrap().as_str(), "group");
    assert_eq!(entity.getFieldMapping("group").unwrap().columnName, "group");
}

#[test]
fn a_malformed_entity_name_is_refused() {
    // La borne est écrite dans le message, et se compte en octets.
    assert_eq!(MAX_NAME_BYTES, 255);
    let longest = "é".repeat(127) + "e";
    assert!(ClassMetadata::new(&longest, "entity").is_ok());
    assert!(ClassMetadata::new(r"App\Entity\Customer", "entity").is_ok());
    for name in [
        "",
        "Cust\nomer",
        "Customer\0",
        "Cust\u{85}omer",
        "Cust\u{2028}omer",
        "Cust\u{2029}omer",
        &format!("{longest}e"),
        &"é".repeat(128),
    ] {
        assert_eq!(
            ClassMetadata::new(name, "entity"),
            Err(MappingException::InvalidEntityName),
            "{name:?}"
        );
    }
}

#[test]
fn a_malformed_table_name_is_refused_without_being_repeated() {
    let longest = "é".repeat(31) + "e";
    assert!(ClassMetadata::new("Customer", &format!("{longest}.{longest}")).is_ok());
    for table in [
        "",
        ".",
        ".customer",
        "app.",
        // Un seul point sépare le schéma de la table.
        "base.app.customer",
        "cust\u{7}omer",
        "cust\u{2028}omer",
        "cust`omer",
        "``",
        // Un accent grave ne va jamais seul ; ici, le point en séparerait deux.
        "`customer",
        "customer`",
        "`app.customer`",
        "app`.customer",
        "``customer``",
        &format!("{longest}e"),
        &format!("app.{longest}e"),
        &"é".repeat(32),
    ] {
        let refused = ClassMetadata::new("Customer", table).unwrap_err();
        assert_eq!(
            refused,
            MappingException::InvalidTableName {
                entity: "Customer".into()
            },
            "{table:?}"
        );
    }
}

#[test]
fn a_field_is_nullable_only_when_it_says_so() {
    let mut customer = customer();
    customer
        .mapField(FieldMapping {
            nullable: true,
            ..text("status", "status")
        })
        .unwrap();
    assert_eq!(customer.isNullable("status"), Ok(true));
    assert_eq!(customer.isNullable("name"), Ok(false));
}

#[test]
fn the_columns_of_given_fields_follow_the_requested_order() {
    let mut user = ClassMetadata::new("CmsUser", "cms_users").unwrap();
    user.mapField(text("status", "foo")).unwrap();
    user.mapField(text("username", "bar")).unwrap();
    user.mapField(text("name", "baz")).unwrap();
    let columns = |fields: &[&str]| names(user.getColumnNames(Some(fields)).unwrap()).join(" ");
    assert_eq!(columns(&["status", "name"]), "foo baz");
    assert_eq!(columns(&["name", "status"]), "baz foo");
    assert_eq!(columns(&[]), "");
}

#[test]
fn an_unknown_field_is_an_error_that_names_it() {
    let customer = customer();
    let unknown = MappingException::MappingNotFound {
        entity: "Customer".into(),
        field: "foo".into(),
    };
    assert_eq!(customer.getFieldMapping("foo"), Err(unknown.clone()));
    assert_eq!(customer.getColumnName("foo"), Err(unknown.clone()));
    assert_eq!(customer.isNullable("foo"), Err(unknown.clone()));
    assert_eq!(
        customer.getColumnNames(Some(&["name", "foo"])),
        Err(unknown)
    );
    assert_eq!(customer.getTypeOfField("foo"), None);
    assert!(!customer.hasField("foo"));
    // Le nom d'une colonne n'est pas celui de son champ, et inversement.
    assert!(!customer.hasField("full_name"));
    for column in ["name", "FULL_NAME"] {
        assert_eq!(
            customer.getFieldForColumn(column),
            Err(MappingException::NoFieldNameFoundForColumn {
                entity: "Customer".into(),
                column: column.into()
            })
        );
    }
}

/// Refus attendu de `mapping` ; la métadonnée reste celle d'avant l'appel.
fn refused(entity: &mut ClassMetadata, mapping: FieldMapping) -> MappingException {
    let before = entity.clone();
    let error = entity.mapField(mapping).unwrap_err();
    assert_eq!(
        *entity, before,
        "métadonnée modifiée par un refus : {error}"
    );
    error
}

#[test]
fn a_field_without_a_name_is_refused() {
    assert_eq!(
        refused(&mut customer(), text("", "status")),
        MappingException::MissingFieldName {
            entity: "Customer".into()
        }
    );
}

#[test]
fn a_malformed_field_name_is_refused_without_being_repeated() {
    let longest = "é".repeat(127) + "e";
    customer().mapField(text(&longest, "status")).unwrap();
    for field in [
        "sta\ntus",
        "status\u{85}",
        "status\u{2028}",
        &format!("{longest}e"),
        &"é".repeat(128),
    ] {
        assert_eq!(
            refused(&mut customer(), text(field, "status")),
            MappingException::InvalidFieldName {
                entity: "Customer".into()
            },
            "{field:?}"
        );
    }
}

#[test]
fn a_malformed_column_name_is_refused_without_being_repeated() {
    let longest = "é".repeat(31) + "e";
    customer().mapField(text("status", &longest)).unwrap();
    for column in [
        "",
        "``",
        "sta\0tus",
        "sta\ntus",
        "sta\u{85}tus",
        "sta\u{2028}tus",
        "sta`tus",
        "`status",
        "status`",
        &format!("{longest}e"),
        &"é".repeat(32),
    ] {
        assert_eq!(
            refused(&mut customer(), text("status", column)),
            MappingException::InvalidColumnName {
                entity: "Customer".into(),
                field: "status".into()
            },
            "{column:?}"
        );
    }
}

#[test]
fn a_field_declared_twice_is_refused() {
    for column in ["other", "full_name"] {
        assert_eq!(
            refused(&mut customer(), text("name", column)),
            MappingException::DuplicateFieldMapping {
                entity: "Customer".into(),
                field: "name".into()
            },
            "{column}"
        );
    }
    // Deux champs peuvent ne différer que par la casse : seule une colonne l'ignore.
    customer().mapField(text("Name", "other")).unwrap();
}

/// SQLite confond deux colonnes qui ne diffèrent que par la casse ; Doctrine les accepte.
#[test]
fn a_column_shared_by_two_fields_is_refused_whatever_its_case() {
    for column in ["full_name", "FULL_name", "`full_name`"] {
        assert_eq!(
            refused(&mut customer(), text("username", column)),
            MappingException::DuplicateColumnName {
                entity: "Customer".into(),
                column: column.trim_matches('`').into(),
                field: "username".into(),
                other: "name".into()
            }
        );
    }
    // Comme SQLite, seule la casse ASCII est ignorée.
    let mut entity = customer();
    entity.mapField(text("summer", "été")).unwrap();
    entity.mapField(text("winter", "Été")).unwrap();
}

#[test]
fn a_type_outside_the_value_matrix_is_refused() {
    let decimal = |precision, scale| ValueType::Decimal { precision, scale };
    for r#type in [
        ValueType::Date,
        ValueType::Uuid,
        decimal(0, 0),
        decimal(5, 6),
    ] {
        assert_eq!(
            refused(&mut customer(), FieldMapping::new(r#type, "extra", "extra")),
            MappingException::UnsupportedType {
                entity: "Customer".into(),
                field: "extra".into(),
                r#type
            }
        );
    }
    for r#type in [
        ValueType::Boolean,
        ValueType::Integer,
        ValueType::Float,
        ValueType::Text,
        ValueType::Bytes,
        decimal(18, 4),
    ] {
        customer()
            .mapField(FieldMapping::new(r#type, "extra", "extra"))
            .unwrap();
    }
}

#[test]
fn a_read_only_field_is_read_but_not_written() {
    let mut customer = customer();
    customer
        .mapField(FieldMapping {
            notInsertable: true,
            ..text("computed", "computed")
        })
        .unwrap();
    customer
        .mapField(FieldMapping {
            notUpdatable: true,
            ..text("created_by", "created_by")
        })
        .unwrap();
    assert_eq!(
        names(customer.getColumnNames(None).unwrap()),
        ["customer_id", "full_name", "computed", "created_by"]
    );
    let written = |columns: Vec<(&str, &Identifier)>| {
        let columns: Vec<String> = columns
            .into_iter()
            .map(|(field, column)| format!("{field}={}", column.as_str()))
            .collect();
        columns.join(" ")
    };
    assert_eq!(
        written(customer.insertable_columns()),
        "id=customer_id name=full_name created_by=created_by"
    );
    assert_eq!(
        written(customer.updatable_columns()),
        "id=customer_id name=full_name computed=computed"
    );
}
