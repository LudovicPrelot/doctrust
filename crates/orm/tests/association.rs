//! R4.1.c : une relation déclare l'entité qu'elle vise, puis sa colonne et sa nullité du
//! côté propriétaire, ou le champ propriétaire du côté inverse. Une colonne n'a qu'un seul
//! écrivain, et un champ et une relation ne portent jamais le même nom.

use doctrust_dbal::ValueType;
use doctrust_orm::Mapping::AssociationMapping::AssociationMapping;
use doctrust_orm::Mapping::ClassMetadata::{ClassMetadata, GeneratorType};
use doctrust_orm::Mapping::FieldMapping::FieldMapping;
use doctrust_orm::Mapping::JoinColumnMapping::JoinColumnMapping;
use doctrust_orm::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use doctrust_orm::Mapping::MappingException::MappingException;
use doctrust_orm::Mapping::OneToManyAssociationMapping::{
    OneToManyAssociationMapping, SortDirection,
};

const ENTITY: &str = "SalesOrder";

/// Commande à clé générée.
fn order() -> ClassMetadata {
    let mut order = ClassMetadata::new(ENTITY, "sales_order").unwrap();
    order
        .mapField(FieldMapping {
            id: true,
            ..FieldMapping::new(ValueType::Integer, "id", "id")
        })
        .unwrap();
    order.setIdGeneratorType(GeneratorType::Identity);
    order
}

fn to_customer(name: &str, column: &str) -> ManyToOneAssociationMapping {
    ManyToOneAssociationMapping::new(name, "Customer", JoinColumnMapping::new(column, "id"))
}

fn field(name: &str, column: &str) -> FieldMapping {
    FieldMapping::new(ValueType::Integer, name, column)
}

fn read_only(name: &str, column: &str) -> FieldMapping {
    FieldMapping {
        notInsertable: true,
        notUpdatable: true,
        ..field(name, column)
    }
}

/// Champs et relations écrits par une insertion, puis par une mise à jour.
fn written(entity: &ClassMetadata) -> [Vec<(&str, &str)>; 2] {
    [entity.insertable_columns(), entity.updatable_columns()].map(|columns| {
        columns
            .into_iter()
            .map(|(name, column)| (name, column.as_str()))
            .collect()
    })
}

#[test]
fn the_owning_side_declares_its_target_its_column_and_its_inverse_side() {
    let mut order = order();
    let mut customer = to_customer("customer", "customer_id");
    customer.joinColumn.nullable = false;
    customer.inversedBy = Some("orders".into());
    order.mapManyToOne(customer).unwrap();

    assert!(order.hasAssociation("customer") && !order.hasField("customer"));
    assert!(!order.hasAssociation("id") && !order.hasAssociation("unknown"));
    assert_eq!(order.getAssociationNames(), ["customer"]);
    let customer = order.getAssociationMapping("customer").unwrap();
    assert_eq!(customer.fieldName(), "customer");
    assert_eq!(customer.targetEntity(), "Customer");
    assert_eq!(
        customer,
        &AssociationMapping::ManyToOne(ManyToOneAssociationMapping {
            fieldName: "customer".into(),
            targetEntity: "Customer".into(),
            joinColumn: JoinColumnMapping {
                name: "customer_id".into(),
                referencedColumnName: "id".into(),
                nullable: false,
            },
            inversedBy: Some("orders".into()),
        })
    );
    let column = order.getSingleAssociationJoinColumnName("customer");
    assert_eq!(column.unwrap().as_str(), "customer_id");
    assert_eq!(order.getFieldForColumn("customer_id"), Ok("customer"));
}

#[test]
fn the_inverse_side_declares_its_owning_field_and_its_order_and_has_no_column() {
    let mut order = order();
    let sort = vec![
        ("position".into(), SortDirection::Ascending),
        ("id".into(), SortDirection::Descending),
    ];
    let mut lines = OneToManyAssociationMapping::new("lines", "OrderLine", "order");
    lines.orderBy = sort.clone();
    order.mapOneToMany(lines).unwrap();

    let lines = order.getAssociationMapping("lines").unwrap();
    assert_eq!(lines.fieldName(), "lines");
    assert_eq!(lines.targetEntity(), "OrderLine");
    assert_eq!(
        lines,
        &AssociationMapping::OneToMany(OneToManyAssociationMapping {
            fieldName: "lines".into(),
            targetEntity: "OrderLine".into(),
            mappedBy: "order".into(),
            orderBy: sort,
        })
    );
    assert_eq!(
        order.getSingleAssociationJoinColumnName("lines"),
        Err(MappingException::NoSingleAssociationJoinColumnFound {
            entity: ENTITY.into(),
            field: "lines".into()
        })
    );
    assert_eq!(written(&order), [vec![], vec![]]);
}

