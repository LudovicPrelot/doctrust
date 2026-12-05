# Doctrust

**Doctrust** est un projet indépendant qui vise à réimplémenter en Rust les composants ORM et DBAL de Doctrine, avec une gestion explicite de la durée de vie des objets et des ressources. Le dépôt public est [LudovicPrelot/doctrust](https://github.com/LudovicPrelot/doctrust).

## État actuel

Le dépôt contient le plan d’ingénierie et les contrats de portage. **Il ne contient pas encore un ORM fonctionnel et ne revendique pas encore de compatibilité avec Doctrine.** Les versions Doctrine prises comme référence, les signatures couvertes et les profils supportés devront être figés et prouvés par les étapes décrites dans le plan.

## Objectifs du projet

- Conserver, pour les profils explicitement validés, les noms de méthodes, fichiers, espaces de noms, signatures PHP et comportements observables attendus par les applications existantes.
- Exécuter progressivement le cœur DBAL et ORM en Rust, avec des frontières documentées pour les ressources, les transactions, les résultats et les unités de travail.
- Fournir une façade PHP pour les applications Doctrine existantes, puis des interfaces clientes pour d’autres langages. Une API HTTP est envisagée comme l’une de ces interfaces; elle ne remplace pas à elle seule les objets PHP ni leurs transactions.
- Commencer par SQLite et PostgreSQL. La matrice des moteurs, systèmes et architectures ne sera annoncée qu’après validation sur ces environnements.
- Mesurer la mémoire et les performances sur des scénarios reproductibles, en séparant le coût du moteur, de la façade native et du transport réseau.

## Documentation

- [Plan d’ingénierie détaillé](docs/plan.md) — lots, dépendances, cas limites, critères de fin et procédure de reprise.
- [Contrat de compatibilité PHP](docs/compatibilite-php.md) — inventaire des signatures, chemins, façade PHP, Composer, PDO et recette de substitution.
- [Moteur Rust](docs/moteur-rust.md) — DBAL, pilotes, identité, ORM, hydratation, erreurs et gestion des ressources.
- [Référence PHP et mémoire](docs/reference-php-et-memoire.md) — comparaison facultative et protocole de mesures longues.
- [Livraison et exploitation](docs/livraison-et-exploitation.md) — service HTTP, SDK, plateformes, versions, sécurité et distribution.
- [Index exécutable des tâches](docs/taches.json) — identifiants, dépendances et états de départ.
- [Guide de reprise pour les agents](AGENTS.md) — comment reprendre le travail sans présumer de ce qui est déjà implémenté.

## Principe de compatibilité

Le port Rust ne peut pas, à lui seul, préserver l’exécution d’appels PHP existants. La stratégie prévue garde une façade PHP portant les chemins et symboles publics requis, et délègue au moteur Rust uniquement les opérations dont la parité est démontrée. La bascule se valide sur la même application, avec les mêmes appels, comparée entre Doctrine et Doctrust. Le plan distingue cette compatibilité de l’API multi-langage fondée sur un protocole versionné.

## Licence et provenance

Avant d’intégrer ou d’adapter du code amont, le projet devra consigner les révisions sources, les licences et les notices requises. Le statut de compatibilité avec Doctrine ne signifie pas que Doctrust est publié ou maintenu par le projet Doctrine.
