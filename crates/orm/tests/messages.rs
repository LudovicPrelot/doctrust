//! R4.1 : catalogue des messages de l'ORM. Chaque cas a une clé stable
//! `orm.<domaine>.<cas>` et un gabarit d'arité vérifiée ; un cas de mapping porte le nom
//! du constructeur de `MappingException` quand Doctrine en a un. Un nom repris dans un
//! message ne peut pas y ajouter de ligne.

use doctrust_dbal::message::placeholders;
use doctrust_dbal::ValueType;
use doctrust_orm::mapping_config::MappingConfigError;
use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
use doctrust_orm::Mapping::ClassMetadataFactory::ClassMetadataFactory;
use doctrust_orm::Mapping::MappingException::MappingException;
use doctrust_orm::{EntityKeyError, ErrorMessage};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

/// Chaque refus d'une valeur de clé et son texte exact.
fn key_catalogue() -> Vec<(EntityKeyError, &'static str)> {
    let entity = || "Customer".to_owned();
    vec![
        (
            EntityKeyError::Null { entity: entity() },
            "entité « Customer » : clé nulle refusée",
        ),
        (
            EntityKeyError::TypeMismatch {
                entity: entity(),
                expected: ValueType::Integer,
                found: ValueType::Text,
            },
            "entité « Customer » : clé de type Text refusée, attendu Integer",
        ),
    ]
}

