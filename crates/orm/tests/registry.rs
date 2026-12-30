//! R4.1.d : le registre contrôle à sa construction les relations entre toutes les entités,
//! rend leurs erreurs ensemble et en nombre borné, puis ne change plus.

use doctrust_dbal::ValueType;
use doctrust_orm::Mapping::AssociationMapping::AssociationMapping;
use doctrust_orm::Mapping::ClassMetadata::{ClassMetadata, GeneratorType};
use doctrust_orm::Mapping::ClassMetadataFactory::ClassMetadataFactory;
use doctrust_orm::Mapping::FieldMapping::FieldMapping;
use doctrust_orm::Mapping::JoinColumnMapping::JoinColumnMapping;
use doctrust_orm::Mapping::ManyToOneAssociationMapping::ManyToOneAssociationMapping;
use doctrust_orm::Mapping::MappingException::MappingException;
use doctrust_orm::Mapping::OneToManyAssociationMapping::{
    OneToManyAssociationMapping, SortDirection,
};
use doctrust_orm::MAX_ERRORS;

/// Entité sans clé, avec ses relations.
fn without_key<const N: usize>(name: &str, relations: [AssociationMapping; N]) -> ClassMetadata {
    let mut entity = ClassMetadata::new(name, &name.to_lowercase()).unwrap();
    for relation in relations {
        match relation {
            AssociationMapping::ManyToOne(mapping) => entity.mapManyToOne(mapping),
            AssociationMapping::OneToMany(mapping) => entity.mapOneToMany(mapping),
        }
        .unwrap();
    }
    entity
}

/// Entité à clé générée, avec un champ `label` et ses relations.
fn entity<const N: usize>(name: &str, relations: [AssociationMapping; N]) -> ClassMetadata {
    let mut entity = without_key(name, relations);
    entity.setIdGeneratorType(GeneratorType::Identity);
    entity
        .mapField(FieldMapping {
            id: true,
            ..FieldMapping::new(ValueType::Integer, "id", "id")
        })
        .unwrap();
    entity
        .mapField(FieldMapping::new(ValueType::Text, "label", "label"))
        .unwrap();
    entity
}

/// Relation vers une entité `target`, dans la colonne `<name>_id`.
fn one(name: &str, target: &str, inversed_by: Option<&str>) -> AssociationMapping {
    AssociationMapping::ManyToOne(ManyToOneAssociationMapping {
        inversedBy: inversed_by.map(str::to_owned),
        ..ManyToOneAssociationMapping::new(
            name,
            target,
            JoinColumnMapping::new(&format!("{name}_id"), "id"),
        )
    })
}

/// Collection d'entités `target`.
fn many(name: &str, target: &str, mapped_by: &str) -> AssociationMapping {
    AssociationMapping::OneToMany(OneToManyAssociationMapping::new(name, target, mapped_by))
}

/// Des commandes et leur client, hors de l'ordre alphabétique.
fn commerce() -> Vec<ClassMetadata> {
    vec![
        entity("SalesOrder", [one("customer", "Customer", Some("orders"))]),
        entity("Customer", [many("orders", "SalesOrder", "customer")]),
    ]
}

fn accepted(entities: Vec<ClassMetadata>) {
    let refused = ClassMetadataFactory::new(entities).err();
    assert_eq!(refused, None);
}

fn errors(entities: Vec<ClassMetadata>) -> Vec<MappingException> {
    let refused = ClassMetadataFactory::new(entities).unwrap_err();
    assert_eq!(refused.total(), refused.errors().len());
    refused.errors().to_vec()
}

fn unknown_target(entity: &str, field: &str, target: &str) -> MappingException {
    MappingException::InvalidTargetEntityClass {
        entity: entity.into(),
        field: field.into(),
        target: target.into(),
    }
}

