<?php

// Probe de l'autoload de référence (docs/compatibilite-php.md § K1.1 point 1,
// docs/reference-php-et-memoire.md point 3). Lancé par tools/compat/reference.sh
// dans un conteneur sans réseau, à côté du vendor/ installé depuis composer.lock.
//
//   php probe.php <sources.json>
//
// Charge les classes témoins par ReflectionClass, vérifie qu'elles viennent du
// paquet attendu, que PHP est à la version mineure de reference_combination.php
// et que chaque paquet de sources.json hors outside_combination est installé à
// la version et à la révision déclarées. Écrit un rapport JSON sur stdout ; rend 1 et nomme
// chaque écart sur stderr si une révision ou un chemin diffère, 2 en usage invalide.

declare(strict_types=1);

use Composer\InstalledVersions;

if ($argc !== 2 || !is_file($argv[1])) {
    fwrite(STDERR, "usage : php probe.php <sources.json>\n");
    exit(2);
}

require __DIR__ . '/vendor/autoload.php';

$sources = json_decode((string) file_get_contents($argv[1]), true, flags: JSON_THROW_ON_ERROR);
$expected = [];
foreach ($sources['repositories'] as $repository) {
    if (!isset($repository['outside_combination'])) {
        $expected[$repository['package']] = $repository;
    }
}

$witnesses = [
    'Doctrine\\ORM\\EntityManager' => 'doctrine/orm',
    'Doctrine\\DBAL\\Connection' => 'doctrine/dbal',
    'Doctrine\\Bundle\\DoctrineBundle\\DoctrineBundle' => 'doctrine/doctrine-bundle',
];

$root = realpath(__DIR__);
$relative = static fn (string $path): string => substr($path, strlen($root) + 1);
$errors = [];
$classes = [];

foreach ($witnesses as $class => $package) {
    $file = realpath((string) (new ReflectionClass($class))->getFileName());
    $installPath = realpath((string) InstalledVersions::getInstallPath($package));
    $reference = InstalledVersions::getReference($package);
    if ($file === false || $installPath === false || !str_starts_with($file, $installPath . DIRECTORY_SEPARATOR)) {
        $errors[] = sprintf('%s : %s n\'est pas chargé depuis le paquet (fichier %s)', $package, $class, $file ?: '?');
    }
    $classes[] = [
        'class' => $class,
        'package' => $package,
        'version' => InstalledVersions::getPrettyVersion($package),
        'reference' => $reference,
        'file' => $file === false ? null : $relative($file),
    ];
}

// L'installation ignore l'exigence PHP (image Composer plus récente) et Composer
// ne génère alors pas de platform_check.php : la version se vérifie ici.
$phpMinor = PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION;
$expectedPhp = $sources['reference_combination']['php'] ?? null;
if ($phpMinor !== $expectedPhp) {
    $errors[] = sprintf('php : version attendue %s, exécutée %s', $expectedPhp ?? '(absente de sources.json)', PHP_VERSION);
}

$packages = [];
foreach ($expected as $package => $repository) {
    if (!InstalledVersions::isInstalled($package)) {
        $errors[] = sprintf('%s : déclaré dans sources.json mais absent de l\'installation', $package);
        continue;
    }
    $reference = InstalledVersions::getReference($package);
    $version = ltrim((string) InstalledVersions::getPrettyVersion($package), 'v');
    if ($reference !== $repository['revision']) {
        $errors[] = sprintf('%s : révision attendue %s, chargée %s', $package, $repository['revision'], $reference);
    }
    if (($repository['version'] ?? null) !== $version) {
        $errors[] = sprintf('%s : version attendue %s, chargée %s', $package, $repository['version'] ?? '(aucune)', $version);
    }
    $packages[] = ['package' => $package, 'version' => $version, 'reference' => $reference];
}

// Sans réseau, la résolution DNS échoue et gethostbyname rend le nom tel quel.
$network = gethostbyname('repo.packagist.org') === 'repo.packagist.org' ? 'none' : 'available';

echo json_encode([
    'php_version' => PHP_VERSION,
    'network' => $network,
    'classes' => $classes,
    'packages' => $packages,
    'errors' => $errors,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

foreach ($errors as $error) {
    fwrite(STDERR, "écart : $error\n");
}
exit($errors === [] ? 0 : 1);
