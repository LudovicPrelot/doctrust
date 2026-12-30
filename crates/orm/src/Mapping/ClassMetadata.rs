//! Miroir de `src/Mapping/ClassMetadata.php` (doctrine/orm @ 243f25157055d553da52d7c4bbe73c4623dadc61).
//!
//! Statut `ported` dans `contracts/compat/php/file-map.json`, pour la table, les champs et
//! la clé d'une entité (docs/moteur-rust.md § R4.1) : `mapField`, `getFieldMapping`,
//! `hasField`, `getFieldNames`, `getColumnName`, `getColumnNames`, `getFieldForColumn`,
//! `getTypeOfField`, `isNullable`, `getName`, `getTableName`, `getSchemaName`,
//! `validateIdentifier`, `isIdentifier`, `getSingleIdentifierFieldName`,
//! `getSingleIdentifierColumnName`, `setIdGeneratorType` et `usesIdGenerator`.
//!
//! Écarts assumés :
//! - la table se donne à la construction et chaque champ donne sa colonne : aucune
//!   stratégie de nommage ne les déduit ;
//! - un nom mal formé et un type hors de la matrice des valeurs sont refusés dès la
//!   déclaration, et un refus laisse la métadonnée inchangée ;
//! - deux colonnes qui ne diffèrent que par la casse ASCII sont en double : SQLite les
//!   confond ;
//! - un champ déclaré deux fois avec la même colonne est signalé comme champ en double,
//!   là où Doctrine signale la colonne ;
//! - `getColumnName` refuse un champ inconnu, là où Doctrine rend le nom du champ ;
//! - les accents graves autour d'un nom, qui demandent son échappement chez Doctrine, sont
//!   retirés, car le SQL généré échappe tous les noms ; ceux du schéma le sont aussi,
//!   alors que Doctrine les garde ;
//! - la clé est un seul champ, non nul, de type `Integer`, `Text` ou `Bytes`, donné par
//!   l'application ou généré par la base : une séquence et un générateur propre à
//!   l'application ne se déclarent pas ;
//! - la clé n'est jamais écrite par une mise à jour, là où Doctrine réécrit une clé donnée
//!   par l'application quand elle a changé.
//!
//! Ajouts propres au projet, en snake_case : `insertable_columns` et `updatable_columns`
//! (Doctrine écarte les autres colonnes dans `BasicEntityPersister`).

use crate::Mapping::FieldMapping::FieldMapping;
use crate::Mapping::MappingException::MappingException;
use doctrust_dbal::conversion::supports;
use doctrust_dbal::{Identifier, Platform, ValueType};

/// Chemin de la source PHP dans son paquet.
pub const SOURCE: &str = "src/Mapping/ClassMetadata.php";

/// Fichier Rust effectivement compilé pour ce module (contrôle de chemin et de casse).
#[doc(hidden)]
pub const MIRROR_FILE: &str = file!();

/// Chemin de module Rust de ce miroir.
#[doc(hidden)]
pub const MIRROR_MODULE: &str = module_path!();

/// Longueur maximale, en octets, d'un nom d'entité ou de champ.
pub const MAX_NAME_BYTES: usize = 255;

/// Origine de la clé primaire, d'après les constantes `GENERATOR_TYPE_*` de Doctrine. Son
/// `AUTO` se déclare [`GeneratorType::Identity`] : c'est ce qu'il choisit sur les deux
/// moteurs avec le DBAL 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GeneratorType {
    /// L'application donne la clé avant l'insertion (`GENERATOR_TYPE_NONE`).
    #[default]
    None,
    /// La base génère la clé à l'insertion (`GENERATOR_TYPE_IDENTITY`).
    Identity,
}

/// Métadonnée d'une entité : sa table et ses champs, dans l'ordre de leur déclaration.
///
/// ```
/// use doctrust_dbal::ValueType;
/// use doctrust_orm::Mapping::ClassMetadata::ClassMetadata;
/// use doctrust_orm::Mapping::FieldMapping::FieldMapping;
///
/// let mut customer = ClassMetadata::new("Customer", "customer")?;
/// customer.mapField(FieldMapping {
///     id: true,
///     ..FieldMapping::new(ValueType::Integer, "id", "id")
/// })?;
/// customer.mapField(FieldMapping::new(ValueType::Text, "name", "full_name"))?;
/// customer.validateIdentifier()?;
/// assert_eq!(customer.getColumnName("name")?.as_str(), "full_name");
///
/// let refused = customer.mapField(FieldMapping::new(ValueType::Text, "label", "full_name"));
/// assert_eq!(
///     refused.unwrap_err().to_string(),
///     "entité « Customer » : la colonne « full_name » du champ « label » est déjà celle du \
///      champ « name » (la casse n'est pas distinguée)"
/// );
/// # Ok::<(), doctrust_orm::Mapping::MappingException::MappingException>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMetadata {
    name: String,
    schema: Option<Identifier>,
    table: Identifier,
    fields: Vec<Field>,
    generator_type: GeneratorType,
}

