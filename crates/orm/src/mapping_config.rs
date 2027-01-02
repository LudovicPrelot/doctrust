//! Configuration JSON du mapping (docs/moteur-rust.md § R4.1). Fichier propre au projet,
//! déclaré dans `project_files` de `contracts/compat/php/file-map.json` : Doctrine lit un
//! mapping dans des attributs, du XML (C7.1) ou du code PHP.
//!
//! `contracts/fixtures/mapping.schema.json` décrit la forme attendue. Les clés JSON
//! reprennent les noms de Doctrine. Une clé JSON inconnue, en double ou nulle est refusée,
//! jamais ignorée.

use crate::mapping_errors::MappingErrors;
use crate::message::ErrorMessage;
use crate::Mapping::ClassMetadata::{ClassMetadata, GeneratorType};
use crate::Mapping::ClassMetadataFactory::ClassMetadataFactory;
use crate::Mapping::FieldMapping::FieldMapping;
use crate::Mapping::JoinColumnMapping::JoinColumnMapping;
use crate::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use crate::Mapping::MappingException::MappingException;
use crate::Mapping::OneToManyAssociationMapping::{OneToManyAssociationMapping, SortDirection};
use doctrust_dbal::ValueType;
use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::error::Category;
use std::fmt;
use std::io::{ErrorKind, Read};
use std::marker::PhantomData;

/// Taille maximale d'une configuration, en octets.
pub const MAX_CONFIG_BYTES: usize = 4 * 1024 * 1024;

/// Nombre maximal d'entités d'une configuration.
pub const MAX_ENTITIES: usize = 1_000;

/// Nombre maximal de champs et de relations d'une entité : une table PostgreSQL n'a pas plus
/// de colonnes.
pub const MAX_PROPERTIES: usize = 1_600;

/// Charge le registre depuis une configuration JSON.
///
/// Une source de plus de [`MAX_CONFIG_BYTES`] est refusée sans être lue en entier. Une forme
/// inattendue arrête la lecture. Les erreurs de déclaration de toutes les entités sont
/// ensuite rendues ensemble ; sans elles, le registre contrôle les clés primaires et les
/// relations.
///
/// ```
/// use doctrust_orm::mapping_config;
///
/// let source = r#"{
///   "entities": [{
///     "name": "Customer",
///     "table": "customer",
///     "generatorType": "IDENTITY",
///     "fields": [
///       {"fieldName": "id", "columnName": "id", "type": "integer", "id": true},
///       {"fieldName": "credit", "columnName": "credit", "type": "decimal", "precision": 12, "scale": 2}
///     ]
///   }]
/// }"#;
/// let registry = mapping_config::load(source.as_bytes())?;
/// assert_eq!(registry.getMetadataFor("Customer")?.getFieldNames(), ["id", "credit"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn load(source: impl Read) -> Result<ClassMetadataFactory, MappingConfigError> {
    let mut text = Vec::new();
    source
        .take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|error| MappingConfigError::Unreadable(error.kind()))?;
    if text.len() > MAX_CONFIG_BYTES {
        return Err(MappingConfigError::TooLarge);
    }
    let Object(Config { entities }) =
        serde_json::from_slice(&text).map_err(MappingConfigError::from_serde_json)?;
    if entities.len() > MAX_ENTITIES {
        return Err(MappingConfigError::TooManyEntities);
    }
    let too_many = |Object(entity): &Object<Entity>| {
        entity.fields.len() + entity.many_to_one.len() + entity.one_to_many.len() > MAX_PROPERTIES
    };
    if let Some(index) = entities.iter().position(too_many) {
        return Err(MappingConfigError::TooManyProperties {
            position: index + 1,
        });
    }

    let mut errors = MappingErrors::new();
    let classes = entities
        .into_iter()
        .filter_map(|Object(entity)| declare(entity, &mut errors))
        .collect();
    if errors.total() > 0 {
        return Err(errors.into());
    }
    Ok(ClassMetadataFactory::new(classes)?)
}