/// À l'inverse d'un champ, une colonne de jointure accepte `NULL` par défaut, comme chez
/// Doctrine.
#[test]
fn a_join_column_accepts_null_unless_it_says_otherwise() {
    assert!(JoinColumnMapping::new("customer_id", "id").nullable);
    assert!(!field("customer", "customer_id").nullable);
}

#[test]
fn a_relation_writes_its_column_after_the_fields() {
    let mut order = order();
    order
        .mapManyToOne(to_customer("customer", "customer_id"))
        .unwrap();
    order.mapField(field("total", "total")).unwrap();
    let both = vec![("total", "total"), ("customer", "customer_id")];
    assert_eq!(written(&order), [both.clone(), both]);
}

/// `payer` vise la même entité que `customer` ; `parent` et `children` visent la leur.
#[test]
fn an_entity_keeps_its_relations_in_declaration_order() {
    let mut order = order();
    order
        .mapManyToOne(to_customer("customer", "customer_id"))
        .unwrap();
    order
        .mapOneToMany(OneToManyAssociationMapping::new(
            "children", ENTITY, "parent",
        ))
        .unwrap();
    order
        .mapManyToOne(to_customer("payer", "payer_id"))
        .unwrap();
    order
        .mapManyToOne(ManyToOneAssociationMapping::new(
            "parent",
            ENTITY,
            JoinColumnMapping::new("parent_id", "id"),
        ))
        .unwrap();

    assert_eq!(
        order.getAssociationNames(),
        ["customer", "children", "payer", "parent"]
    );
    let names = order.getAssociationMappings();
    let names: Vec<&str> = names.iter().map(|mapping| mapping.fieldName()).collect();
    assert_eq!(names, order.getAssociationNames());
    let both = vec![
        ("customer", "customer_id"),
        ("payer", "payer_id"),
        ("parent", "parent_id"),
    ];
    assert_eq!(written(&order), [both.clone(), both]);
    assert_eq!(order.getFieldForColumn("payer_id"), Ok("payer"));
    assert_eq!(order.getFieldForColumn("id"), Ok("id"));
    // `getColumnNames` ne rend que les colonnes des champs, comme chez Doctrine.
    let columns = order.getColumnNames(None).unwrap();
    assert!(columns.iter().map(|column| column.as_str()).eq(["id"]));
}

#[test]
fn an_unknown_relation_is_an_error_that_names_it() {
    let mut order = order();
    order.mapField(field("total", "total")).unwrap();
    for name in ["customer", "total"] {
        let not_found = MappingException::MappingNotFound {
            entity: ENTITY.into(),
            field: name.into(),
        };
        assert_eq!(order.getAssociationMapping(name), Err(not_found));
        assert_eq!(
            order.getSingleAssociationJoinColumnName(name),
            Err(MappingException::NoSingleAssociationJoinColumnFound {
                entity: ENTITY.into(),
                field: name.into()
            })
        );
    }
}

fn declared_twice(field: &str) -> Result<(), MappingException> {
    Err(MappingException::DuplicateFieldMapping {
        entity: ENTITY.into(),
        field: field.into(),
    })
}

#[test]
fn a_field_and_a_relation_never_share_a_name() {
    let mut field_first = order();
    field_first.mapField(field("customer", "customer")).unwrap();
    let before = field_first.clone();
    assert_eq!(
        field_first.mapManyToOne(to_customer("customer", "customer_id")),
        declared_twice("customer")
    );
    assert_eq!(
        field_first.mapOneToMany(OneToManyAssociationMapping::new(
            "customer",
            "OrderLine",
            "order"
        )),
        declared_twice("customer")
    );
    assert_eq!(field_first, before);

    let mut relation_first = order();
    relation_first
        .mapManyToOne(to_customer("customer", "customer_id"))
        .unwrap();
    let before = relation_first.clone();
    assert_eq!(
        relation_first.mapField(field("customer", "customer")),
        declared_twice("customer")
    );
    assert_eq!(relation_first, before);
}

#[test]
fn a_relation_declared_twice_is_refused() {
    let lines = || OneToManyAssociationMapping::new("lines", "OrderLine", "order");
    let mut order = order();
    order.mapOneToMany(lines()).unwrap();
    let before = order.clone();
    assert_eq!(order.mapOneToMany(lines()), declared_twice("lines"));
    assert_eq!(
        order.mapManyToOne(to_customer("lines", "customer_id")),
        declared_twice("lines")
    );
    assert_eq!(order, before);
}

/// Refus de la colonne que le champ `customerId` et la relation `customer` écriraient.
fn written_twice(column: &str) -> Result<(), MappingException> {
    Err(MappingException::ColumnWrittenTwice {
        entity: ENTITY.into(),
        column: column.into(),
        field: "customerId".into(),
        association: "customer".into(),
    })
}

