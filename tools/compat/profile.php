<?php

// Profil d'application (docs/compatibilite-php.md § K1.1 point 2 et « Fini »).
// Lancé par tools/compat/profile.sh dans php:8.4-cli sans réseau, à côté du
// vendor/ de la combinaison de référence, l'application montée en lecture seule
// sous app/ (src/, tests/, migrations/, config/packages/doctrine.yaml et
// messenger.yaml, composer.json et composer.lock seulement : jamais de .env).
//
//   php profile.php <sources.json> <surface.json> <scénarios.json> <nom> <commit> <modifié>
//
// Relève par tokens (PhpToken) les symboles Doctrine (Doctrine\ et
// Symfony\Bridge\Doctrine\) référencés par l'application, puis les méthodes
// appelées, résolues dans cet ordre :
//   new X(...)                     → X::__construct                    (match « new »)
//   X::m(), parent::m()            → classe nommée ou parent            (« static »)
//   $this->m(), self::m(), $this->p->m() avec p typée, $x->m() avec $x
//   paramètre typé, catch ou $x = new T(...) → ce type                 (« typed_property »)
//   a(...)->m(), ou $x->m() après $x = a(...); → types de retour de a (« return_type »)
//   autre ->m()                    → par nom, sur les types Doctrine joignables du
//                                    fichier (références, ancêtres des classes de
//                                    l'application, types de retour)  (« by_name »)
// Une méthode que la classe de l'application déclare elle-même n'est pas prêtée
// à Doctrine ; un receveur d'une bibliothèque tierce non Doctrine est ignoré.
// Les classes de l'application sont suivies jusqu'à leurs ancêtres Doctrine
// (XRepository → ServiceEntityRepository → EntityRepository). Les méthodes
// protégées comptent quand la classe appelante hérite du symbole.
// Un symbole ou une méthode Doctrine\ORM\ ou Doctrine\DBAL\ absent de
// surface.json va dans gaps. Sortie JSON déterministe sur stdout ; rend 1 si
// PHP n'est pas à la version attendue ou si aucun moteur n'est identifiable,
// 2 en usage invalide.

declare(strict_types=1);

use Composer\InstalledVersions;

const DOCTRINE_PREFIXES = ['Doctrine\\', 'Symfony\\Bridge\\Doctrine\\'];
const SURFACE_PREFIXES = ['Doctrine\\ORM\\', 'Doctrine\\DBAL\\'];
const SCANNED = ['src', 'tests', 'migrations'];

function fail(string $message, int $code): never
{
    fwrite(STDERR, "profile.php: $message\n");
    exit($code);
}

function hasPrefix(string $name, array $prefixes): bool
{
    foreach ($prefixes as $prefix) {
        if (str_starts_with($name, $prefix)) {
            return true;
        }
    }

    return false;
}

/** @return list<string> fichiers PHP sous $dir, relatifs à $base, triés */
function phpFilesUnder(string $base, string $dir): array
{
    if (!is_dir("$base/$dir")) {
        return [];
    }
    $files = [];
    foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator("$base/$dir", FilesystemIterator::SKIP_DOTS)) as $file) {
        if ($file->isFile() && str_ends_with($file->getFilename(), '.php')) {
            $files[] = substr($file->getPathname(), strlen($base) + 1);
        }
    }
    sort($files, SORT_STRING);

    return $files;
}

/**
 * Imports de classes d'une instruction « use » d'espace de noms.
 *
 * @param list<PhpToken> $statement tokens entre « use » et « ; »
 * @return array<string, string> alias en minuscules => nom qualifié
 */
function parseUse(array $statement): array
{
    if ($statement !== [] && $statement[0]->is([T_FUNCTION, T_CONST])) {
        return [];
    }
    $text = implode(' ', array_map(static fn (PhpToken $t): string => $t->text, $statement));
    $text = (string) preg_replace('/\s*\\\\\s*/', '\\', $text);
    $prefix = '';
    if (preg_match('/^(.*?)\\\\?\s*\{(.*)\}\s*$/s', $text, $group) === 1) {
        $prefix = trim($group[1], '\\ ') . '\\';
        $text = $group[2];
    }
    $aliases = [];
    foreach (explode(',', $text) as $item) {
        $parts = preg_split('/\s+as\s+/i', trim($item));
        $name = ltrim($prefix . trim($parts[0]), '\\');
        if ($name === '') {
            continue;
        }
        $alias = isset($parts[1]) ? trim($parts[1]) : substr($name, (int) strrpos('\\' . $name, '\\'));
        $aliases[strtolower($alias)] = $name;
    }

    return $aliases;
}