/// Déclare une entité avec ses champs et ses relations ; chaque refus va dans `errors`. Une
/// entité dont le nom ou la table est refusé n'est pas examinée plus loin.
fn declare(entity: Entity, errors: &mut MappingErrors) -> Option<ClassMetadata> {
    let mut class = match ClassMetadata::new(&entity.name, &entity.table) {
        Ok(class) => class,
        Err(error) => {
            errors.push(error);
            return None;
        }
    };
    let mut check = |declared: Result<(), MappingException>| {
        if let Err(error) = declared {
            errors.push(error);
        }
    };
    class.setIdGeneratorType(entity.generator_type);
    for Object(CheckedField(field)) in entity.fields {
        check(class.mapField(field));
    }
    for Object(relation) in entity.many_to_one {
        check(class.mapManyToOne(relation.into()));
    }
    for Object(relation) in entity.one_to_many {
        check(class.mapOneToMany(relation.into()));
    }
    Some(class)
}

/// Configuration refusée. Son contenu n'est pas repris, hors des noms bien formés d'un
/// mapping refusé. `column` compte les octets lus de la ligne quand le défaut apparaît.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingConfigError {
    /// La source ne se lit pas.
    Unreadable(ErrorKind),
    /// Plus de [`MAX_CONFIG_BYTES`] octets.
    TooLarge,
    /// Texte qui n'est pas du JSON.
    Malformed { line: usize, column: usize },
    /// Clé JSON inconnue, en double ou manquante, ou valeur d'une forme inattendue.
    Unexpected { line: usize, column: usize },
    /// Plus de [`MAX_ENTITIES`] entités.
    TooManyEntities,
    /// Plus de [`MAX_PROPERTIES`] champs et relations dans une entité, désignée par son rang
    /// à partir de 1.
    TooManyProperties { position: usize },
    /// Configuration bien formée, mais mapping refusé.
    Refused(MappingErrors),
}

impl MappingConfigError {
    /// Cas du catalogue ; sa clé est stable.
    pub fn message(&self) -> ErrorMessage {
        match self {
            Self::Unreadable(_) => ErrorMessage::ConfigUnreadable,
            Self::TooLarge => ErrorMessage::ConfigTooLarge,
            Self::Malformed { .. } => ErrorMessage::ConfigMalformed,
            Self::Unexpected { .. } => ErrorMessage::ConfigUnexpected,
            Self::TooManyEntities => ErrorMessage::ConfigTooManyEntities,
            Self::TooManyProperties { .. } => ErrorMessage::ConfigTooManyProperties,
            Self::Refused(errors) => errors.message(),
        }
    }

    /// Seule la position est gardée : le texte de `serde_json` cite la configuration.
    fn from_serde_json(error: serde_json::Error) -> Self {
        let (line, column) = (error.line(), error.column());
        match error.classify() {
            Category::Data => Self::Unexpected { line, column },
            Category::Io | Category::Syntax | Category::Eof => Self::Malformed { line, column },
        }
    }
}

impl fmt::Display for MappingConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.message();
        match self {
            Self::Unreadable(kind) => message.write(f, &[&format_args!("{kind:?}")]),
            Self::TooLarge => message.write(f, &[&MAX_CONFIG_BYTES]),
            Self::Malformed { line, column } | Self::Unexpected { line, column } => {
                message.write(f, &[line, column])
            }
            Self::TooManyEntities => message.write(f, &[&MAX_ENTITIES]),
            Self::TooManyProperties { position } => message.write(f, &[position, &MAX_PROPERTIES]),
            Self::Refused(errors) => errors.fmt(f),
        }
    }
}

impl std::error::Error for MappingConfigError {}

