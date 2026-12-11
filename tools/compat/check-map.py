"""Linter de chemins du manifeste (docs/compatibilite-php.md § K1.2 point 3).

    python check-map.py --root <arbre> [--php-src <paquet>=<dossier>]...

Lancé par tools/compat/check-map.sh dans un conteneur jetable. Contrôle
contracts/compat/php/file-map.json contre l'arbre :

- ligne manquante : fichier Rust de crates/<paquet>/src/ (hors lib.rs, infrastructure
  de build) cible d'aucune entrée ni déclaré dans project_files ; avec --php-src,
  source PHP de <dossier>/src/ absente du manifeste, ou entrée dont la source a disparu ;
- fichier propre au projet (project_files, docs/moteur-rust.md § R2.1) : mal formé
  (hors crates/<paquet du manifeste>/src/….rs en snake_case), déclaré plusieurs fois,
  en collision de casse avec une cible miroir, absent ou présent sous une autre casse ;
- crate de pilote (driver_crates, docs/moteur-rust.md § R3.1) : une source de <paquet>
  sous <prefix> a sa cible dans crates/<crate>/, même chemin relatif ; répartition mal
  formée (préfixe hors src/…/, crate hors kebab-case, paquet absent) ou déclarée deux fois ;
- collision de casse : deux cibles égales sans tenir compte de la casse ;
- différence de casse : cible qui ne reprend pas le chemin source à la casse près ;
- cible absente : entrée ported ou parity dont la cible n'existe pas, casse comprise ;
- casse sur disque : cible présente sous une autre casse (invisible sur un système
  de fichiers insensible à la casse, fatale sous Linux) ;
- révision amont non inventoriée : commit d'un paquet de file-map.json différent de
  la révision de sources.json (si présent à la racine) ;
- diff d'inventaire non accepté ou périmé : contracts/compat/php/inventory-diff.json
  (tools/compat/inventory-diff.sh) présent sans accepted, ou ne menant pas aux
  commits du manifeste ; chaque cible ported ou parity touchée est nommée.

La présence d'un fichier ne valide aucune parité : seuls les tests de l'entrée le font.
Rend 0 si l'arbre est conforme, 1 avec une ligne par écart, 2 en usage invalide.
"""

import json
import os
import re
import sys
from typing import Any, NoReturn

IMPLEMENTED = ("ported", "parity")
INFRASTRUCTURE = ("lib.rs",)
# Fichier propre au projet : crates/<paquet>/src/<dossiers>/<nom>.rs, chaque segment en snake_case.
PROJECT_FILE = re.compile(r"crates/([a-z][a-z0-9_-]*)/src/(?:[a-z][a-z0-9_]*/)*[a-z][a-z0-9_]*\.rs")
# Répartition d'un pilote (driver_crates) : préfixe src/…/ et crate en kebab-case.
DRIVER_PREFIX = re.compile(r"src/(?:[A-Za-z0-9_]+/)+")
DRIVER_CRATE = re.compile(r"[a-z][a-z0-9]*(?:-[a-z0-9]+)*")


def usage(message: str) -> NoReturn:
    print(f"check-map: {message}", file=sys.stderr)
    print("usage : check-map.py --root <arbre> [--php-src <paquet>=<dossier>]...", file=sys.stderr)
    sys.exit(2)


def parse(argv: list[str]) -> tuple[str, dict[str, str]]:
    root, php_src = None, {}
    args = iter(argv)
    for arg in args:
        value = next(args, None)
        if value is None:
            usage(f"{arg} sans valeur")
        if arg == "--root":
            root = value
        elif arg == "--php-src" and "=" in value:
            package, directory = value.split("=", 1)
            php_src[package] = directory
        else:
            usage(f"argument inconnu {arg}")
    if root is None:
        usage("--root manquant")
    return root, php_src


def exact(root: str, relative: str) -> tuple[str, str] | None:
    """("exact", chemin) si le chemin existe à la casse près, ("case", chemin réel) s'il
    n'existe que sous une autre casse, None sinon. Lit chaque dossier : le résultat est
    le même sur un système de fichiers sensible ou non à la casse."""
    current, real, differs = root, [], False
    for part in relative.split("/"):
        try:
            entries = os.listdir(current)
        except OSError:
            return None
        if part in entries:
            name = part
        else:
            matches = sorted(e for e in entries if e.lower() == part.lower())
            if not matches:
                return None
            name, differs = matches[0], True
        real.append(name)
        current = os.path.join(current, name)
    return ("case" if differs else "exact", "/".join(real))