/**
 * Lecture d'un fichier par tokens : références qualifiées, classes déclarées
 * (parent et méthodes propres), appels de méthodes et leur receveur.
 *
 * Receveur d'un appel : ['type' => nom de classe], ['call' => indice de l'appel
 * dont il chaîne le résultat] ou null (inconnu). op vaut new, static, this
 * ($this->m() ou self::/static::) ou instance.
 *
 * @return array{refs: array<string, array<string, true>>, classes: array<string, ?string>,
 *               own_methods: array<string, array<string, true>>,
 *               calls: list<array{op: string, receiver: ?array, name: string, caller: ?string}>}
 */
function scanFile(string $code): array
{
    $tokens = array_values(array_filter(PhpToken::tokenize($code), static fn (PhpToken $t): bool => !$t->isIgnorable()));
    $count = count($tokens);
    $namespace = '';
    $aliases = [];
    $refs = [];
    $classes = [];     // classe => parent
    $ownMethods = [];  // classe => [méthode en minuscules => true]
    $props = [];       // classe => [propriété => type]
    $vars = [];        // $variable => type (paramètre typé, catch, $x = new T)
    $varCalls = [];    // $variable => indice de l'appel dont elle reçoit le résultat ($x = a(...);)
    $assign = null;    // variable affectée par l'instruction en cours
    $calls = [];
    $callAt = [];      // indice du token nom de méthode => indice de l'appel
    $braces = [];      // pile : 'ns', 'class:<nom>', 'block'
    $pending = null;   // 'ns' ou 'class:<nom>' en attente de son « { »
    $attribute = 0;

    $resolve = static function (string $text, bool $isFullyQualified = false) use (&$aliases, &$namespace): string {
        if ($isFullyQualified) {
            return ltrim($text, '\\');
        }
        $parts = explode('\\', $text, 2);
        $key = strtolower($parts[0]);
        if (isset($aliases[$key])) {
            return $aliases[$key] . (isset($parts[1]) ? '\\' . $parts[1] : '');
        }

        return ltrim($namespace . '\\' . $text, '\\');
    };
    $isName = static fn (?PhpToken $t): bool => $t !== null && $t->is([T_STRING, T_NAME_QUALIFIED, T_NAME_FULLY_QUALIFIED]);
    $typeOf = static fn (PhpToken $t): string => $resolve($t->text, $t->is(T_NAME_FULLY_QUALIFIED));
    $currentClass = static function () use (&$braces): ?string {
        for ($k = count($braces) - 1; $k >= 0; $k--) {
            if (str_starts_with($braces[$k], 'class:')) {
                return substr($braces[$k], 6);
            }
        }

        return null;
    };
    $inClassBody = static function () use (&$braces): bool {
        return $braces !== [] && str_starts_with((string) end($braces), 'class:');
    };

    for ($i = 0; $i < $count; $i++) {
        $token = $tokens[$i];
        $previous = $tokens[$i - 1] ?? null;
        $next = $tokens[$i + 1] ?? null;
        $class = $currentClass();

        if ($token->is(T_NAMESPACE) && $next !== null && $next->is([T_STRING, T_NAME_QUALIFIED])) {
            $namespace = $next->text;
            $pending = ($tokens[$i + 2] ?? null)?->text === '{' ? 'ns' : null;
            $i++;
            continue;
        }
        if ($token->is(T_NAMESPACE) && $next?->text === '{') {
            $namespace = '';
            $pending = 'ns';
            continue;
        }
        // « use » d'espace de noms (hors corps de classe et hors closure « ) use ( »).
        if ($token->is(T_USE) && $class === null && $previous?->text !== ')') {
            $statement = [];
            for ($i++; $i < $count && $tokens[$i]->text !== ';'; $i++) {
                $statement[] = $tokens[$i];
            }
            $aliases += parseUse($statement);
            continue;
        }
        if ($token->is(T_ATTRIBUTE)) {
            $attribute = 1;
            continue;
        }
        if ($attribute > 0 && $token->text === '[') {
            $attribute++;
        } elseif ($attribute > 0 && $token->text === ']') {
            $attribute--;
        }
        if ($token->text === '{' || $token->is([T_CURLY_OPEN, T_DOLLAR_OPEN_CURLY_BRACES])) {
            $braces[] = $token->text === '{' && $pending !== null ? $pending : 'block';
            $pending = null;
            continue;
        }
        if ($token->text === '}') {
            array_pop($braces);
            continue;
        }
        // Fin d'instruction « $x = ...a(...); » : $x reçoit le résultat de a.
        if ($token->text === ';') {
            if ($assign !== null && $previous?->text === ')') {
                for ($j = $i - 1, $depth = 0; $j >= 0; $j--) {
                    $depth += $tokens[$j]->text === ')' ? 1 : ($tokens[$j]->text === '(' ? -1 : 0);
                    if ($depth === 0) {
                        break;
                    }
                }
                if (isset($callAt[$j - 1])) {
                    unset($vars[$assign]);
                    $varCalls[$assign] = $callAt[$j - 1];
                }
            }
            $assign = null;
        }
        if ($token->is(T_VARIABLE) && $next?->text === '=' && in_array($previous?->text, [';', '{', '}'], true)) {
            $assign = $token->text;
        }
        // Déclaration de classe (toutes celles du fichier) et de son parent.
        if ($token->is([T_CLASS, T_INTERFACE, T_TRAIT, T_ENUM]) && !$previous?->is([T_DOUBLE_COLON, T_NEW]) && $next?->is(T_STRING)) {
            $declared = ltrim($namespace . '\\' . $next->text, '\\');
            $classes[$declared] = ($tokens[$i + 2] ?? null)?->is(T_EXTENDS) && $isName($tokens[$i + 3] ?? null)
                ? $typeOf($tokens[$i + 3]) : null;
            $pending = 'class:' . $declared;
            $i++;
            continue;
        }
        // Méthode déclarée par la classe de l'application.
        if ($token->is(T_FUNCTION) && $class !== null && $inClassBody()) {
            $nameToken = $next?->text === '&' ? ($tokens[$i + 2] ?? null) : $next;
            if ($nameToken?->is(T_STRING)) {
                $ownMethods[$class][strtolower($nameToken->text)] = true;
            }
        }
        // Variable typée : propriété (déclarée ou promue, précédée d'un modificateur)
        // ou paramètre / catch (sinon).
        if ($token->is(T_VARIABLE) && $isName($previous)) {
            $k = $i - 2;
            if (($tokens[$k] ?? null)?->text === '?') {
                $k--;
            }
            $modifier = ($tokens[$k] ?? null)?->is([T_PRIVATE, T_PROTECTED, T_PUBLIC, T_READONLY, T_VAR, T_STATIC]) ?? false;
            if ($modifier && $class !== null) {
                $props[$class][substr($token->text, 1)] = $typeOf($previous);
            } else {
                $vars[$token->text] = $typeOf($previous);
            }
        }
        // Variable locale initialisée par new : $x = new Type(.
        if ($token->is(T_VARIABLE) && $next?->text === '=' && ($tokens[$i + 2] ?? null)?->is(T_NEW) && $isName($tokens[$i + 3] ?? null)) {
            $vars[$token->text] = $typeOf($tokens[$i + 3]);
            unset($varCalls[$token->text]);
            $assign = null;
        }
        // Appels.
        if ($token->is(T_NEW) && $isName($next)) {
            $calls[] = ['op' => 'new', 'receiver' => ['type' => $typeOf($next)], 'name' => '__construct', 'caller' => $class];
        }
        if ($token->is(T_DOUBLE_COLON) && $next?->is(T_STRING) && ($tokens[$i + 2] ?? null)?->text === '(') {
            $lower = strtolower((string) $previous?->text);
            [$op, $type] = match (true) {
                in_array($lower, ['self', 'static'], true) => ['this', $class],
                $lower === 'parent' => ['static', $class !== null ? $classes[$class] ?? null : null],
                $isName($previous) => ['static', $typeOf($previous)],
                default => ['static', null],
            };
            $callAt[$i + 1] = count($calls);
            $calls[] = ['op' => $op, 'receiver' => $type !== null ? ['type' => $type] : null, 'name' => $next->text, 'caller' => $class];
        }
        if ($token->is([T_OBJECT_OPERATOR, T_NULLSAFE_OBJECT_OPERATOR]) && $next?->is(T_STRING) && ($tokens[$i + 2] ?? null)?->text === '(') {
            $op = 'instance';
            $receiver = null;
            if ($previous?->is(T_STRING) && ($tokens[$i - 2] ?? null)?->is([T_OBJECT_OPERATOR, T_NULLSAFE_OBJECT_OPERATOR])
                && ($tokens[$i - 3] ?? null)?->text === '$this') {
                $type = $class !== null ? $props[$class][$previous->text] ?? null : null;
                $receiver = $type !== null ? ['type' => $type] : null;
            } elseif ($previous?->text === '$this') {
                $op = 'this';
                $receiver = $class !== null ? ['type' => $class] : null;
            } elseif ($previous?->is(T_VARIABLE)) {
                $receiver = match (true) {
                    isset($vars[$previous->text]) => ['type' => $vars[$previous->text]],
                    isset($varCalls[$previous->text]) => ['call' => $varCalls[$previous->text]],
                    default => null,
                };
            } elseif ($previous?->text === ')') {
                // Chaîne : ->m( après un appel ; on remonte à sa « ( ».
                for ($j = $i - 1, $depth = 0; $j >= 0; $j--) {
                    $depth += $tokens[$j]->text === ')' ? 1 : ($tokens[$j]->text === '(' ? -1 : 0);
                    if ($depth === 0) {
                        break;
                    }
                }
                if (isset($callAt[$j - 1])) {
                    $receiver = ['call' => $callAt[$j - 1]];
                }
            }
            $callAt[$i + 1] = count($calls);
            $calls[] = ['op' => $op, 'receiver' => $receiver, 'name' => $next->text, 'caller' => $class];
        }
        // Références qualifiées (hors membres et arguments nommés).
        if ($previous?->is([T_OBJECT_OPERATOR, T_NULLSAFE_OBJECT_OPERATOR, T_DOUBLE_COLON, T_FUNCTION, T_CONST])
            || !$token->is([T_STRING, T_NAME_QUALIFIED, T_NAME_FULLY_QUALIFIED])) {
            continue;
        }
        if ($token->is(T_STRING) && ($next?->text === ':' && in_array($previous?->text, ['(', ','], true)
            || !isset($aliases[strtolower($token->text)]))) {
            continue;
        }
        $refs[$typeOf($token)][$attribute > 0 ? 'attribute' : 'code'] = true;
    }

    return ['refs' => $refs, 'classes' => $classes, 'own_methods' => $ownMethods, 'calls' => $calls];
}