#[test]
fn a_coherent_mapping_is_registered_in_declaration_order() {
    let registry = ClassMetadataFactory::new(commerce()).unwrap();
    assert_eq!(registry.getAllMetadata(), commerce());
    for entity in commerce() {
        assert_eq!(registry.getMetadataFor(entity.getName()), Ok(&entity));
    }
    for unknown in ["customer", "Country", ""] {
        assert_eq!(
            registry.getMetadataFor(unknown),
            Err(MappingException::ClassIsNotAValidEntityOrMappedSuperClass {
                entity: unknown.into()
            })
        );
    }
    accepted(vec![]);
}

#[test]
fn the_owning_side_is_found_from_both_sides() {
    let registry = ClassMetadataFactory::new(commerce()).unwrap();
    for (entity, relation) in [("SalesOrder", "customer"), ("Customer", "orders")] {
        let entity = registry.getMetadataFor(entity).unwrap();
        let relation = entity.getAssociationMapping(relation).unwrap();
        let owning = registry.getOwningSide(relation).unwrap();
        assert_eq!(
            AssociationMapping::ManyToOne(owning.clone()),
            one("customer", "Customer", Some("orders"))
        );
    }
}

/// Le registre n'a pas contrôlé une relation qui ne vient pas de lui.
#[test]
fn a_foreign_collection_without_an_owning_side_is_an_error() {
    let registry = ClassMetadataFactory::new(commerce()).unwrap();
    assert_eq!(
        registry.getOwningSide(&many("clients", "Client", "customer")),
        Err(MappingException::ClassIsNotAValidEntityOrMappedSuperClass {
            entity: "Client".into()
        })
    );
    for (target, mapped_by) in [
        ("SalesOrder", "unknown"),
        ("SalesOrder", "label"),
        ("Customer", "orders"),
    ] {
        assert_eq!(
            registry.getOwningSide(&many("foreign", target, mapped_by)),
            Err(MappingException::NoSingleAssociationJoinColumnFound {
                entity: target.into(),
                field: mapped_by.into(),
            })
        );
    }
}

/// Chez Doctrine, seul `SchemaValidator` signale un `inversedBy` absent.
#[test]
fn an_inverse_side_and_its_name_are_optional() {
    let order = || entity("SalesOrder", [one("customer", "Customer", None)]);
    accepted(vec![order(), entity("Customer", [])]);
    accepted(vec![
        order(),
        entity("Customer", [many("orders", "SalesOrder", "customer")]),
    ]);
}

#[test]
fn a_relation_may_target_its_own_entity() {
    accepted(vec![entity(
        "Category",
        [
            one("parent", "Category", Some("children")),
            many("children", "Category", "parent"),
        ],
    )]);
}

/// Doctrine l'accepte à l'exécution ; seul son outil de schéma le refuse.
#[test]
fn two_entities_may_share_a_table() {
    let table = |name: &str| {
        let mut entity = ClassMetadata::new(name, "customer").unwrap();
        entity
            .mapField(FieldMapping {
                id: true,
                ..FieldMapping::new(ValueType::Integer, "id", "id")
            })
            .unwrap();
        entity
    };
    accepted(vec![table("Customer"), table("CustomerSummary")]);
}

/// Chacune des deux relations revient bien vers l'entité, mais du mauvais côté.
#[test]
fn a_relation_never_answers_itself() {
    let category = entity(
        "Category",
        [
            one("parent", "Category", Some("parent")),
            many("children", "Category", "children"),
        ],
    );
    assert_eq!(
        errors(vec![category]),
        [
            MappingException::InvalidInversedBy {
                entity: "Category".into(),
                field: "parent".into(),
                target: "Category".into(),
                inversedBy: "parent".into(),
            },
            MappingException::InvalidMappedBy {
                entity: "Category".into(),
                field: "children".into(),
                target: "Category".into(),
                mappedBy: "children".into(),
            },
        ]
    );
}