/// Chaque refus propre à une configuration et son texte exact.
fn config_catalogue() -> Vec<(MappingConfigError, &'static str)> {
    let (line, column) = (3, 14);
    vec![
        (
            MappingConfigError::Unreadable(ErrorKind::PermissionDenied),
            "configuration du mapping illisible : PermissionDenied",
        ),
        (
            MappingConfigError::TooLarge,
            "configuration du mapping refusée : plus de 4194304 octets",
        ),
        (
            MappingConfigError::Malformed { line, column },
            "configuration du mapping, ligne 3, colonne 14 : JSON mal formé",
        ),
        (
            MappingConfigError::Unexpected { line, column },
            "configuration du mapping, ligne 3, colonne 14 : clé JSON inconnue, en double ou \
             manquante, ou valeur d'une forme inattendue",
        ),
        (
            MappingConfigError::TooManyEntities,
            "configuration du mapping refusée : plus de 1000 entités",
        ),
        (
            MappingConfigError::TooManyProperties { position: 2 },
            "configuration du mapping refusée : l'entité n° 2 a plus de 1600 champs et relations",
        ),
    ]
}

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
            "entité « Customer » : un champ ou une relation est déclaré sans nom",
        ),
        (
            MappingException::InvalidFieldName { entity: entity() },
            "entité « Customer » : nom de champ ou de relation invalide : de plus de 255 octets \
             ou avec un caractère de contrôle",
        ),
        (
            MappingException::InvalidColumnName {
                entity: entity(),
                field: "name".into(),
            },
            "entité « Customer » : nom de colonne invalide pour « name » (attendu : 1 à 63 \
             octets, sans caractère de contrôle ni accent grave)",
        ),
        (
            MappingException::DuplicateFieldMapping {
                entity: entity(),
                field: "name".into(),
            },
            "entité « Customer » : le nom « name » est déjà pris par un champ ou une relation",
        ),
        (
            MappingException::DuplicateColumnName {
                entity: entity(),
                column: "Name".into(),
                field: "label".into(),
                other: "name".into(),
            },
            "entité « Customer » : la colonne « Name » de « label » est déjà celle de « name » \
             (la casse n'est pas distinguée)",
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
            MappingException::IdentifierRequired { entity: entity() },
            "entité « Customer » : clé primaire manquante, déclarer un champ comme clé",
        ),
        (
            MappingException::CompositeIdentifier {
                entity: entity(),
                field: "tenant".into(),
                other: "id".into(),
            },
            "entité « Customer » : seconde clé « tenant » refusée, la clé est déjà « id » \
             (clé composite non prise en charge)",
        ),
        (
            MappingException::NullableIdentifier {
                entity: entity(),
                field: "id".into(),
            },
            "entité « Customer » : la clé « id » ne peut pas accepter NULL",
        ),
        (
            MappingException::InvalidIdentifierType {
                entity: entity(),
                field: "id".into(),
                r#type: ValueType::Float,
            },
            "entité « Customer » : clé « id » de type Float refusée, attendu Integer, Text ou \
             Bytes",
        ),
        (
            MappingException::InvalidGeneratedIdentifierType {
                entity: entity(),
                field: "id".into(),
                r#type: ValueType::Text,
            },
            "entité « Customer » : clé « id » de type Text refusée, une clé générée par la base \
             est de type Integer",
        ),
        (
            MappingException::IdentifierNotInsertable {
                entity: entity(),
                field: "id".into(),
            },
            "entité « Customer » : la clé « id » est exclue des insertions alors que \
             l'application la donne",
        ),
        (
            MappingException::InvalidAssociationProperty {
                entity: entity(),
                field: "orders".into(),
                property: "mappedBy",
            },
            "entité « Customer », relation « orders » : mappedBy invalide (attendu : 1 à 255 \
             octets sans caractère de contrôle ; pour une colonne, 1 à 63 octets sans accent \
             grave)",
        ),
        (
            MappingException::ColumnWrittenTwice {
                entity: entity(),
                column: "country_id".into(),
                field: "countryId".into(),
                association: "country".into(),
            },
            "entité « Customer » : la colonne « country_id » est écrite par le champ \
             « countryId » et par la relation « country » (la casse n'est pas distinguée) ; seul \
             un champ en lecture seule, autre que la clé, peut la partager",
        ),
        (
            MappingException::NoSingleAssociationJoinColumnFound {
                entity: entity(),
                field: "orders".into(),
            },
            "entité « Customer » : « orders » n'est pas une relation qui porte une colonne",
        ),
        (
            MappingException::DuplicateEntity { entity: entity() },
            "entité « Customer » : déclarée plusieurs fois",
        ),
        (
            MappingException::InvalidTargetEntityClass {
                entity: entity(),
                field: "country".into(),
                target: "Country".into(),
            },
            "entité « Customer », relation « country » : l'entité visée « Country » n'est pas \
             déclarée",
        ),
        (
            MappingException::InvalidReferencedColumn {
                entity: entity(),
                field: "country".into(),
                column: "ID".into(),
                target: "Country".into(),
                key: "id".into(),
            },
            "entité « Customer », relation « country » : referencedColumnName doit désigner la \
             colonne de clé « id » de « Country », et non « ID » (la casse est distinguée)",
        ),
        (
            MappingException::InvalidMappedBy {
                entity: entity(),
                field: "orders".into(),
                target: "SalesOrder".into(),
                mappedBy: "buyer".into(),
            },
            "entité « Customer », relation « orders » : mappedBy vaut « buyer », qui n'est pas une \
             relation ManyToOne de « SalesOrder » vers « Customer » dont inversedBy est absent ou \
             vaut « orders »",
        ),
        (
            MappingException::InvalidInversedBy {
                entity: entity(),
                field: "country".into(),
                target: "Country".into(),
                inversedBy: "people".into(),
            },
            "entité « Customer », relation « country » : inversedBy vaut « people », qui n'est pas \
             une relation OneToMany de « Country » vers « Customer » dont mappedBy vaut \
             « country »",
        ),
        (
            MappingException::InvalidOrderBy {
                entity: entity(),
                field: "orders".into(),
                target: "SalesOrder".into(),
                sort: "lines".into(),
            },
            "entité « Customer », relation « orders » : orderBy ne peut pas désigner « lines », \
             qui n'est ni un champ ni une relation ManyToOne de « SalesOrder »",
        ),
        (
            MappingException::DuplicateOrderBy {
                entity: entity(),
                field: "orders".into(),
                sort: "id".into(),
            },
            "entité « Customer », relation « orders » : orderBy nomme plusieurs fois « id »",
        ),
        (
            MappingException::ClassIsNotAValidEntityOrMappedSuperClass { entity: entity() },
            "entité « Customer » : absente du registre",
        ),
        (
            MappingException::NoIdDefined { entity: entity() },
            "entité « Customer » : aucune clé primaire déclarée",
        ),
        (
            MappingException::MappingNotFound {
                entity: entity(),
                field: "foo".into(),
            },
            "entité « Customer » : « foo » est inconnu ou n'est pas de la nature demandée (champ \
             ou relation)",
        ),
        (
            MappingException::NoFieldNameFoundForColumn {
                entity: entity(),
                column: "foo".into(),
            },
            "entité « Customer » : aucun champ ni relation pour la colonne « foo »",
        ),
    ]
}