/** Paquet Composer installé qui contient $file, ou null. */
function packageOf(string $file): ?string
{
    static $roots = null;
    if ($roots === null) {
        $roots = [];
        foreach (InstalledVersions::getInstalledPackages() as $package) {
            $path = InstalledVersions::getInstallPath($package);
            if ($path !== null && ($real = realpath($path)) !== false) {
                $roots[$real . '/'] = $package;
            }
        }
        uksort($roots, static fn (string $a, string $b): int => strlen($b) <=> strlen($a));
    }
    foreach ($roots as $root => $package) {
        if (str_starts_with($file, $root)) {
            return $package;
        }
    }

    return null;
}

function reflect(string $name): ?ReflectionClass
{
    static $cache = [];
    if (!array_key_exists($name, $cache)) {
        try {
            $cache[$name] = (class_exists($name) || interface_exists($name) || trait_exists($name)) ? new ReflectionClass($name) : null;
        } catch (Throwable) {
            // Classe dont une dépendance manque à la combinaison (ex. symfony/form).
            $cache[$name] = null;
        }
    }

    return $cache[$name];
}

/** @return list<string> classes Doctrine nommées dans un type de retour */
function doctrineReturnTypes(ReflectionMethod $method): array
{
    $type = $method->getReturnType();
    $named = $type instanceof ReflectionNamedType ? [$type] : ($type instanceof ReflectionUnionType || $type instanceof ReflectionIntersectionType ? $type->getTypes() : []);
    $out = [];
    foreach ($named as $t) {
        if ($t instanceof ReflectionNamedType && !$t->isBuiltin()) {
            $n = $t->getName() === 'static' || $t->getName() === 'self' ? $method->getDeclaringClass()->getName() : $t->getName();
            if (hasPrefix($n, DOCTRINE_PREFIXES)) {
                $out[] = $n;
            }
        }
    }

    return $out;
}