/// Champ accepté, avec sa colonne prête pour le SQL généré.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    mapping: FieldMapping,
    column: Identifier,
}

impl ClassMetadata {
    /// Entité sans champ. `table` s'écrit `table` ou `schéma.table`, comme pour
    /// `setPrimaryTable`.
    pub fn new(name: &str, table: &str) -> Result<Self, MappingException> {
        if !is_name(name) {
            return Err(MappingException::InvalidEntityName);
        }
        let (schema, table) = match table.split_once('.') {
            Some((schema, table)) => (Some(schema), table),
            None => (None, table),
        };
        let invalid = || MappingException::InvalidTableName {
            entity: name.to_owned(),
        };
        // Doctrine garderait un second point dans le nom de la table.
        if table.contains('.') {
            return Err(invalid());
        }
        Ok(Self {
            name: name.to_owned(),
            schema: schema
                .map(|schema| sql_name(schema).ok_or_else(invalid))
                .transpose()?,
            table: sql_name(table).ok_or_else(invalid)?,
            fields: Vec::new(),
            generator_type: GeneratorType::default(),
        })
    }

    /// Ajoute un champ.
    pub fn mapField(&mut self, mut mapping: FieldMapping) -> Result<(), MappingException> {
        let entity = self.name.clone();
        if mapping.fieldName.is_empty() {
            return Err(MappingException::MissingFieldName { entity });
        }
        if !is_name(&mapping.fieldName) {
            return Err(MappingException::InvalidFieldName { entity });
        }
        let field = mapping.fieldName.clone();
        if self.hasField(&field) {
            return Err(MappingException::DuplicateFieldMapping { entity, field });
        }
        let Some(column) = sql_name(&mapping.columnName) else {
            return Err(MappingException::InvalidColumnName { entity, field });
        };
        mapping.columnName = column.as_str().to_owned();
        let same_column = |other: &&Field| {
            other
                .column
                .as_str()
                .eq_ignore_ascii_case(&mapping.columnName)
        };
        if let Some(other) = self.fields.iter().find(same_column) {
            return Err(MappingException::DuplicateColumnName {
                entity,
                column: mapping.columnName,
                field,
                other: other.mapping.fieldName.clone(),
            });
        }
        // Une métadonnée n'est liée à aucun moteur : le type doit convenir aux deux.
        let r#type = mapping.r#type;
        if ![Platform::Sqlite, Platform::Postgres]
            .into_iter()
            .all(|platform| supports(platform, r#type))
        {
            return Err(MappingException::UnsupportedType {
                entity,
                field,
                r#type,
            });
        }
        if mapping.id {
            if let Some(key) = self.key() {
                return Err(MappingException::CompositeIdentifier {
                    entity,
                    field,
                    other: key.mapping.fieldName.clone(),
                });
            }
            if !matches!(
                r#type,
                ValueType::Integer | ValueType::Text | ValueType::Bytes
            ) {
                return Err(MappingException::InvalidIdentifierType {
                    entity,
                    field,
                    r#type,
                });
            }
            if mapping.nullable {
                return Err(MappingException::NullableIdentifier { entity, field });
            }
        }
        self.fields.push(Field { mapping, column });
        Ok(())
    }

    pub fn getName(&self) -> &str {
        &self.name
    }

    pub fn getTableName(&self) -> &Identifier {
        &self.table
    }

    pub fn getSchemaName(&self) -> Option<&Identifier> {
        self.schema.as_ref()
    }

    pub fn getFieldNames(&self) -> Vec<&str> {
        self.fields
            .iter()
            .map(|field| field.mapping.fieldName.as_str())
            .collect()
    }

    /// Colonnes des champs demandés, dans leur ordre, ou de tous les champs.
    pub fn getColumnNames(
        &self,
        fieldNames: Option<&[&str]>,
    ) -> Result<Vec<&Identifier>, MappingException> {
        match fieldNames {
            None => Ok(self.fields.iter().map(|field| &field.column).collect()),
            Some(names) => names.iter().map(|name| self.getColumnName(name)).collect(),
        }
    }

    pub fn getColumnName(&self, fieldName: &str) -> Result<&Identifier, MappingException> {
        self.field(fieldName).map(|field| &field.column)
    }

    /// Champ qui porte cette colonne, casse comprise.
    pub fn getFieldForColumn(&self, columnName: &str) -> Result<&str, MappingException> {
        self.fields
            .iter()
            .find(|field| field.column.as_str() == columnName)
            .map(|field| field.mapping.fieldName.as_str())
            .ok_or_else(|| MappingException::NoFieldNameFoundForColumn {
                entity: self.name.clone(),
                column: columnName.to_owned(),
            })
    }

    pub fn getFieldMapping(&self, fieldName: &str) -> Result<&FieldMapping, MappingException> {
        self.field(fieldName).map(|field| &field.mapping)
    }

    pub fn hasField(&self, fieldName: &str) -> bool {
        self.find(fieldName).is_some()
    }

    /// Type du champ ; `None` pour un champ inconnu, comme Doctrine rend `null`.
    pub fn getTypeOfField(&self, fieldName: &str) -> Option<ValueType> {
        self.find(fieldName).map(|field| field.mapping.r#type)
    }

    pub fn isNullable(&self, fieldName: &str) -> Result<bool, MappingException> {
        self.field(fieldName).map(|field| field.mapping.nullable)
    }

    /// Fixe l'origine de la clé ; par défaut, l'application la donne.
    pub fn setIdGeneratorType(&mut self, generatorType: GeneratorType) {
        self.generator_type = generatorType;
    }

    /// Vrai si la clé n'est pas donnée par l'application.
    pub fn usesIdGenerator(&self) -> bool {
        self.generator_type != GeneratorType::None
    }

    /// Vrai si ce champ est la clé ; faux pour un champ inconnu.
    pub fn isIdentifier(&self, fieldName: &str) -> bool {
        self.find(fieldName).is_some_and(|field| field.mapping.id)
    }

    pub fn getSingleIdentifierFieldName(&self) -> Result<&str, MappingException> {
        self.identifier().map(|key| key.mapping.fieldName.as_str())
    }

    pub fn getSingleIdentifierColumnName(&self) -> Result<&Identifier, MappingException> {
        self.identifier().map(|key| &key.column)
    }

    /// Contrôle que l'entité a une clé, et que son origine lui convient. À appeler une
    /// fois l'entité entièrement déclarée.
    pub fn validateIdentifier(&self) -> Result<(), MappingException> {
        let entity = self.name.clone();
        let Some(Field { mapping: key, .. }) = self.key() else {
            return Err(MappingException::IdentifierRequired { entity });
        };
        let field = key.fieldName.clone();
        match self.generator_type {
            GeneratorType::None if key.notInsertable => {
                Err(MappingException::IdentifierNotInsertable { entity, field })
            }
            GeneratorType::Identity if key.r#type != ValueType::Integer => {
                Err(MappingException::InvalidGeneratedIdentifierType {
                    entity,
                    field,
                    r#type: key.r#type,
                })
            }
            _ => Ok(()),
        }
    }

    /// Colonnes écrites par une insertion, chacune après le nom du champ qui l'écrit ;
    /// une clé générée par la base n'en est pas. Propre au projet.
    pub fn insertable_columns(&self) -> Vec<(&str, &Identifier)> {
        let generated = self.usesIdGenerator();
        self.columns_where(|mapping| !mapping.notInsertable && !(mapping.id && generated))
    }

    /// Colonnes écrites par une mise à jour, chacune après le nom du champ qui l'écrit ;
    /// la clé n'en est jamais. Propre au projet.
    pub fn updatable_columns(&self) -> Vec<(&str, &Identifier)> {
        self.columns_where(|mapping| !mapping.notUpdatable && !mapping.id)
    }

    fn columns_where(&self, written: impl Fn(&FieldMapping) -> bool) -> Vec<(&str, &Identifier)> {
        self.fields
            .iter()
            .filter(|field| written(&field.mapping))
            .map(|field| (field.mapping.fieldName.as_str(), &field.column))
            .collect()
    }

    fn key(&self) -> Option<&Field> {
        self.fields.iter().find(|field| field.mapping.id)
    }

    fn identifier(&self) -> Result<&Field, MappingException> {
        self.key().ok_or_else(|| MappingException::NoIdDefined {
            entity: self.name.clone(),
        })
    }

    fn find(&self, name: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|field| field.mapping.fieldName == name)
    }

    fn field(&self, name: &str) -> Result<&Field, MappingException> {
        self.find(name)
            .ok_or_else(|| MappingException::MappingNotFound {
                entity: self.name.clone(),
                field: name.to_owned(),
            })
    }
}

/// Caractère refusé dans un nom : un contrôle, ou un séparateur de ligne Unicode qu'un
/// lecteur de journaux peut suivre.
pub(crate) fn is_forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Nom d'entité ou de champ accepté.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && !name.contains(is_forbidden)
}

/// Nom de table, de schéma ou de colonne accepté, sans les deux accents graves par
/// lesquels Doctrine demande l'échappement.
fn sql_name(name: &str) -> Option<Identifier> {
    let name = match name.strip_prefix('`') {
        Some(rest) => rest.strip_suffix('`')?,
        None => name,
    };
    if name.contains(|c: char| c == '`' || is_forbidden(c)) {
        return None;
    }
    Identifier::new(name).ok()
}
