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
    MappingMissingFieldName => ("orm.mapping.missing_field_name", "entité « %s » : un champ ou une relation est déclaré sans nom", 1),
    MappingInvalidFieldName => ("orm.mapping.invalid_field_name", "entité « %s » : nom de champ ou de relation invalide : de plus de 255 octets ou avec un caractère de contrôle", 1),
    MappingInvalidColumnName => ("orm.mapping.invalid_column_name", "entité « %s » : nom de colonne invalide pour « %s » (attendu : 1 à 63 octets, sans caractère de contrôle ni accent grave)", 2),
    MappingDuplicateFieldMapping => ("orm.mapping.duplicate_field_mapping", "entité « %s » : le nom « %s » est déjà pris par un champ ou une relation", 2),
    MappingDuplicateColumnName => ("orm.mapping.duplicate_column_name", "entité « %s » : la colonne « %s » de « %s » est déjà celle de « %s » (la casse n'est pas distinguée)", 4),
    MappingUnsupportedType => ("orm.mapping.unsupported_type", "entité « %s », champ « %s » : type %s non pris en charge", 3),
    MappingIdentifierRequired => ("orm.mapping.identifier_required", "entité « %s » : clé primaire manquante, déclarer un champ comme clé", 1),
    MappingCompositeIdentifier => ("orm.mapping.composite_identifier", "entité « %s » : seconde clé « %s » refusée, la clé est déjà « %s » (clé composite non prise en charge)", 3),
    MappingNullableIdentifier => ("orm.mapping.nullable_identifier", "entité « %s » : la clé « %s » ne peut pas accepter NULL", 2),
    MappingInvalidIdentifierType => ("orm.mapping.invalid_identifier_type", "entité « %s » : clé « %s » de type %s refusée, attendu Integer, Text ou Bytes", 3),
    MappingInvalidGeneratedIdentifierType => ("orm.mapping.invalid_generated_identifier_type", "entité « %s » : clé « %s » de type %s refusée, une clé générée par la base est de type Integer", 3),
    MappingIdentifierNotInsertable => ("orm.mapping.identifier_not_insertable", "entité « %s » : la clé « %s » est exclue des insertions alors que l'application la donne", 2),
    MappingInvalidAssociationProperty => ("orm.mapping.invalid_association_property", "entité « %s », relation « %s » : %s invalide (attendu : 1 à 255 octets sans caractère de contrôle ; pour une colonne, 1 à 63 octets sans accent grave)", 3),
    MappingDuplicateOrderBy => ("orm.mapping.duplicate_order_by", "entité « %s », relation « %s » : orderBy nomme plusieurs fois « %s »", 3),
    MappingColumnWrittenTwice => ("orm.mapping.column_written_twice", "entité « %s » : la colonne « %s » est écrite par le champ « %s » et par la relation « %s » (la casse n'est pas distinguée) ; seul un champ en lecture seule, autre que la clé, peut la partager", 4),
    MappingDuplicateEntity => ("orm.mapping.duplicate_entity", "entité « %s » : déclarée plusieurs fois", 1),
    MappingInvalidTargetEntityClass => ("orm.mapping.invalid_target_entity_class", "entité « %s », relation « %s » : l'entité visée « %s » n'est pas déclarée", 3),
    MappingInvalidReferencedColumn => ("orm.mapping.invalid_referenced_column", "entité « %s », relation « %s » : referencedColumnName doit désigner la colonne de clé « %s » de « %s », et non « %s » (la casse est distinguée)", 5),
    MappingInvalidMappedBy => ("orm.mapping.invalid_mapped_by", "entité « %s », relation « %s » : mappedBy vaut « %s », qui n'est pas une relation ManyToOne de « %s » vers « %s » dont inversedBy est absent ou vaut « %s »", 6),
    MappingInvalidInversedBy => ("orm.mapping.invalid_inversed_by", "entité « %s », relation « %s » : inversedBy vaut « %s », qui n'est pas une relation OneToMany de « %s » vers « %s » dont mappedBy vaut « %s »", 6),
    MappingInvalidOrderBy => ("orm.mapping.invalid_order_by", "entité « %s », relation « %s » : orderBy ne peut pas désigner « %s », qui n'est ni un champ ni une relation ManyToOne de « %s »", 4),
    MappingRefused => ("orm.mapping.refused", "mapping refusé, erreurs : %s, affichées : %s", 2),
    MappingClassIsNotAValidEntityOrMappedSuperClass => ("orm.mapping.class_is_not_a_valid_entity_or_mapped_super_class", "entité « %s » : absente du registre", 1),
    MappingNoIdDefined => ("orm.mapping.no_id_defined", "entité « %s » : aucune clé primaire déclarée", 1),
    MappingNotFound => ("orm.mapping.mapping_not_found", "entité « %s » : « %s » est inconnu ou n'est pas de la nature demandée (champ ou relation)", 2),
    MappingNoFieldNameFoundForColumn => ("orm.mapping.no_field_name_found_for_column", "entité « %s » : aucun champ ni relation pour la colonne « %s »", 2),
    MappingNoSingleAssociationJoinColumnFound => ("orm.mapping.no_single_association_join_column_found", "entité « %s » : « %s » n'est pas une relation qui porte une colonne", 2),
    // Configuration JSON du mapping.
    ConfigUnreadable => ("orm.config.unreadable", "configuration du mapping illisible : %s", 1),
    ConfigTooLarge => ("orm.config.too_large", "configuration du mapping refusée : plus de %s octets", 1),
    ConfigMalformed => ("orm.config.malformed", "configuration du mapping, ligne %s, colonne %s : JSON mal formé", 2),
    ConfigUnexpected => ("orm.config.unexpected", "configuration du mapping, ligne %s, colonne %s : clé JSON inconnue, en double ou manquante, ou valeur d'une forme inattendue", 2),
    ConfigTooManyEntities => ("orm.config.too_many_entities", "configuration du mapping refusée : plus de %s entités", 1),
    ConfigTooManyProperties => ("orm.config.too_many_properties", "configuration du mapping refusée : l'entité n° %s a plus de %s champs et relations", 2),
    // Valeur donnée comme clé d'une entité.
    KeyNull => ("orm.key.null", "entité « %s » : clé nulle refusée", 1),
    KeyTypeMismatch => ("orm.key.type_mismatch", "entité « %s » : clé de type %s refusée, attendu %s", 3),
}