if ($argc !== 7) {
    fail('usage : php profile.php <sources.json> <surface.json> <scénarios.json> <nom> <commit> <modifié>', 2);
}
[, $sourcesFile, $surfaceFile, $scenariosFile, $appName, $appCommit, $appDirty] = $argv;
require __DIR__ . '/vendor/autoload.php';

$sources = json_decode((string) file_get_contents($sourcesFile), true, flags: JSON_THROW_ON_ERROR);
$expectedPhp = $sources['reference_combination']['php'] ?? null;
if (PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION !== $expectedPhp) {
    fail(sprintf('php : version attendue %s, exécutée %s', $expectedPhp ?? '(absente)', PHP_VERSION), 1);
}
$surface = json_decode((string) file_get_contents($surfaceFile), true, flags: JSON_THROW_ON_ERROR);
$scenarios = json_decode((string) file_get_contents($scenariosFile), true, flags: JSON_THROW_ON_ERROR);
$app = __DIR__ . '/app';

$surfaceClasses = [];
$surfaceMethods = [];
foreach ($surface['classes'] as $surfaceClass) {
    $surfaceClasses[$surfaceClass['name']] = true;
    foreach ($surfaceClass['methods'] as $m) {
        $surfaceMethods[$surfaceClass['name'] . '::' . $m['name']] = true;
    }
}