/// Doctrine garde la dernière valeur, sans prévenir.
#[test]
fn a_column_written_by_a_field_and_by_a_relation_is_refused() {
    let half_read_only = [
        field("customerId", "customer_id"),
        FieldMapping {
            notInsertable: true,
            ..field("customerId", "customer_id")
        },
        FieldMapping {
            notUpdatable: true,
            ..field("customerId", "customer_id")
        },
    ];
    for mapping in half_read_only {
        let mut field_first = order();
        field_first.mapField(mapping.clone()).unwrap();
        let before = field_first.clone();
        // SQLite confond les deux colonnes.
        for column in ["customer_id", "CUSTOMER_ID"] {
            assert_eq!(
                field_first.mapManyToOne(to_customer("customer", column)),
                written_twice(column)
            );
        }
        assert_eq!(field_first, before);

        let mut relation_first = order();
        relation_first
            .mapManyToOne(to_customer("customer", "Customer_Id"))
            .unwrap();
        let before = relation_first.clone();
        assert_eq!(
            relation_first.mapField(mapping),
            written_twice("customer_id")
        );
        assert_eq!(relation_first, before);
    }
}

#[test]
fn a_read_only_field_may_read_the_column_that_a_relation_writes() {
    for relation_first in [true, false] {
        let mut order = order();
        let customer = to_customer("customer", "customer_id");
        let customer_id = read_only("customerId", "customer_id");
        if relation_first {
            order.mapManyToOne(customer).unwrap();
            order.mapField(customer_id).unwrap();
        } else {
            order.mapField(customer_id).unwrap();
            order.mapManyToOne(customer).unwrap();
        }
        let writer = vec![("customer", "customer_id")];
        assert_eq!(written(&order), [writer.clone(), writer]);
        // Le champ passe avant la relation, comme chez Doctrine.
        assert_eq!(order.getFieldForColumn("customer_id"), Ok("customerId"));

        // Aucun des deux ne cache l'autre à une troisième déclaration.
        let before = order.clone();
        let taken = |field: &str, other: &str| {
            Err(MappingException::DuplicateColumnName {
                entity: ENTITY.into(),
                column: "customer_id".into(),
                field: field.into(),
                other: other.into(),
            })
        };
        assert_eq!(
            order.mapManyToOne(to_customer("payer", "customer_id")),
            taken("payer", "customer")
        );
        assert_eq!(
            order.mapField(read_only("copy", "customer_id")),
            taken("copy", "customerId")
        );
        assert_eq!(order, before);
    }
}

/// Une clé générée est exclue des écritures, mais la base l'écrit.
#[test]
fn a_key_never_shares_its_column_with_a_relation() {
    let key = FieldMapping {
        id: true,
        ..read_only("customerId", "customer_id")
    };
    let mut key_first = ClassMetadata::new(ENTITY, "sales_order").unwrap();
    key_first.setIdGeneratorType(GeneratorType::Identity);
    let mut relation_first = key_first.clone();

    key_first.mapField(key.clone()).unwrap();
    assert_eq!(
        key_first.mapManyToOne(to_customer("customer", "customer_id")),
        written_twice("customer_id")
    );
    relation_first
        .mapManyToOne(to_customer("customer", "customer_id"))
        .unwrap();
    assert_eq!(relation_first.mapField(key), written_twice("customer_id"));
}

#[test]
fn two_relations_never_share_a_column() {
    let mut order = order();
    order
        .mapManyToOne(to_customer("customer", "customer_id"))
        .unwrap();
    let before = order.clone();
    assert_eq!(
        order.mapManyToOne(to_customer("payer", "Customer_Id")),
        Err(MappingException::DuplicateColumnName {
            entity: ENTITY.into(),
            column: "Customer_Id".into(),
            field: "payer".into(),
            other: "customer".into(),
        })
    );
    assert_eq!(order, before);
}

/// Refuse la relation, et ne reprend pas dans le message le nom qui l'a fait refuser.
fn refused(mapping: AssociationMapping) -> MappingException {
    let mut order = order();
    let before = order.clone();
    let error = match mapping {
        AssociationMapping::ManyToOne(mapping) => order.mapManyToOne(mapping),
        AssociationMapping::OneToMany(mapping) => order.mapOneToMany(mapping),
    }
    .unwrap_err();
    assert_eq!(order, before);
    assert!(!error.to_string().contains("zz"), "{error}");
    assert!(!format!("{error:?}").contains("zz"), "{error:?}");
    error
}

