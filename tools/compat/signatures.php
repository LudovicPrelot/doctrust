<?php

// Inventaire de compatibilité PHP (docs/compatibilite-php.md § K1.1 points 2 et 3).
// Lancé par tools/compat/signatures.sh dans un conteneur sans réseau, à côté du
// vendor/ installé depuis tools/compat/reference/composer.lock.
//
//   php signatures.php files <sources.json>
//   php signatures.php surface <sources.json> <file-map.json>
//   php signatures.php symbols <fichier.php>...
//
// files : inventaire par fichier de src/ pour doctrine/orm et doctrine/dbal,
// obtenu par tokens (PhpToken) sans charger aucune classe Doctrine. Chaque
// entrée donne paquet, commit, chemin, SHA-256, cible Rust miroir, façade PHP,
// symboles déclarés, statut et tests. Sortie JSON déterministe sur stdout.
// surface : API publique et protégée de chaque classe, interface, trait et enum
// de file-map.json, relevée par ReflectionClass dans un processus enfant par
// symbole (mode reflect) ; un symbole qui ne se charge pas est listé dans
// unloadable avec son erreur. resolved_files liste les fichiers effectivement
// chargés. symbols : extraction seule, sans vendor (tests).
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

/**
 * Fichiers de src/ : sources PHP, ou (resources) ressources conservées, c'est-à-dire
 * tout fichier non PHP de src/ et les schémas XSD à la racine du paquet.
 *
 * @return list<string> chemins relatifs au paquet, triés octet par octet
 */
function phpFiles(string $root, bool $resources = false): array
{
    $files = [];
    $iterator = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root . '/src', FilesystemIterator::SKIP_DOTS));
    foreach ($iterator as $file) {
        if ($file->isFile() && str_ends_with($file->getFilename(), '.php') !== $resources) {
            $files[] = substr($file->getPathname(), strlen($root) + 1);
        }
    }
    if ($resources) {
        foreach (glob($root . '/*.xsd') ?: [] as $file) {
            $files[] = basename($file);
        }
    }
    sort($files, SORT_STRING);

    return $files;
}

/**
 * Chemin public d'une ressource conservée : l'espace de noms cible d'un schéma XSD,
 * que les fichiers de mapping des applications référencent.
 */
