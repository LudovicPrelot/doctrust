//! R4.1.a : catalogue des messages de l'ORM. Chaque cas a une clé stable
//! `orm.<domaine>.<cas>` et un gabarit d'arité vérifiée ; un cas de mapping porte le nom
//! du constructeur de `MappingException` quand Doctrine en a un. Un nom repris dans un
//! message ne peut pas y ajouter de ligne.

use doctrust_dbal::message::placeholders;
use doctrust_dbal::ValueType;
use doctrust_orm::ErrorMessage;
use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
use doctrust_orm::Mapping::MappingException::MappingException;
use std::collections::HashSet;
use std::path::Path;

/// Chaque erreur de mapping et son texte exact.
fn catalogue() -> Vec<(MappingException, &'static str)> {
    let entity = || "Customer".to_owned();
    vec![
        (
            MappingException::InvalidEntityName,
            "nom d'entité invalide : vide, de plus de 255 octets ou avec un caractère de contrôle",
        ),
        (
            MappingException::InvalidTableName { entity: entity() },
            "entité « Customer » : nom de table invalide, attendu « table » ou « schéma.table » \
             (chaque nom : 1 à 63 octets, sans caractère de contrôle ni accent grave)",
        ),
        (
            MappingException::MissingFieldName { entity: entity() },
            "entité « Customer » : un champ est déclaré sans nom",
        ),
        (
            MappingException::InvalidFieldName { entity: entity() },
            "entité « Customer » : nom de champ invalide : de plus de 255 octets ou avec un \
             caractère de contrôle",
        ),
        (
            MappingException::InvalidColumnName {
                entity: entity(),
                field: "name".into(),
            },
            "entité « Customer », champ « name » : nom de colonne invalide (attendu : 1 à 63 \
             octets, sans caractère de contrôle ni accent grave)",
        ),
        (
            MappingException::DuplicateFieldMapping {
                entity: entity(),
                field: "name".into(),
            },
            "entité « Customer » : champ « name » déclaré deux fois",
        ),
        (
            MappingException::DuplicateColumnName {
                entity: entity(),
                column: "Name".into(),
                field: "label".into(),
                other: "name".into(),
            },
            "entité « Customer » : la colonne « Name » du champ « label » est déjà celle du \
             champ « name » (la casse n'est pas distinguée)",
        ),
        (
            MappingException::UnsupportedType {
                entity: entity(),
                field: "created_at".into(),
                r#type: ValueType::Date,
            },
            "entité « Customer », champ « created_at » : type Date non pris en charge",
        ),
        (
            MappingException::MappingNotFound {
                entity: entity(),
                field: "foo".into(),
            },
            "entité « Customer » : champ « foo » inconnu",
        ),
        (
            MappingException::NoFieldNameFoundForColumn {
                entity: entity(),
                column: "foo".into(),
            },
            "entité « Customer » : aucun champ pour la colonne « foo »",
        ),
    ]
}

#[test]
fn every_message_is_used_and_reads_as_expected() {
    let mut used = HashSet::new();
    for (exception, expected) in catalogue() {
        assert_eq!(exception.to_string(), expected);
        used.insert(exception.message());
    }
    let declared: HashSet<ErrorMessage> = ErrorMessage::ALL.iter().copied().collect();
    assert_eq!(used, declared);
}

#[test]
fn keys_are_unique_namespaced_and_of_declared_arity() {
    let mut seen = HashSet::new();
    for message in ErrorMessage::ALL {
        let key = message.key();
        let parts: Vec<&str> = key.split('.').collect();
        assert!(
            parts.len() == 3
                && parts[0] == "orm"
                && parts[1..].iter().all(|part| {
                    !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                }),
            "clé hors format orm.<domaine>.<cas> : {key}"
        );
        assert!(seen.insert(key), "clé en double : {key}");
        assert_eq!(placeholders(message.template()), message.arity(), "{key}");
    }
}

/// La façade (K1.3) passe de la clé à l'exception Doctrine : le cas est le nom du
/// constructeur en snake_case, sauf pour les refus propres au projet.
#[test]
fn a_mapping_key_names_its_doctrine_constructor() {
    const OWN: [&str; 5] = [
        "invalid_column_name",
        "invalid_entity_name",
        "invalid_field_name",
        "invalid_table_name",
        "unsupported_type",
    ];
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/compat/php/surface.json");
    let surface = std::fs::read_to_string(&path).expect("surface.json");
    let class = r#""name": "Doctrine\\ORM\\Mapping\\MappingException","#;
    let at = surface.find(class).expect("MappingException");
    // Une méthode porte sa visibilité juste après son nom ; un paramètre, son type.
    let class: String = surface[at..]
        .split(r#""package": "#)
        .next()
        .unwrap()
        .split_whitespace()
        .collect();

    for message in ErrorMessage::ALL {
        let Some(case) = message.key().strip_prefix("orm.mapping.") else {
            continue;
        };
        let mut upper = false;
        let constructor: String = case
            .chars()
            .filter_map(|c| match c {
                '_' => {
                    upper = true;
                    None
                }
                c if std::mem::take(&mut upper) => Some(c.to_ascii_uppercase()),
                c => Some(c),
            })
            .collect();
        assert_eq!(
            class.contains(&format!(r#""name":"{constructor}","visibility""#)),
            !OWN.contains(&case),
            "{}",
            message.key()
        );
    }
}

/// Un nom demandé vient de l'appelant et n'a pas été validé, à la différence d'un nom
/// déclaré : il reste exact dans l'erreur, borné et sur une ligne dans son message.
#[test]
fn a_requested_name_cannot_forge_a_line_in_a_message() {
    let customer = ClassMetadata::new("Customer", "customer").unwrap();
    let forged = format!(
        "x »\n2026-12-29 ERREUR\u{1b}[31m\u{85}\u{2028}\u{2029}{}",
        "y".repeat(10_000)
    );
    for error in [
        customer.getFieldMapping(&forged).unwrap_err(),
        customer.getFieldForColumn(&forged).unwrap_err(),
    ] {
        let shown = error.to_string();
        assert!(
            shown.contains("x »\u{fffd}2026-12-29 ERREUR\u{fffd}[31m\u{fffd}\u{fffd}\u{fffd}y"),
            "{shown:?}"
        );
        assert!(shown.chars().count() < 350, "{}", shown.chars().count());
    }
    assert_eq!(
        customer.getFieldMapping(&forged),
        Err(MappingException::MappingNotFound {
            entity: "Customer".into(),
            field: forged
        })
    );
}