def files_under(root: str, relative: str, suffix: str) -> list[str]:
    base = os.path.join(root, relative)
    found = []
    for directory, _, names in os.walk(base):
        for name in names:
            if name.endswith(suffix):
                path = os.path.relpath(os.path.join(directory, name), root)
                found.append(path.replace(os.sep, "/"))
    return sorted(found)


def crate_for(entry: dict[str, Any], drivers: dict[tuple[str, str], str]) -> str:
    """Crate d'une entrée : celle du plus long préfixe de driver_crates qui couvre sa
    source dans son paquet, sinon la crate du paquet (docs/moteur-rust.md § R3.1)."""
    matching = [(len(prefix), crate) for (package, prefix), crate in drivers.items()
                if package == entry["package"] and entry["path"].startswith(prefix)]
    return max(matching)[1] if matching else entry["package"].split("/", 1)[1]


def expected_target(entry: dict[str, Any], resource: bool,
                    drivers: dict[tuple[str, str], str]) -> str:
    crate = crate_for(entry, drivers)
    path = entry["path"]
    return f"crates/{crate}/{path}" if resource else f"crates/{crate}/{path[:-4]}.rs"


def driver_crates(manifest: dict[str, Any]) -> tuple[dict[tuple[str, str], str], list[str]]:
    """Répartition des sources de pilotes par crate (driver_crates), et ses écarts.

    Une répartition {package, prefix, crate} attribue à crates/<crate>/ les sources
    de <package> sous <prefix> (src/…/), chemin relatif et casse conservés."""
    packages = {p.get("package") for p in manifest.get("packages", [])}
    drivers, violations, seen = {}, [], []
    for item in manifest.get("driver_crates", []):
        package, prefix, crate = (item.get(k) if isinstance(item, dict) else None
                                  for k in ("package", "prefix", "crate"))
        if not (package in packages and isinstance(prefix, str) and isinstance(crate, str)
                and DRIVER_PREFIX.fullmatch(prefix) and DRIVER_CRATE.fullmatch(crate)):
            violations.append(f"driver_crates mal formé : {package} {prefix} → {crate}")
            continue
        if (package, prefix) in seen:
            violations.append(f"collision : driver_crates {package} {prefix} déclaré "
                              f"{seen.count((package, prefix)) + 1} fois")
        seen.append((package, prefix))
        drivers.setdefault((package, prefix), crate)
    return drivers, violations


def read_json(root: str, relative: str) -> Any:
    """Contenu JSON d'un fichier de l'arbre, None s'il est absent."""
    path = os.path.join(root, relative)
    if not os.path.isfile(path):
        return None
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError) as error:
        usage(f"{relative} illisible : {error}")


def revision_violations(root: str, manifest: dict[str, Any]) -> list[str]:
    """Révision amont non inventoriée, diff d'inventaire périmé ou non accepté."""
    violations = []
    commits = {p["package"]: p.get("commit") for p in manifest.get("packages", [])}
    sources = read_json(root, "sources.json")
    if sources is not None:
        revisions = {r["package"]: r.get("revision") for r in sources.get("repositories", [])}
        for package, commit in sorted(commits.items()):
            if package in revisions and revisions[package] != commit:
                violations.append(f"révision amont non inventoriée : {package} {commit} dans file-map.json, "
                                  f"{revisions[package]} dans sources.json")
    diff = read_json(root, "contracts/compat/php/inventory-diff.json")
    if diff is None:
        return violations
    stale = [r for r in diff.get("revisions", []) if commits.get(r["package"]) != r["to"]]
    for revision in stale:
        violations.append(f"diff d'inventaire périmé : {revision['package']} mène à {revision['to']}, "
                          f"file-map.json est à {commits.get(revision['package'])}")
    if not stale and diff.get("accepted") is not True:
        violations.append(f"diff d'inventaire non accepté : {diff.get('summary')} "
                          "(contracts/compat/php/inventory-diff.json, tools/compat/inventory-diff.sh accept)")
        for change in diff.get("changed", []):
            if change.get("ported_touched"):
                violations.append(f"cible portée touchée : {change['package']} {change['path']} "
                                  f"(était {change['previous_status']})")
    return violations