impl From<MappingErrors> for MappingConfigError {
    fn from(errors: MappingErrors) -> Self {
        Self::Refused(errors)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    entities: Vec<Object<Entity>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Entity {
    name: String,
    table: String,
    #[serde(default, deserialize_with = "named")]
    generator_type: GeneratorType,
    fields: Vec<Object<CheckedField>>,
    #[serde(default)]
    many_to_one: Vec<Object<ManyToOne>>,
    #[serde(default)]
    one_to_many: Vec<Object<OneToMany>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Field {
    field_name: String,
    column_name: String,
    #[serde(deserialize_with = "named")]
    r#type: ValueType,
    #[serde(default, deserialize_with = "present")]
    precision: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    scale: Option<u8>,
    #[serde(default)]
    id: bool,
    #[serde(default)]
    nullable: bool,
    #[serde(default)]
    not_insertable: bool,
    #[serde(default)]
    not_updatable: bool,
}

/// Champ dont la précision et l'échelle vont avec un décimal, et avec lui seul.
#[derive(Deserialize)]
#[serde(try_from = "Field")]
struct CheckedField(FieldMapping);

impl TryFrom<Field> for CheckedField {
    type Error = &'static str;

    fn try_from(field: Field) -> Result<Self, Self::Error> {
        let r#type = match (field.r#type, field.precision, field.scale) {
            (ValueType::Decimal { .. }, Some(precision), Some(scale)) => {
                ValueType::Decimal { precision, scale }
            }
            (ValueType::Decimal { .. }, _, _) => return Err("precision ou scale manquante"),
            (r#type, None, None) => r#type,
            _ => return Err("precision et scale réservées à decimal"),
        };
        Ok(Self(FieldMapping {
            r#type,
            fieldName: field.field_name,
            columnName: field.column_name,
            id: field.id,
            nullable: field.nullable,
            notInsertable: field.not_insertable,
            notUpdatable: field.not_updatable,
        }))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ManyToOne {
    field_name: String,
    target_entity: String,
    join_column: Object<JoinColumn>,
    #[serde(default, deserialize_with = "present")]
    inversed_by: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct JoinColumn {
    name: String,
    referenced_column_name: String,
    #[serde(default, deserialize_with = "present")]
    nullable: Option<bool>,
}

impl From<ManyToOne> for ManyToOneAssociationMapping {
    fn from(relation: ManyToOne) -> Self {
        let Object(column) = relation.join_column;
        let default = JoinColumnMapping::new(&column.name, &column.referenced_column_name);
        Self {
            fieldName: relation.field_name,
            targetEntity: relation.target_entity,
            joinColumn: JoinColumnMapping {
                nullable: column.nullable.unwrap_or(default.nullable),
                ..default
            },
            inversedBy: relation.inversed_by,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct OneToMany {
    field_name: String,
    target_entity: String,
    mapped_by: String,
    #[serde(default)]
    order_by: Vec<Object<Sort>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Sort {
    field_name: String,
    #[serde(default = "ascending", deserialize_with = "named")]
    direction: SortDirection,
}

fn ascending() -> SortDirection {
    SortDirection::Ascending
}

impl From<OneToMany> for OneToManyAssociationMapping {
    fn from(relation: OneToMany) -> Self {
        Self {
            fieldName: relation.field_name,
            targetEntity: relation.target_entity,
            mappedBy: relation.mapped_by,
            orderBy: relation
                .order_by
                .into_iter()
                .map(|Object(sort)| (sort.field_name, sort.direction))
                .collect(),
        }
    }
}

/// Objet JSON. Un type dérivé de serde accepterait aussi la liste de ses valeurs, sans leurs
/// clés.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OnlyObject<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for OnlyObject<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("un objet JSON")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(OnlyObject(PhantomData))
    }
}

/// Valeur qu'un nom désigne dans la configuration.
trait Named: Copy + 'static {
    const NAMES: &'static [(&'static str, Self)];
}

impl Named for GeneratorType {
    const NAMES: &'static [(&'static str, Self)] =
        &[("NONE", Self::None), ("IDENTITY", Self::Identity)];
}

impl Named for SortDirection {
    const NAMES: &'static [(&'static str, Self)] =
        &[("ASC", Self::Ascending), ("DESC", Self::Descending)];
}

/// Noms de `case.schema.json` (`value_type`). La précision et l'échelle d'un décimal ont leurs
/// propres clés.
impl Named for ValueType {
    const NAMES: &'static [(&'static str, Self)] = &[
        ("boolean", Self::Boolean),
        ("integer", Self::Integer),
        ("float", Self::Float),
        ("text", Self::Text),
        ("bytes", Self::Bytes),
        (
            "decimal",
            Self::Decimal {
                precision: 0,
                scale: 0,
            },
        ),
        ("date", Self::Date),
        ("uuid", Self::Uuid),
    ];
}

/// Lit une valeur d'après son nom dans `T::NAMES`. Une énumération dérivée de serde
/// accepterait aussi un objet dont ce nom est la clé.
fn named<'de, D: Deserializer<'de>, T: Named>(deserializer: D) -> Result<T, D::Error> {
    struct OnlyName<T>(PhantomData<T>);

    impl<T: Named> Visitor<'_> for OnlyName<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("un nom de la liste")
        }

        fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<T, E> {
            let known = T::NAMES.iter().find(|(known, _)| *known == name);
            known
                .map(|(_, value)| *value)
                .ok_or_else(|| E::custom("nom inconnu"))
        }
    }

    deserializer.deserialize_str(OnlyName(PhantomData))
}

/// Une clé facultative s'omet : `null` est refusé.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}