#[test]
fn a_malformed_name_is_refused_and_never_repeated() {
    let invalid = |field: &str, property| MappingException::InvalidAssociationProperty {
        entity: ENTITY.into(),
        field: field.into(),
        property,
    };
    let customer = |change: &dyn Fn(&mut ManyToOneAssociationMapping)| {
        let mut mapping = to_customer("customer", "customer_id");
        change(&mut mapping);
        refused(AssociationMapping::ManyToOne(mapping))
    };
    let lines = |change: &dyn Fn(&mut OneToManyAssociationMapping)| {
        let mut mapping = OneToManyAssociationMapping::new("lines", "OrderLine", "order");
        change(&mut mapping);
        refused(AssociationMapping::OneToMany(mapping))
    };
    let refused_columns = |bad: &str| {
        assert_eq!(
            customer(&|mapping| mapping.joinColumn.name = bad.into()),
            MappingException::InvalidColumnName {
                entity: ENTITY.into(),
                field: "customer".into()
            }
        );
        assert_eq!(
            customer(&|mapping| mapping.joinColumn.referencedColumnName = bad.into()),
            invalid("customer", "referencedColumnName")
        );
    };

    for bad in ["", "zz\nzz", "zz\u{2028}", &"z".repeat(256)] {
        let entity = ENTITY.to_owned();
        let name = match bad {
            "" => MappingException::MissingFieldName { entity },
            _ => MappingException::InvalidFieldName { entity },
        };
        assert_eq!(customer(&|mapping| mapping.fieldName = bad.into()), name);
        assert_eq!(lines(&|mapping| mapping.fieldName = bad.into()), name);
        assert_eq!(
            customer(&|mapping| mapping.targetEntity = bad.into()),
            invalid("customer", "targetEntity")
        );
        assert_eq!(
            lines(&|mapping| mapping.targetEntity = bad.into()),
            invalid("lines", "targetEntity")
        );
        assert_eq!(
            customer(&|mapping| mapping.inversedBy = Some(bad.into())),
            invalid("customer", "inversedBy")
        );
        assert_eq!(
            lines(&|mapping| mapping.mappedBy = bad.into()),
            invalid("lines", "mappedBy")
        );
        assert_eq!(
            lines(&|mapping| {
                mapping.orderBy = vec![
                    ("id".into(), SortDirection::Ascending),
                    (bad.into(), SortDirection::Ascending),
                ]
            }),
            invalid("lines", "orderBy")
        );
        refused_columns(bad);
    }
    // Une colonne suit en plus les règles d'un identifiant SQL.
    for bad in ["zz`zz", &"z".repeat(64)] {
        refused_columns(bad);
    }
}

/// Le dernier sens l'emporterait chez Doctrine, et le premier en SQL.
#[test]
fn a_collection_is_not_sorted_twice_by_the_same_field() {
    let mut lines = OneToManyAssociationMapping::new("lines", "OrderLine", "order");
    lines.orderBy = vec![
        ("position".into(), SortDirection::Ascending),
        ("id".into(), SortDirection::Ascending),
        ("position".into(), SortDirection::Descending),
    ];
    assert_eq!(
        refused(AssociationMapping::OneToMany(lines)),
        MappingException::DuplicateOrderBy {
            entity: ENTITY.into(),
            field: "lines".into(),
            sort: "position".into(),
        }
    );
}

/// Les bornes sont celles qu'annoncent les messages : 255 octets pour un nom, 63 pour une
/// colonne.
#[test]
fn a_name_may_be_as_long_as_the_messages_say() {
    let name = "n".repeat(255);
    let column = "c".repeat(63);
    let mut order = order();

    let mut owning =
        ManyToOneAssociationMapping::new(&name, &name, JoinColumnMapping::new(&column, &column));
    owning.inversedBy = Some(name.clone());
    order.mapManyToOne(owning.clone()).unwrap();
    assert_eq!(
        order.getAssociationMapping(&name),
        Ok(&AssociationMapping::ManyToOne(owning))
    );

    let mut inverse = OneToManyAssociationMapping::new("lines", &name, &name);
    inverse.orderBy = vec![(name, SortDirection::Ascending)];
    order.mapOneToMany(inverse.clone()).unwrap();
    assert_eq!(
        order.getAssociationMapping("lines"),
        Ok(&AssociationMapping::OneToMany(inverse))
    );
}

/// Comme pour un champ, les accents graves par lesquels Doctrine demande l'échappement
/// sont retirés.
#[test]
fn the_backticks_around_a_join_column_are_removed() {
    let mut order = order();
    let mut customer = to_customer("customer", "`customer_id`");
    customer.joinColumn.referencedColumnName = "`id`".into();
    order.mapManyToOne(customer).unwrap();
    assert_eq!(
        order.getAssociationMapping("customer"),
        Ok(&AssociationMapping::ManyToOne(to_customer(
            "customer",
            "customer_id"
        )))
    );
}