// Environnement actuel (composer de l'application) et cible (combinaison).
$composer = json_decode((string) file_get_contents("$app/composer.json"), true, flags: JSON_THROW_ON_ERROR);
$lock = json_decode((string) file_get_contents("$app/composer.lock"), true, flags: JSON_THROW_ON_ERROR);
$tracked = ['doctrine/orm', 'doctrine/dbal', 'doctrine/doctrine-bundle', 'doctrine/persistence', 'doctrine/collections',
    'doctrine/migrations', 'doctrine/doctrine-migrations-bundle', 'doctrine/data-fixtures', 'symfony/framework-bundle',
    'symfony/doctrine-bridge', 'symfony/doctrine-messenger'];
$locked = [];
foreach (array_merge($lock['packages'], $lock['packages-dev'] ?? []) as $package) {
    $locked[$package['name']] = ltrim($package['version'], 'v');
}
$current = ['php' => $composer['require']['php'] ?? null];
$target = ['php' => $expectedPhp];
foreach ($tracked as $package) {
    $current[$package] = $locked[$package] ?? null;
    $target[$package] = InstalledVersions::isInstalled($package) ? ltrim((string) InstalledVersions::getPrettyVersion($package), 'v') : null;
}

// Configuration : faits relevés ligne à ligne, sans évaluer les %env()%.
$config = (string) file_get_contents("$app/config/packages/doctrine.yaml");
preg_match_all('/Doctrine\\\\DBAL\\\\Platforms\\\\(\w+)Platform/', $config, $platforms);
$engines = array_values(array_unique(array_map(static fn (string $p): string => strtolower((string) preg_replace('/\d+$/', '', $p)), $platforms[1])));
sort($engines);
$engines !== [] || fail('aucun moteur identifiable dans doctrine.yaml (plateforme nommée attendue)', 1);
preg_match_all('/^\s*class:\s*([\w\\\\]+Filter)\s*$/m', $config, $filters);
preg_match('/^\s*naming_strategy:\s*(\S+)/m', $config, $naming);
preg_match_all('/^\s*type:\s*(attribute|xml|php)\s*$/m', $config, $mappingTypes);
// Transports Messenger : clés de premier niveau sous « transports: », DSN en
// ligne ou sous « dsn: ». Seule la nature du DSN est sortie, jamais sa valeur.
$messengerTransports = [];
$lines = preg_split('/\R/', is_file("$app/config/packages/messenger.yaml") ? (string) file_get_contents("$app/config/packages/messenger.yaml") : '');
$transportsIndent = null;
$childIndent = null;
$transport = null;
foreach ($lines as $line) {
    if (trim($line) === '' || str_starts_with(ltrim($line), '#')) {
        continue;
    }
    $indent = strlen($line) - strlen(ltrim($line));
    if ($transportsIndent === null) {
        if (preg_match('/^\s*transports:\s*$/', $line) === 1) {
            $transportsIndent = $indent;
        }
        continue;
    }
    if ($indent <= $transportsIndent) {
        break;
    }
    $childIndent ??= $indent;
    if ($indent === $childIndent && preg_match('/^\s*([\w-]+):\s*(.*)$/', $line, $m) === 1) {
        $transport = $m[1];
        $messengerTransports[$transport] = $m[2] !== '' ? $m[2] : null;
    } elseif ($transport !== null && preg_match('/^\s*dsn:\s*(.+)$/', $line, $m) === 1) {
        $messengerTransports[$transport] = $m[1];
    }
}
$messengerOut = [];
foreach ($messengerTransports as $transportName => $dsn) {
    $dsn = trim((string) $dsn, " '\"");
    $messengerOut[] = ['name' => $transportName, 'dsn_kind' => match (true) {
        str_starts_with($dsn, 'doctrine://') => 'doctrine',
        str_contains($dsn, '%env(') => 'env',
        default => 'other',
    }];
}