#[test]
fn every_message_is_used_and_reads_as_expected() {
    let mut used = HashSet::new();
    for (exception, expected) in catalogue() {
        assert_eq!(exception.to_string(), expected);
        used.insert(exception.message());
        // Une erreur de clé qui vient du mapping en garde le message.
        let wrapped = EntityKeyError::from(exception.clone());
        assert_eq!(wrapped.to_string(), expected);
        assert_eq!(wrapped.message(), exception.message());
    }
    for (error, expected) in key_catalogue() {
        assert_eq!(error.to_string(), expected);
        used.insert(error.message());
    }
    let without_key = ClassMetadata::new("Customer", "customer").unwrap();
    let refused = ClassMetadataFactory::new(vec![without_key]).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "mapping refusé, erreurs : 1, affichées : 1\n\
         - entité « Customer » : clé primaire manquante, déclarer un champ comme clé"
    );
    used.insert(refused.message());
    // Un mapping refusé garde son message quand il vient d'une configuration.
    let wrapped = MappingConfigError::from(refused.clone());
    assert_eq!(wrapped.to_string(), refused.to_string());
    assert_eq!(wrapped.message(), refused.message());
    for (error, expected) in config_catalogue() {
        assert_eq!(error.to_string(), expected);
        used.insert(error.message());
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
    const OWN: [&str; 19] = [
        "column_written_twice",
        "composite_identifier",
        "duplicate_entity",
        "duplicate_order_by",
        "identifier_not_insertable",
        "invalid_association_property",
        "invalid_column_name",
        "invalid_entity_name",
        "invalid_field_name",
        "invalid_generated_identifier_type",
        "invalid_identifier_type",
        "invalid_inversed_by",
        "invalid_mapped_by",
        "invalid_order_by",
        "invalid_referenced_column",
        "invalid_table_name",
        "nullable_identifier",
        "refused",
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
    let registry = ClassMetadataFactory::new(vec![]).unwrap();
    let forged = format!(
        "x »\n2026-12-29 ERREUR\u{1b}[31m\u{85}\u{2028}\u{2029}{}",
        "y".repeat(10_000)
    );
    for error in [
        customer.getFieldMapping(&forged).unwrap_err(),
        customer.getFieldForColumn(&forged).unwrap_err(),
        customer
            .getSingleAssociationJoinColumnName(&forged)
            .unwrap_err(),
        registry.getMetadataFor(&forged).unwrap_err(),
    ] {
        let shown = error.to_string();
        assert!(
            shown.contains("x »\u{fffd}2026-12-29 ERREUR\u{fffd}[31m\u{fffd}\u{fffd}\u{fffd}y"),
            "{shown:?}"
        );
        assert!(shown.chars().count() < 400, "{}", shown.chars().count());
    }
    assert_eq!(
        customer.getFieldMapping(&forged),
        Err(MappingException::MappingNotFound {
            entity: "Customer".into(),
            field: forged
        })
    );
}
