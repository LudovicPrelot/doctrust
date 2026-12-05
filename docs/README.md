# Plan d’ingénierie

Ce dossier rassemble le plan de portage de Doctrust. Le document maître, les contrats et l’index des tâches sont également présents à la racine de `docs/` pour que les commandes du plan et les liens de tâches fonctionnent directement depuis la racine du dépôt.

## Documents

- [Plan maître](plan.md) — étapes, dépendances, cas limites et critères de fin.
- [Compatibilité PHP](compatibilite-php.md) — noms, chemins, signatures, façade PHP, Composer et recette de substitution.
- [Moteur Rust](moteur-rust.md) — DBAL, pilotes, ORM, identité et ressources.
- [Mesures mémoire et performance](reference-php-et-memoire.md) — scénarios longs, preuves et seuils.
- [Livraison et exploitation](livraison-et-exploitation.md) — API multi-langage, paquets et plateformes.
- [Index des tâches](taches.json) — identifiants, prérequis, états et preuves demandées.
- [Guide de reprise des agents](../AGENTS.md) — procédure de reprise et mise à jour des preuves.
- Archive complète : `Doctrust-plan.zip` à la racine du dépôt; elle contient le README, le guide agents et tous les documents du plan.

## Repères locaux

Le checkout courant est `/home/ludo/docker/doctrine-rust`; son remote est `git@github.com:LudovicPrelot/doctrust.git`. Le dossier voisin `../doctrine-php` contient les sources PHP indiquées dans le `sources.json` du dépôt. Les changements locaux déjà présents dans le checkout sont à préserver. Les chemins de livrables décrits dans `plan.md` sont relatifs à la racine du dépôt, tandis que les liens de cette page sont relatifs à `docs/`.