// Lecture de l'application.
$files = [];
foreach (SCANNED as $dir) {
    $files = array_merge($files, phpFilesUnder($app, $dir));
}
$scans = [];
$parents = [];
$ownMethods = [];
foreach ($files as $file) {
    $scans[$file] = scanFile((string) file_get_contents("$app/$file"));
    $parents += array_filter($scans[$file]['classes'], static fn (?string $p): bool => $p !== null);
    $ownMethods += $scans[$file]['own_methods'];
}
$appClasses = [];
foreach ($scans as $scan) {
    $appClasses += $scan['classes'];
}

/** Ancêtres d'une classe de l'application jusqu'au premier ancêtre Doctrine. */
$doctrineAncestor = static function (?string $name) use ($parents): ?string {
    for ($guard = 0; $name !== null && $guard < 20; $guard++) {
        if (hasPrefix($name, DOCTRINE_PREFIXES)) {
            return $name;
        }
        $name = $parents[$name] ?? null;
    }

    return null;
};
/** Vrai si une classe de l'application (ou un ancêtre applicatif) déclare la méthode. */
$appDeclares = static function (string $name, string $method) use ($parents, $ownMethods): bool {
    for ($guard = 0; $guard < 20 && !hasPrefix($name, DOCTRINE_PREFIXES); $guard++) {
        if (isset($ownMethods[$name][strtolower($method)])) {
            return true;
        }
        if (!isset($parents[$name])) {
            return false;
        }
        $name = $parents[$name];
    }

    return false;
};

const MATCH_RANK = ['new' => 0, 'static' => 1, 'typed_property' => 2, 'return_type' => 3, 'by_name' => 4];
$symbols = [];
$addSymbol = static function (string $name, string $file, string $usage) use (&$symbols): void {
    $symbols[$name]['files'][$file] = true;
    $symbols[$name]['usages'][$usage] = true;
};
$methods = [];
$callers = [];
$addMethod = static function (string $symbol, ReflectionMethod $method, string $match, string $file) use (&$methods, &$callers, $addSymbol): void {
    $key = $symbol . '::' . $method->getName();
    if (!isset($methods[$symbol][$method->getName()]) || MATCH_RANK[$match] < MATCH_RANK[$methods[$symbol][$method->getName()]['match']]) {
        $declaring = $method->getDeclaringClass();
        $methods[$symbol][$method->getName()] = [
            'name' => $method->getName(),
            'visibility' => $method->isPublic() ? 'public' : 'protected',
            'declaring_class' => $declaring->getName(),
            'declaring_package' => packageOf((string) realpath((string) $declaring->getFileName())),
            'match' => $match,
        ];
    }
    $callers[$key][$file] = min($callers[$key][$file] ?? PHP_INT_MAX, MATCH_RANK[$match]);
    $addSymbol($symbol, $file, 'inferred');
};
/** Méthode appelable sur $symbol depuis $callerClass (protégée si elle en hérite). */
$methodOn = static function (string $symbol, string $name, ?string $callerClass) use ($doctrineAncestor): ?ReflectionMethod {
    $class = reflect($symbol);
    if ($class === null || !$class->hasMethod($name)) {
        return null;
    }
    $method = $class->getMethod($name);
    if ($method->isPrivate()) {
        return null;
    }
    if ($method->isProtected()) {
        $ancestor = $doctrineAncestor($callerClass);
        if ($ancestor === null || !(reflect($ancestor)?->isSubclassOf($symbol) || $ancestor === $symbol)) {
            return null;
        }
    }

    return $method;
};
/** Types Doctrine rendus par une méthode, ou null si le retour n'est pas typé (mixed, object, absent). */
$returnedBy = static function (ReflectionMethod $method): ?array {
    $type = $method->getReturnType();
    if ($type === null || ($type instanceof ReflectionNamedType && in_array($type->getName(), ['mixed', 'object'], true))) {
        return null;
    }

    return doctrineReturnTypes($method);
};