/// Les entités en double d'abord, puis chaque entité dans l'ordre de sa déclaration : sa
/// clé, puis ses relations. Une entité en double n'est pas examinée.
#[test]
fn the_errors_follow_the_declarations() {
    assert_eq!(
        errors(vec![
            without_key(
                "SalesOrder",
                [one("customer", "Client", Some("orders")), {
                    let mut lines = OneToManyAssociationMapping::new("lines", "Line", "order");
                    lines.orderBy = vec![("unknown".into(), SortDirection::Ascending)];
                    AssociationMapping::OneToMany(lines)
                }],
            ),
            entity("Customer", [one("country", "Country", None)]),
            without_key("SalesOrder", [one("seller", "Employee", None)]),
        ]),
        [
            MappingException::DuplicateEntity {
                entity: "SalesOrder".into()
            },
            MappingException::IdentifierRequired {
                entity: "SalesOrder".into()
            },
            unknown_target("SalesOrder", "customer", "Client"),
            unknown_target("SalesOrder", "lines", "Line"),
            unknown_target("Customer", "country", "Country"),
        ]
    );
}

/// L'origine de la clé peut changer après sa déclaration : elle se contrôle à la fin.
#[test]
fn an_entity_whose_key_cannot_be_generated_is_refused() {
    let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
    customer
        .mapField(FieldMapping {
            id: true,
            ..FieldMapping::new(ValueType::Text, "id", "id")
        })
        .unwrap();
    accepted(vec![customer.clone()]);
    customer.setIdGeneratorType(GeneratorType::Identity);
    assert_eq!(
        errors(vec![customer]),
        [MappingException::InvalidGeneratedIdentifierType {
            entity: "Customer".into(),
            field: "id".into(),
            r#type: ValueType::Text
        }]
    );
}

/// La relation nomme la colonne de la clé, et non son champ. PostgreSQL distingue
/// `CUSTOMER_NO` de `customer_no`.
#[test]
fn a_join_column_targets_the_key_of_the_other_entity() {
    let mapping = |referenced: &str| {
        let mut customer = ClassMetadata::new("Customer", "customer").unwrap();
        customer
            .mapField(FieldMapping {
                id: true,
                ..FieldMapping::new(ValueType::Text, "id", "customer_no")
            })
            .unwrap();
        customer
            .mapField(FieldMapping::new(ValueType::Text, "label", "label"))
            .unwrap();
        let customer_no = ManyToOneAssociationMapping::new(
            "customer",
            "Customer",
            JoinColumnMapping::new("customer_no", referenced),
        );
        let order = entity("SalesOrder", [AssociationMapping::ManyToOne(customer_no)]);
        vec![customer, order]
    };
    accepted(mapping("customer_no"));
    for column in ["id", "label", "CUSTOMER_NO", "unknown"] {
        assert_eq!(
            errors(mapping(column)),
            [MappingException::InvalidReferencedColumn {
                entity: "SalesOrder".into(),
                field: "customer".into(),
                column: column.into(),
                target: "Customer".into(),
                key: "customer_no".into(),
            }]
        );
    }
}

/// La clé absente est une erreur de l'entité visée, et non de la relation ; elle ne cache pas
/// un `inversedBy` faux.
#[test]
fn a_target_without_a_key_is_reported_once() {
    let order = entity("SalesOrder", [one("customer", "Customer", Some("orders"))]);
    assert_eq!(
        errors(vec![order, without_key("Customer", [])]),
        [
            MappingException::InvalidInversedBy {
                entity: "SalesOrder".into(),
                field: "customer".into(),
                target: "Customer".into(),
                inversedBy: "orders".into(),
            },
            MappingException::IdentifierRequired {
                entity: "Customer".into()
            },
        ]
    );
}

