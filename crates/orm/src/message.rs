//! Catalogue des messages d'erreur de l'ORM (docs/moteur-rust.md § R4.1). Fichier propre
//! au projet, déclaré dans `project_files` de `contracts/compat/php/file-map.json`.
//!
//! Il partage la macro et les règles du catalogue du DBAL (`doctrust_dbal::message`) :
//! une clé stable `orm.<domaine>.<cas>`, un gabarit en français et son arité. Le cas
//! d'une clé `orm.mapping.*` est le nom du constructeur de `MappingException` chez
//! Doctrine, en snake_case, quand il existe : la façade PHP (K1.3) passe ainsi de la clé
//! à l'exception.

doctrust_dbal::catalogue! {
    MappingInvalidEntityName => ("orm.mapping.invalid_entity_name", "nom d'entité invalide : vide, de plus de 255 octets ou avec un caractère de contrôle", 0),
    MappingInvalidTableName => ("orm.mapping.invalid_table_name", "entité « %s » : nom de table invalide, attendu « table » ou « schéma.table » (chaque nom : 1 à 63 octets, sans caractère de contrôle ni accent grave)", 1),
    MappingMissingFieldName => ("orm.mapping.missing_field_name", "entité « %s » : un champ est déclaré sans nom", 1),
    MappingInvalidFieldName => ("orm.mapping.invalid_field_name", "entité « %s » : nom de champ invalide : de plus de 255 octets ou avec un caractère de contrôle", 1),
    MappingInvalidColumnName => ("orm.mapping.invalid_column_name", "entité « %s », champ « %s » : nom de colonne invalide (attendu : 1 à 63 octets, sans caractère de contrôle ni accent grave)", 2),
    MappingDuplicateFieldMapping => ("orm.mapping.duplicate_field_mapping", "entité « %s » : champ « %s » déclaré deux fois", 2),
    MappingDuplicateColumnName => ("orm.mapping.duplicate_column_name", "entité « %s » : la colonne « %s » du champ « %s » est déjà celle du champ « %s » (la casse n'est pas distinguée)", 4),
    MappingUnsupportedType => ("orm.mapping.unsupported_type", "entité « %s », champ « %s » : type %s non pris en charge", 3),
    MappingNotFound => ("orm.mapping.mapping_not_found", "entité « %s » : champ « %s » inconnu", 2),
    MappingNoFieldNameFoundForColumn => ("orm.mapping.no_field_name_found_for_column", "entité « %s » : aucun champ pour la colonne « %s »", 2),
}