foreach ($scans as $file => $scan) {
    $reachable = [];
    foreach ($scan['refs'] as $name => $usages) {
        $doctrine = $doctrineAncestor($name);
        if ($doctrine === null) {
            continue;
        }
        foreach (array_keys($usages) as $usage) {
            $addSymbol($doctrine, $file, $doctrine === $name ? $usage : 'inherited');
        }
        $reachable[$doctrine] = true;
    }
    foreach ($scan['classes'] as $parent) {
        $own = $doctrineAncestor($parent);
        if ($own !== null) {
            $addSymbol($own, $file, 'extends');
            $reachable[$own] = true;
        }
    }
    // Appels à receveur connu ; $returns[indice] = types Doctrine rendus, null si inconnus.
    $returns = [];
    $untyped = [];
    foreach ($scan['calls'] as $index => $call) {
        $receiver = $call['receiver'];
        $types = null;
        $match = match ($call['op']) {
            'new' => 'new',
            'static' => 'static',
            default => 'typed_property',
        };
        if (isset($receiver['type'])) {
            $types = [$receiver['type']];
        } elseif (isset($receiver['call']) && is_array($returns[$receiver['call']] ?? null)) {
            $types = $returns[$receiver['call']];
            $match = 'return_type';
        }
        if ($types === null) {
            // Receveur inconnu : appariement par nom plus bas.
            $returns[$index] = null;
            if ($call['op'] === 'instance') {
                $untyped[$call['name']] = true;
            }
            continue;
        }
        $returned = [];
        $unknown = false;
        foreach (array_unique($types) as $type) {
            if ($call['op'] === 'this' && $appDeclares($type, $call['name'])) {
                $unknown = true; // méthode propre à l'application : retour non suivi
                continue;
            }
            $symbol = $doctrineAncestor($type);
            if ($symbol === null) {
                // Classe de l'application sans ancêtre Doctrine : retour inconnu ;
                // classe d'une bibliothèque tierce : supposée hors Doctrine.
                $unknown = $unknown || isset($appClasses[$type]);
                continue;
            }
            $method = $methodOn($symbol, $call['name'], $call['caller']);
            if ($method === null) {
                continue;
            }
            $addMethod($symbol, $method, $match, $file);
            $doctrineTypes = $returnedBy($method);
            if ($doctrineTypes === null) {
                $unknown = true;
                continue;
            }
            foreach ($doctrineTypes as $doctrineType) {
                $returned[$doctrineType] = true;
                $reachable[$doctrineType] = true;
            }
        }
        $returns[$index] = $unknown ? null : array_keys($returned);
    }
    // Appels sans receveur typé : par nom, sur les types joignables du fichier, jusqu'au point fixe.
    $done = [];
    while (($pending = array_diff_key($reachable, $done)) !== []) {
        foreach (array_keys($pending) as $symbol) {
            $done[$symbol] = true;
            foreach (array_keys($untyped) as $name) {
                $method = $methodOn($symbol, $name, null);
                if ($method === null) {
                    continue;
                }
                $addMethod($symbol, $method, 'by_name', $file);
                foreach (doctrineReturnTypes($method) as $returned) {
                    $reachable[$returned] = true;
                }
            }
        }
    }
}
ksort($symbols, SORT_STRING);

