<?php

// Outillage commun des cas exécutables de compatibilité (docs/compatibilite-php.md § K1.1 point 3).
// Chaque cas tourne sur la combinaison de référence, SQLite en mémoire, données
// synthétiques ; il écrit une ligne JSON {case, ok, checks} et rend 0 ou 1.

declare(strict_types=1);

require dirname(__DIR__) . '/vendor/autoload.php';

use Doctrine\Common\EventManager;
use Doctrine\DBAL\DriverManager;
use Doctrine\ORM\Configuration;
use Doctrine\ORM\EntityManager;
use Doctrine\ORM\Mapping\UnderscoreNamingStrategy;
use Doctrine\ORM\ORMSetup;
use Doctrine\ORM\Tools\SchemaTool;

/**
 * Gestionnaire d'entités sur SQLite en mémoire, schéma créé pour $entities.
 *
 * @param list<class-string>                 $entities
 * @param (callable(Configuration): void)|null $configure
 */
function caseEntityManager(array $entities, ?callable $configure = null, ?EventManager $events = null): EntityManager
{
    $config = ORMSetup::createAttributeMetadataConfig([], true);
    $config->enableNativeLazyObjects(true);
    // Comme Caracal (doctrine.yaml : naming_strategy underscore).
    $config->setNamingStrategy(new UnderscoreNamingStrategy(CASE_LOWER));
    if ($configure !== null) {
        $configure($config);
    }
    $connection = DriverManager::getConnection(['driver' => 'pdo_sqlite', 'memory' => true], $config);
    $manager = new EntityManager($connection, $config, $events);
    (new SchemaTool($manager))->createSchema(array_map($manager->getClassMetadata(...), $entities));

    return $manager;
}

/** @return array{label: string, ok: bool, observed: mixed} */
function check(string $label, bool $ok, mixed $observed = null): array
{
    return ['label' => $label, 'ok' => $ok, 'observed' => $observed];
}

/** @param list<array{label: string, ok: bool, observed: mixed}> $checks */
function report(string $case, array $checks): never
{
    $ok = !in_array(false, array_column($checks, 'ok'), true);
    echo json_encode(['case' => $case, 'ok' => $ok, 'checks' => $checks], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
    exit($ok ? 0 : 1);
}