/// `mappedBy` désigne la relation propriétaire de la cible qui revient vers l'entité et
/// qui, si elle nomme son côté inverse, nomme cette collection.
#[test]
fn mapped_by_names_the_owning_relation_that_comes_back() {
    let refused = |mapped_by: &str| {
        [MappingException::InvalidMappedBy {
            entity: "Customer".into(),
            field: "orders".into(),
            target: "SalesOrder".into(),
            mappedBy: mapped_by.into(),
        }]
    };
    let customer = |mapped_by| entity("Customer", [many("orders", "SalesOrder", mapped_by)]);

    // Ni un champ ni une collection ne portent la colonne de la relation.
    for mapped_by in ["unknown", "label", "lines"] {
        let entities = vec![
            customer(mapped_by),
            entity("SalesOrder", [many("lines", "OrderLine", "order")]),
            entity("OrderLine", [one("order", "SalesOrder", Some("lines"))]),
        ];
        assert_eq!(errors(entities), refused(mapped_by));
    }

    // La relation vise une autre entité.
    let entities = vec![
        customer("seller"),
        entity("SalesOrder", [one("seller", "Employee", None)]),
        entity("Employee", []),
    ];
    assert_eq!(errors(entities), refused("seller"));

    // La relation répond à une autre collection.
    let entities = vec![
        entity(
            "Customer",
            [
                many("orders", "SalesOrder", "customer"),
                many("archive", "SalesOrder", "customer"),
            ],
        ),
        entity("SalesOrder", [one("customer", "Customer", Some("archive"))]),
    ];
    assert_eq!(errors(entities), refused("customer"));
}

/// `inversedBy`, s'il est déclaré, désigne la collection de la cible qui répond à la
/// relation.
#[test]
fn inversed_by_names_the_collection_that_comes_back() {
    let refused = |inversed_by: &str| {
        [MappingException::InvalidInversedBy {
            entity: "SalesOrder".into(),
            field: "customer".into(),
            target: "Customer".into(),
            inversedBy: inversed_by.into(),
        }]
    };
    let order = |inversed_by| {
        entity(
            "SalesOrder",
            [one("customer", "Customer", Some(inversed_by))],
        )
    };

    // Ni un champ ni une relation propriétaire ne sont un côté inverse.
    for inversed_by in ["unknown", "label", "sponsor"] {
        let customer = entity("Customer", [one("sponsor", "SalesOrder", None)]);
        assert_eq!(
            errors(vec![customer, order(inversed_by)]),
            refused(inversed_by)
        );
    }

    // La collection contient une autre entité.
    let entities = vec![
        entity("Customer", [many("addresses", "Address", "customer")]),
        order("addresses"),
        entity("Address", [one("customer", "Customer", Some("addresses"))]),
    ];
    assert_eq!(errors(entities), refused("addresses"));

    // La collection répond à une autre relation.
    let entities = vec![
        entity("Customer", [many("orders", "SalesOrder", "payer")]),
        entity(
            "SalesOrder",
            [
                one("customer", "Customer", Some("orders")),
                one("payer", "Customer", None),
            ],
        ),
    ];
    assert_eq!(errors(entities), refused("orders"));
}

#[test]
fn a_collection_is_sorted_by_fields_or_owning_relations_of_its_entity() {
    let sorted_by = |names: &[&str]| {
        let mut orders = OneToManyAssociationMapping::new("orders", "SalesOrder", "customer");
        orders.orderBy = names
            .iter()
            .map(|name| ((*name).to_owned(), SortDirection::Descending))
            .collect();
        let mut customer = entity("Customer", [AssociationMapping::OneToMany(orders)]);
        let mut order = entity(
            "SalesOrder",
            [
                one("customer", "Customer", Some("orders")),
                many("lines", "OrderLine", "order"),
            ],
        );
        // Chaque entité a un champ que l'autre n'a pas.
        for (entity, name) in [(&mut customer, "email"), (&mut order, "number")] {
            entity
                .mapField(FieldMapping::new(ValueType::Text, name, name))
                .unwrap();
        }
        vec![
            customer,
            order,
            entity("OrderLine", [one("order", "SalesOrder", Some("lines"))]),
        ]
    };
    accepted(sorted_by(&["number", "customer", "id"]));

    let refused = |sort: &str| MappingException::InvalidOrderBy {
        entity: "Customer".into(),
        field: "orders".into(),
        target: "SalesOrder".into(),
        sort: sort.into(),
    };
    assert_eq!(
        errors(sorted_by(&["id", "unknown", "email", "lines"])),
        [refused("unknown"), refused("email"), refused("lines")]
    );
}