$profileSymbols = [];
$gaps = [];
foreach ($symbols as $name => $data) {
    $class = reflect($name);
    $symbolMethods = array_values($methods[$name] ?? []);
    usort($symbolMethods, static fn (array $a, array $b): int => strcmp($a['name'], $b['name']));
    $usages = array_keys($data['usages']);
    sort($usages);
    $symbolFiles = array_keys($data['files']);
    sort($symbolFiles, SORT_STRING);
    if (hasPrefix($name, SURFACE_PREFIXES) && !isset($surfaceClasses[$name])) {
        $gaps[$name] = ['kind' => 'symbol', 'name' => $name, 'reason' => $class === null
            ? 'symbole utilisé absent de la combinaison de référence'
            : 'symbole utilisé absent de surface.json'];
    }
    foreach ($symbolMethods as $m) {
        $key = $m['declaring_class'] . '::' . $m['name'];
        if (hasPrefix($m['declaring_class'], SURFACE_PREFIXES) && !isset($surfaceMethods[$key])) {
            $gaps[$key] = ['kind' => 'method', 'name' => $key, 'reason' => 'méthode appelée absente de surface.json'];
        }
    }
    $profileSymbols[] = [
        'name' => $name,
        'kind' => $class === null ? null : ($class->isEnum() ? 'enum' : ($class->isInterface() ? 'interface' : ($class->isTrait() ? 'trait' : 'class'))),
        'package' => $class === null ? null : packageOf((string) realpath((string) $class->getFileName())),
        'status' => $class === null ? 'absent_from_combination' : 'in_combination',
        'usages' => $usages,
        'files' => $symbolFiles,
        'methods' => $symbolMethods,
    ];
}
ksort($gaps, SORT_STRING);

// Scénarios : preuves = fichiers qui appellent les méthodes citées ; à défaut,
// fichiers qui référencent les symboles.
$byName = array_column($profileSymbols, null, 'name');
$scenarioOut = [];
foreach ($scenarios['scenarios'] as $scenario) {
    $evidence = [];
    foreach ($scenario['methods'] as $qualified) {
        // Les fichiers aux appariements les plus sûrs d'abord, puis par chemin.
        $ranked = $callers[$qualified] ?? [];
        uksort($ranked, static fn (string $a, string $b): int => [$ranked[$a], $a] <=> [$ranked[$b], $b]);
        foreach (array_slice(array_keys($ranked), 0, 3) as $file) {
            $evidence[$file] = true;
        }
    }
    if ($scenario['methods'] === []) {
        foreach ($scenario['symbols'] as $name) {
            foreach (array_slice($byName[$name]['files'] ?? [], 0, 2) as $file) {
                $evidence[$file] = true;
            }
        }
    }
    $evidence = array_keys($evidence);
    sort($evidence, SORT_STRING);
    $scenarioOut[] = $scenario + ['evidence' => $evidence];
}

// Usages hors surface publique, chacun relié à son cas exécutable.
$special = [];
foreach ($scenarios['special_usages'] ?? [] as $usage) {
    $evidence = [];
    foreach ($usage['methods'] ?? [] as $qualified) {
        $evidence += $callers[$qualified] ?? [];
    }
    foreach ($usage['symbols'] ?? [] as $name) {
        $evidence += array_fill_keys($byName[$name]['files'] ?? [], true);
    }
    // Méthode interne appelée sur un receveur non typable : fichiers qui l'appellent par son nom.
    foreach ($usage['calls'] ?? [] as $called) {
        foreach ($scans as $file => $scan) {
            if (in_array($called, array_column($scan['calls'], 'name'), true)) {
                $evidence[$file] = true;
            }
        }
    }
    $evidence = array_keys($evidence);
    sort($evidence, SORT_STRING);
    $special[] = $usage + ['evidence' => array_slice($evidence, 0, 5)];
}

echo json_encode([
    'schema_version' => 1,
    'generator' => 'tools/compat/profile.sh',
    'application' => [
        'name' => $appName,
        'commit' => $appCommit,
        'dirty' => $appDirty === '1',
        'scanned' => ['src/', 'tests/', 'migrations/', 'config/packages/doctrine.yaml', 'config/packages/messenger.yaml', 'composer.json', 'composer.lock'],
        'files_scanned' => count($files),
    ],
    'environment' => [
        'current' => $current,
        'target' => $target,
        'engines' => $engines,
        'engines_source' => 'config/packages/doctrine.yaml : plateformes DBAL nommées (le DSN réel, en %env()%, n\'est pas lu)',
        'doctrine_config' => [
            'file' => 'config/packages/doctrine.yaml',
            'sha256' => hash('sha256', $config),
            'mapping_types' => array_values(array_unique($mappingTypes[1])),
            'naming_strategy' => $naming[1] ?? null,
            'filters' => $filters[1],
        ],
        'messenger_transports' => $messengerOut,
    ],
    'symbols' => $profileSymbols,
    'gaps' => array_values($gaps),
    'scenarios' => $scenarioOut,
    'special_usages' => $special,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