function publicPath(string $path, string $content): string
{
    if (str_ends_with($path, '.xsd') && preg_match('/\btargetNamespace="([^"]+)"/', $content, $match) === 1) {
        return $match[1];
    }
    fail("$path : ressource sans chemin public connu, à déclarer dans signatures.php", 1);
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

/** Valeur par défaut ou de constante, écrite comme une expression PHP stable. */
function export(mixed $value): string
{
    return match (true) {
        $value === null => 'null',
        $value instanceof UnitEnum => $value::class . '::' . $value->name,
        is_object($value) => 'new ' . $value::class,
        is_array($value) && $value === [] => '[]',
        is_array($value) => '[' . implode(', ', array_map(
            static fn (mixed $k, mixed $v): string => (array_is_list($value) ? '' : export($k) . ' => ') . export($v),
            array_keys($value),
            $value,
        )) . ']',
        default => var_export($value, true),
    };
}

function visibility(ReflectionMethod|ReflectionProperty|ReflectionClassConstant $member): string
{
    return $member->isPublic() ? 'public' : ($member->isProtected() ? 'protected' : 'private');
}

/** @return array<string, mixed> */
function describeParameter(ReflectionParameter $parameter): array
{
    $default = null;
    $constant = null;
    if ($parameter->isDefaultValueAvailable()) {
        // Valeur résolue (self::X compris) ; le nom de la constante à part.
        $default = export($parameter->getDefaultValue());
        $constant = $parameter->isDefaultValueConstant() ? $parameter->getDefaultValueConstantName() : null;
    }

    return [
        'name' => $parameter->getName(),
        'type' => $parameter->hasType() ? (string) $parameter->getType() : null,
        'optional' => $parameter->isOptional(),
        'default' => $default,
        'default_constant' => $constant,
        'by_ref' => $parameter->isPassedByReference(),
        'variadic' => $parameter->isVariadic(),
        'promoted' => $parameter->isPromoted(),
    ];
}

/**
 * Surface publique et protégée déclarée par une classe : les membres hérités
 * sont relevés chez leur classe déclarante.
 *
 * @return array<string, mixed>
 */
function describeClass(ReflectionClass $class, string $root): array
{
    $name = $class->getName();
    $own = static fn (ReflectionMethod|ReflectionProperty|ReflectionClassConstant $m): bool =>
        !$m->isPrivate() && $m->getDeclaringClass()->getName() === $name;
    $kind = $class->isEnum() ? 'enum' : ($class->isInterface() ? 'interface' : ($class->isTrait() ? 'trait' : 'class'));
    $interfaces = $class->getInterfaceNames();
    sort($interfaces, SORT_STRING);
    $enum = $class->isEnum() ? new ReflectionEnum($name) : null;

    $constants = [];
    foreach (array_filter($class->getReflectionConstants(), $own) as $constant) {
        if ($constant->isEnumCase()) {
            continue;
        }
        $constants[] = [
            'name' => $constant->getName(),
            'visibility' => visibility($constant),
            'final' => $constant->isFinal(),
            'type' => $constant->hasType() ? (string) $constant->getType() : null,
            'value' => export($constant->getValue()),
        ];
    }

    $properties = [];
    foreach (array_filter($class->getProperties(), $own) as $property) {
        $properties[] = [
            'name' => $property->getName(),
            'visibility' => visibility($property),
            'static' => $property->isStatic(),
            'readonly' => $property->isReadOnly(),
            'type' => $property->hasType() ? (string) $property->getType() : null,
        ];
    }

    $methods = [];
    foreach (array_filter($class->getMethods(), $own) as $method) {
        $return = $method->getReturnType();
        $methods[] = [
            'name' => $method->getName(),
            'visibility' => visibility($method),
            'static' => $method->isStatic(),
            'abstract' => $method->isAbstract(),
            'final' => $method->isFinal(),
            'by_ref_return' => $method->returnsReference(),
            'return_type' => $return === null ? null : (string) $return,
            'parameters' => array_map('describeParameter', $method->getParameters()),
        ];
    }

    // Le constructeur figure quelle que soit sa visibilité : privé, il interdit « new ».
    $constructor = $class->getConstructor();

    $file = (string) realpath((string) $class->getFileName());

    return [
        'name' => $name,
        'kind' => $kind,
        'file' => str_starts_with($file, $root . '/') ? substr($file, strlen($root) + 1) : $file,
        'parent' => $class->getParentClass() ? $class->getParentClass()->getName() : null,
        'interfaces' => $interfaces,
        'traits' => $class->getTraitNames(),
        'final' => $class->isFinal(),
        'constructor' => $constructor === null ? null : [
            'declaring_class' => $constructor->getDeclaringClass()->getName(),
            'visibility' => visibility($constructor),
        ],
        'abstract' => $kind === 'class' && $class->isAbstract(),
        'readonly' => $class->isReadOnly(),
        'enum_backing_type' => $enum?->getBackingType() === null ? null : (string) $enum->getBackingType(),
        'cases' => $enum === null ? [] : array_map(
            static fn (ReflectionEnumUnitCase $c): array => [
                'name' => $c->getName(),
                'value' => $c instanceof ReflectionEnumBackedCase ? export($c->getBackingValue()) : null,
            ],
            $enum->getCases(),
        ),
        'constants' => $constants,
        'properties' => $properties,
        'methods' => $methods,
    ];
}

// reflect : processus enfant, une classe par processus. Une classe qui ne se
// charge pas (dépendance facultative absente) peut finir en erreur fatale :
// l'isoler empêche qu'elle interrompe l'inventaire.
if ($argc === 4 && $argv[1] === 'reflect') {
    require __DIR__ . '/vendor/autoload.php';
    $name = $argv[2];
    if (!class_exists($name) && !interface_exists($name) && !trait_exists($name)) {
        fail("$name : symbole introuvable par l'autoload", 3);
    }
    $described = describeClass(new ReflectionClass($name), $argv[3]);
    $vendor = __DIR__ . '/vendor/';
    $loaded = array_values(array_filter(
        array_map(static fn (string $f): string => str_replace($vendor, 'vendor/', $f), get_included_files()),
        static fn (string $f): bool => str_starts_with($f, 'vendor/') && !str_starts_with($f, 'vendor/composer/') && $f !== 'vendor/autoload.php',
    ));
    $userland = static fn (string $n): bool => !(new ReflectionClass($n))->isInternal();
    $symbols = array_values(array_filter(array_merge(get_declared_classes(), get_declared_interfaces(), get_declared_traits()), $userland));
    echo json_encode(['class' => $described, 'loaded_files' => $loaded, 'loaded_symbols' => $symbols], JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
    exit(0);
}

$mode = $argv[1] ?? '';
if (!(($mode === 'files' && ($argc === 3 || $argc === 4)) || ($mode === 'surface' && $argc === 4)) || !is_file($argv[2])) {
    fail('usage : php signatures.php files <sources.json> [<file-map.json>] | surface <sources.json> <file-map.json> | symbols <fichier.php>...', 2);
}

require __DIR__ . '/vendor/autoload.php';

$sources = json_decode((string) file_get_contents($argv[2]), true, flags: JSON_THROW_ON_ERROR);
$expectedPhp = $sources['reference_combination']['php'] ?? null;
if (PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION !== $expectedPhp) {
    fail(sprintf('php : version attendue %s, exécutée %s', $expectedPhp ?? '(absente)', PHP_VERSION), 1);
}
$revisions = array_column($sources['repositories'], 'revision', 'package');

$packages = [];
$roots = [];
foreach (PACKAGES as $package) {
    $commit = (string) InstalledVersions::getReference($package);
    if ($commit !== ($revisions[$package] ?? null)) {
        fail(sprintf('%s : révision attendue %s, installée %s', $package, $revisions[$package] ?? '(absente)', $commit), 1);
    }
    $packages[] = ['package' => $package, 'version' => InstalledVersions::getPrettyVersion($package), 'commit' => $commit];
    $roots[$package] = (string) realpath((string) InstalledVersions::getInstallPath($package));
}
$json = JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR;

if ($mode === 'files') {
    // Statut, tests et façade sont tenus à la main dans le manifeste versionné : ils
    // sont reconduits pour une source inchangée. Une empreinte différente ramène
    // l'entrée à pending (la parité d'une autre source n'est pas acquise) en
    // gardant ses tests, qui restent à rejouer.
    // Les fichiers propres au projet (project_files) ne viennent d'aucune source : ils
    // sont reconduits tels quels.
    // La répartition des pilotes par crate (driver_crates, docs/moteur-rust.md § R3.1)
    // est tenue à la main elle aussi : reconduite, elle fixe la crate des sources
    // qu'elle couvre (plus long préfixe), chemin relatif conservé.
    $previous = [];
    $projectFiles = [];
    $driverCrates = [];
    if ($argc === 4) {
        is_file($argv[3]) || fail("$argv[3] introuvable", 2);
        $old = json_decode((string) file_get_contents($argv[3]), true, flags: JSON_THROW_ON_ERROR);
        foreach ([...$old['files'] ?? [], ...$old['resources'] ?? []] as $entry) {
            $previous[$entry['package'] . ' ' . $entry['path']] = $entry;
        }
        $projectFiles = $old['project_files'] ?? [];
        $driverCrates = $old['driver_crates'] ?? [];
    }
    $crateOf = static function (string $package, string $path) use ($driverCrates): string {
        $crate = substr($package, strlen('doctrine/'));
        $longest = -1;
        foreach ($driverCrates as $driver) {
            $prefix = (string) ($driver['prefix'] ?? '');
            if (($driver['package'] ?? null) === $package && preg_match('#^src/([A-Za-z0-9_]+/)+$#', $prefix) === 1 && str_starts_with($path, $prefix)
                && strlen($prefix) > $longest) {
                $crate = (string) $driver['crate'];
                $longest = strlen($prefix);
            }
        }

        return $crate;
    };
    $curated = static function (array $entry) use ($previous): array {
        $old = $previous[$entry['package'] . ' ' . $entry['path']] ?? null;
        if ($old !== null) {
            if (array_key_exists('php_facade', $entry)) {
                $entry['php_facade'] = $old['php_facade'] ?? null;
            }
            $entry['status'] = $old['sha256'] === $entry['sha256'] ? $old['status'] : 'pending';
            $entry['tests'] = $old['tests'] ?? [];
        }

        return $entry;
    };

    $entries = [];
    $resources = [];
    foreach ($packages as ['package' => $package, 'commit' => $commit]) {
        $codes = [];
        foreach (phpFiles($roots[$package]) as $path) {
            $code = $codes[$path] = (string) file_get_contents($roots[$package] . '/' . $path);
            $entries[] = $curated([
                'package' => $package,
                'commit' => $commit,
                'path' => $path,
                'sha256' => hash('sha256', $code),
                'rust_target' => 'crates/' . $crateOf($package, $path) . '/' . substr($path, 0, -4) . '.rs',
                'php_facade' => null,
                'symbols' => declaredSymbols($code),
                'status' => 'pending',
                'tests' => [],
            ]);
        }
        foreach (phpFiles($roots[$package], resources: true) as $path) {
            $content = (string) file_get_contents($roots[$package] . '/' . $path);
            $resources[] = $curated([
                'package' => $package,
                'commit' => $commit,
                'path' => $path,
                'sha256' => hash('sha256', $content),
                'rust_target' => 'crates/' . $crateOf($package, $path) . '/' . $path,
                'public_path' => publicPath($path, $content),
                'used_by' => array_keys(array_filter($codes, static fn (string $code): bool => str_contains($code, basename($path)))),
                'status' => 'pending',
                'tests' => [],
            ]);
        }
    }

    echo json_encode([
        'schema_version' => 2,
        'generator' => 'tools/compat/signatures.sh files',
        'php' => $expectedPhp,
        'statuses' => [
            'pending' => 'source inventoriée, pas encore portée',
            'ported' => 'cible Rust présente, parité non démontrée',
            'parity' => 'parité confirmée par des tests nommés dans tests',
        ],
        'tests' => 'liste de {rust: crates/<paquet>/{src,tests}/….rs::<test>, upstream: tests/….php::<méthode>} ; règles : tools/compat/file-map-rules.jq',
        'packages' => $packages,
        'files' => $entries,
        'resources' => $resources,
        'project_files' => $projectFiles,
        'driver_crates' => $driverCrates,
    ], $json), "\n";
    exit(0);
}

// surface : chaque classe, interface, trait et enum de file-map.json est relevé
// par réflexion dans son propre processus, avec l'autoload de référence.
is_file($argv[3]) || fail("$argv[3] introuvable", 2);
$map = json_decode((string) file_get_contents($argv[3]), true, flags: JSON_THROW_ON_ERROR);
($map['packages'] ?? null) === $packages
    || fail('file-map.json : paquets ou commits différents de sources.json (régénérer file-map)', 1);
$targets = [];
foreach ($map['files'] as $file) {
    foreach ($file['symbols'] as $symbol) {
        if ($symbol['kind'] !== 'function') {
            $targets[$symbol['name']] = $file['package'];
        }
    }
}
ksort($targets, SORT_STRING);

$classes = [];
$unloadable = [];
$resolved = [];
$loadedSymbols = [];
foreach ($targets as $name => $package) {
    $process = proc_open(
        [PHP_BINARY, '-d', 'display_errors=stderr', '-d', 'log_errors=0', __FILE__, 'reflect', $name, $roots[$package]],
        [0 => ['file', '/dev/null', 'r'], 1 => ['pipe', 'w'], 2 => $stderr = tmpfile()],
        $pipes,
    );
    $process !== false || fail("$name : processus enfant impossible", 2);
    $out = (string) stream_get_contents($pipes[1]);
    fclose($pipes[1]);
    $code = proc_close($process);
    // stderr va dans un fichier : un enfant bavard ne peut pas bloquer la lecture de stdout.
    rewind($stderr);
    $err = (string) stream_get_contents($stderr);
    fclose($stderr);
    if ($code === 0 && trim($err) !== '') {
        fail("$name : message inattendu à la réflexion : " . trim($err), 1);
    }
    if ($code !== 0) {
        $lines = array_values(array_filter(array_map('trim', explode("\n", $err))));
        $unloadable[] = ['name' => $name, 'package' => $package, 'exit_code' => $code, 'error' => end($lines) ?: "code $code sans message"];
        continue;
    }
    $result = json_decode($out, true, flags: JSON_THROW_ON_ERROR);
    $classes[] = ['package' => $package] + $result['class'];
    foreach ($result['loaded_files'] as $loaded) {
        $resolved[$loaded] = true;
    }
    foreach ($result['loaded_symbols'] as $symbol) {
        $loadedSymbols[$symbol] = true;
    }
}
$resolved = array_keys($resolved);
sort($resolved, SORT_STRING);
$loadedSymbols = array_keys($loadedSymbols);
sort($loadedSymbols, SORT_STRING);

echo json_encode([
    'schema_version' => 1,
    'generator' => 'tools/compat/signatures.sh surface',
    'php' => $expectedPhp,
    'packages' => $packages,
    'scope' => 'membres publics et protégés déclarés par chaque symbole ; les membres hérités figurent chez leur classe déclarante',
    'classes' => $classes,
    'unloadable' => $unloadable,
    'resolved_files' => $resolved,
    'loaded_symbols' => $loadedSymbols,
], $json), "\n";