def project_file_violations(root: str, declared: list[str], crates: list[str],
                            targets: set[str]) -> list[str]:
    """Écarts des fichiers propres au projet déclarés dans project_files."""
    violations = []
    by_lower = {t.lower(): t for t in targets}
    for path in sorted(set(declared)):
        shape = PROJECT_FILE.fullmatch(path)
        if shape is None or shape.group(1) not in crates:
            violations.append(f"fichier propre mal formé : {path} "
                              "(crates/<paquet>/src/….rs en snake_case, paquet du manifeste)")
            continue
        if declared.count(path) > 1:
            violations.append(f"collision : fichier propre {path} déclaré {declared.count(path)} fois")
        if path.lower() in by_lower:
            violations.append(f"collision de casse : fichier propre {path} et cible {by_lower[path.lower()]}")
            continue
        found = exact(root, path)
        if found is None:
            violations.append(f"fichier propre absent : {path}")
        elif found[0] == "case":
            violations.append(f"casse sur disque : {path} existe sous {found[1]}")
    return violations


def check(root: str, php_src: dict[str, str]) -> tuple[list[str], int, int, int, int]:
    manifest_path = os.path.join(root, "contracts/compat/php/file-map.json")
    try:
        with open(manifest_path, encoding="utf-8") as handle:
            manifest = json.load(handle)
    except (OSError, ValueError) as error:
        usage(f"manifeste illisible : {error}")

    files = manifest.get("files", [])
    resources = manifest.get("resources", [])
    entries = [(e, False) for e in files] + [(e, True) for e in resources]
    violations = revision_violations(root, manifest)
    drivers, driver_violations = driver_crates(manifest)
    violations += driver_violations

    # Différence de casse et cible non miroir.
    for entry, resource in entries:
        want, got = expected_target(entry, resource, drivers), entry["rust_target"]
        if got != want:
            kind = "différence de casse" if got.lower() == want.lower() else "cible non miroir"
            violations.append(f"{kind} : {entry['package']} {entry['path']} → {got} (attendu {want})")

    # Collisions, exactes ou de casse.
    by_lower = {}
    for entry, _ in entries:
        by_lower.setdefault(entry["rust_target"].lower(), []).append(entry["rust_target"])
    for targets in sorted(by_lower.values()):
        distinct = sorted(set(targets))
        if len(distinct) > 1:
            violations.append("collision de casse : " + ", ".join(distinct))
        elif len(targets) > 1:
            violations.append(f"collision : {distinct[0]} est la cible de {len(targets)} entrées")

    # Cibles absentes ou présentes sous une autre casse.
    for entry, _ in entries:
        target = entry["rust_target"]
        found = exact(root, target)
        if found and found[0] == "case":
            violations.append(f"casse sur disque : {target} existe sous {found[1]}")
        elif found is None and entry["status"] in IMPLEMENTED:
            violations.append(f"cible absente : {target} (statut {entry['status']})")

    # Lignes manquantes côté Rust.
    targets = {e["rust_target"] for e, _ in entries}
    lowered = {t.lower() for t in targets}
    crates = sorted({e["package"].split("/", 1)[1] for e, _ in entries}
                    | {p["package"].split("/", 1)[1] for p in manifest.get("packages", [])}
                    | set(drivers.values()))
    # Une entrée qui n'est pas un objet {rust_target, reason} est rapportée sous sa forme JSON.
    declared = [p["rust_target"] if isinstance(p, dict) and isinstance(p.get("rust_target"), str)
                else json.dumps(p, ensure_ascii=False) for p in manifest.get("project_files", [])]
    violations += project_file_violations(root, declared, crates, targets)
    own = {p.lower() for p in declared}
    mirrors = 0
    for crate in crates:
        for path in files_under(root, f"crates/{crate}/src", ".rs"):
            if path == f"crates/{crate}/src/{INFRASTRUCTURE[0]}" or path.lower() in own:
                continue
            mirrors += 1
            if path not in targets and path.lower() not in lowered:
                violations.append(f"ligne manquante : {path} n'est la cible d'aucune entrée")

    # Lignes manquantes côté PHP.
    for package, directory in sorted(php_src.items()):
        sources = {p[len(directory) + 1:] for p in files_under(root, f"{directory}/src", ".php")}
        listed = {e["path"] for e in files if e["package"] == package}
        for path in sorted(sources - listed):
            violations.append(f"ligne manquante : {package} {path} absent du manifeste")
        for path in sorted(listed - sources):
            violations.append(f"source disparue : {package} {path} n'existe plus dans {directory}")

    return violations, len(files), len(resources), mirrors, len(set(declared))


def main() -> int:
    root, php_src = parse(sys.argv[1:])
    violations, lines, resources, mirrors, own = check(root, php_src)
    for violation in violations:
        print(f"check-map: {violation}")
    if violations:
        print(f"check-map: {len(violations)} écart(s)")
        return 1
    print(f"check-map: ok ({lines} lignes, {resources} ressources, {mirrors} fichiers Rust miroirs, "
          f"{own} fichiers propres)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
