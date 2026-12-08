<?php

// Inventaire de compatibilité PHP (docs/compatibilite-php.md § K1.1 points 2 et 3).
// Lancé par tools/compat/signatures.sh dans un conteneur sans réseau, à côté du
// vendor/ installé depuis tools/compat/reference/composer.lock.
//
//   php signatures.php files <sources.json>
//   php signatures.php symbols <fichier.php>...
//
// files : inventaire par fichier de src/ pour doctrine/orm et doctrine/dbal,
// obtenu par tokens (PhpToken) sans charger aucune classe Doctrine. Chaque
// entrée donne paquet, commit, chemin, SHA-256, cible Rust miroir, façade PHP,
// symboles déclarés, statut et tests. Sortie JSON déterministe sur stdout.
//
// Rend 1 si la version de PHP ou une révision installée diffère de sources.json,
// 2 en usage invalide.

declare(strict_types=1);

use Composer\InstalledVersions;

const PACKAGES = ['doctrine/orm', 'doctrine/dbal'];

function fail(string $message, int $code): never
{
    fwrite(STDERR, "signatures.php: $message\n");
    exit($code);
}

/**
 * Symboles déclarés par un fichier, sans l'exécuter : classes, interfaces,
 * traits, enums et fonctions nommées hors corps de classe (conditionnelles
 * comprises), avec leur nom qualifié. Une pile distingue les accolades d'un
 * corps de classe (anonyme comprise) des autres blocs ; « namespace { »
 * revient à l'espace global.
 *
 * @return list<array{kind: string, name: string}>
 */
function declaredSymbols(string $code): array
{
    $tokens = array_values(array_filter(
        PhpToken::tokenize($code),
        static fn (PhpToken $t): bool => !$t->isIgnorable(),
    ));
    $kinds = [T_CLASS => 'class', T_INTERFACE => 'interface', T_TRAIT => 'trait', T_ENUM => 'enum'];
    $namespace = '';
    $braces = [];
    $classHeader = false;
    $symbols = [];
    $count = count($tokens);
    for ($i = 0; $i < $count; $i++) {
        $token = $tokens[$i];
        $previous = $tokens[$i - 1] ?? null;
        $next = $tokens[$i + 1] ?? null;
        if ($token->is(T_NAMESPACE) && $next !== null) {
            if ($next->is([T_STRING, T_NAME_QUALIFIED])) {
                $namespace = $next->text;
            } elseif ($next->text === '{') {
                $namespace = '';
            }
            continue;
        }
        if ($token->text === '{' || $token->is([T_CURLY_OPEN, T_DOLLAR_OPEN_CURLY_BRACES])) {
            $braces[] = $classHeader && $token->text === '{' ? 'class' : 'block';
            $classHeader = false;
            continue;
        }
        if ($token->text === '}') {
            array_pop($braces);
            continue;
        }
        if ($token->is(array_keys($kinds))) {
            // « Foo::class » et l'argument nommé « class: » ne déclarent rien.
            if ($previous?->is(T_DOUBLE_COLON) || $next?->text === ':') {
                continue;
            }
            // Toute déclaration de classe, anonyme comprise, ouvre un corps de classe.
            $classHeader = true;
            if (!$previous?->is(T_NEW) && $next !== null && $next->is(T_STRING)) {
                $symbols[] = ['kind' => $kinds[$token->id], 'name' => ltrim($namespace . '\\' . $next->text, '\\')];
            }
            continue;
        }
        // Hors corps de classe, une fonction nommée est globale ; « use function f; » importe.
        if ($token->is(T_FUNCTION) && end($braces) !== 'class' && !$previous?->is(T_USE)) {
            $name = $next?->text === '&' ? ($tokens[$i + 2] ?? null) : $next;
            if ($name !== null && $name->is(T_STRING)) {
                $symbols[] = ['kind' => 'function', 'name' => ltrim($namespace . '\\' . $name->text, '\\')];
            }
        }
    }

    return $symbols;
}

/** @return list<string> chemins relatifs au paquet, triés octet par octet */
function phpFiles(string $root): array
{
    $files = [];
    $iterator = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root . '/src', FilesystemIterator::SKIP_DOTS));
    foreach ($iterator as $file) {
        if ($file->isFile() && str_ends_with($file->getFilename(), '.php')) {
            $files[] = substr($file->getPathname(), strlen($root) + 1);
        }
    }
    sort($files, SORT_STRING);

    return $files;
}

// symbols : symboles déclarés par des fichiers donnés, sans vendor (tests de l'extraction).
if ($argc >= 3 && $argv[1] === 'symbols') {
    $result = [];
    foreach (array_slice($argv, 2) as $file) {
        is_file($file) || fail("$file introuvable", 2);
        $result[basename($file)] = declaredSymbols((string) file_get_contents($file));
    }
    echo json_encode($result, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR), "\n";
    exit(0);
}

if ($argc !== 3 || $argv[1] !== 'files' || !is_file($argv[2])) {
    fail('usage : php signatures.php files <sources.json> | symbols <fichier.php>...', 2);
}

require __DIR__ . '/vendor/autoload.php';

$sources = json_decode((string) file_get_contents($argv[2]), true, flags: JSON_THROW_ON_ERROR);
$expectedPhp = $sources['reference_combination']['php'] ?? null;
if (PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION !== $expectedPhp) {
    fail(sprintf('php : version attendue %s, exécutée %s', $expectedPhp ?? '(absente)', PHP_VERSION), 1);
}
$revisions = array_column($sources['repositories'], 'revision', 'package');

$packages = [];
$entries = [];
foreach (PACKAGES as $package) {
    $commit = (string) InstalledVersions::getReference($package);
    if ($commit !== ($revisions[$package] ?? null)) {
        fail(sprintf('%s : révision attendue %s, installée %s', $package, $revisions[$package] ?? '(absente)', $commit), 1);
    }
    $packages[] = ['package' => $package, 'version' => InstalledVersions::getPrettyVersion($package), 'commit' => $commit];
    $root = (string) realpath((string) InstalledVersions::getInstallPath($package));
    $crate = substr($package, strlen('doctrine/'));
    foreach (phpFiles($root) as $path) {
        $code = (string) file_get_contents($root . '/' . $path);
        $entries[] = [
            'package' => $package,
            'commit' => $commit,
            'path' => $path,
            'sha256' => hash('sha256', $code),
            'rust_target' => 'crates/' . $crate . '/' . substr($path, 0, -4) . '.rs',
            'php_facade' => null,
            'symbols' => declaredSymbols($code),
            'status' => 'pending',
            'tests' => [],
        ];
    }
}

echo json_encode([
    'schema_version' => 1,
    'generator' => 'tools/compat/signatures.sh files',
    'php' => $expectedPhp,
    'statuses' => [
        'pending' => 'source inventoriée, pas encore portée',
        'ported' => 'cible Rust présente, parité non démontrée',
        'parity' => 'parité confirmée par des tests nommés dans tests',
    ],
    'packages' => $packages,
    'files' => $entries,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
