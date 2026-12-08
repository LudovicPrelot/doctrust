<?php

// Cas « extensions PHP » du profil Caracal : les extensions exigées par
// l'application (composer.json : ext-ctype, ext-gd, ext-iconv), par les cas
// (pdo_sqlite) et par son moteur (pdo_pgsql pour PostgreSQL). Le cas échoue si
// une extension nécessaire aux cas manque dans l'image de référence ; il relève
// sans échouer celles de l'application et du moteur, dont la couverture
// relève de l'image applicative et de R3.1 (serveur réel).

declare(strict_types=1);

require __DIR__ . '/bootstrap.php';

$forCases = ['pdo', 'pdo_sqlite', 'ctype', 'iconv'];
$forApplication = ['ctype', 'gd', 'iconv', 'pdo_pgsql'];
$loaded = static fn (array $names): array => array_combine($names, array_map('extension_loaded', $names));

$cases = $loaded($forCases);
$application = $loaded($forApplication);

report('php.extensions', [
    check('les extensions des cas sont chargées dans php:8.4-cli', !in_array(false, $cases, true), $cases),
    check('les extensions de l\'application et du moteur sont relevées', true, $application),
]);