/// Une erreur d'une relation ne cache pas les suivantes.
#[test]
fn a_relation_may_have_several_errors() {
    let mut orders = OneToManyAssociationMapping::new("orders", "SalesOrder", "buyer");
    orders.orderBy = vec![("unknown".into(), SortDirection::Ascending)];
    let customer = ManyToOneAssociationMapping {
        inversedBy: Some("purchases".into()),
        ..ManyToOneAssociationMapping::new(
            "customer",
            "Customer",
            JoinColumnMapping::new("customer_id", "label"),
        )
    };
    assert_eq!(
        errors(vec![
            entity("Customer", [AssociationMapping::OneToMany(orders)]),
            entity("SalesOrder", [AssociationMapping::ManyToOne(customer)]),
        ]),
        [
            MappingException::InvalidMappedBy {
                entity: "Customer".into(),
                field: "orders".into(),
                target: "SalesOrder".into(),
                mappedBy: "buyer".into(),
            },
            MappingException::InvalidOrderBy {
                entity: "Customer".into(),
                field: "orders".into(),
                target: "SalesOrder".into(),
                sort: "unknown".into(),
            },
            MappingException::InvalidReferencedColumn {
                entity: "SalesOrder".into(),
                field: "customer".into(),
                column: "label".into(),
                target: "Customer".into(),
                key: "id".into(),
            },
            MappingException::InvalidInversedBy {
                entity: "SalesOrder".into(),
                field: "customer".into(),
                target: "Customer".into(),
                inversedBy: "purchases".into(),
            },
        ]
    );
}

#[test]
fn every_error_is_shown_with_its_entity() {
    let refused = ClassMetadataFactory::new(vec![
        entity("Customer", [many("orders", "SalesOrder", "customer")]),
        entity("SalesOrder", [one("customer", "Client", None)]),
    ])
    .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "mapping refusé, erreurs : 2, affichées : 2\n\
         - entité « Customer », relation « orders » : mappedBy vaut « customer », qui n'est pas \
         une relation ManyToOne de « SalesOrder » vers « Customer » dont inversedBy est absent \
         ou vaut « orders »\n\
         - entité « SalesOrder », relation « customer » : l'entité visée « Client » n'est pas \
         déclarée"
    );
}

/// Seules les premières erreurs sont gardées ; toutes sont comptées.
#[test]
fn the_number_of_returned_errors_is_bounded() {
    for count in [MAX_ERRORS, MAX_ERRORS + 1] {
        let mut order = entity("SalesOrder", []);
        for n in 0..count {
            order
                .mapManyToOne(ManyToOneAssociationMapping::new(
                    &format!("r{n}"),
                    "Unknown",
                    JoinColumnMapping::new(&format!("r{n}_id"), "id"),
                ))
                .unwrap();
        }
        let refused = ClassMetadataFactory::new(vec![order]).unwrap_err();
        assert_eq!(refused.total(), count);
        let kept: Vec<_> = (0..MAX_ERRORS)
            .map(|n| unknown_target("SalesOrder", &format!("r{n}"), "Unknown"))
            .collect();
        assert_eq!(refused.errors(), kept);
        let shown = refused.to_string();
        assert_eq!(shown.lines().count(), 1 + MAX_ERRORS);
        assert!(shown.starts_with(&format!(
            "mapping refusé, erreurs : {count}, affichées : 100\n- "
        )));
    }
}

/// Le contrat HTTP (D5.1) partage le registre entre ses fils d'exécution.
#[test]
fn a_registry_is_shared_between_threads() {
    fn shareable<T: Send + Sync>(value: T) -> T {
        value
    }
    let registry = &shareable(ClassMetadataFactory::new(commerce()).unwrap());
    std::thread::scope(|scope| {
        for entity in commerce() {
            scope.spawn(move || assert_eq!(registry.getMetadataFor(entity.getName()), Ok(&entity)));
        }
    });
}
