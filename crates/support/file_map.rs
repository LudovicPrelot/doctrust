//! Lecture minimale de `contracts/compat/php/file-map.json` pour les tests de
//! miroirs (K1.2.a), partagée par `#[path]` entre les crates sans dépendance externe.

use std::path::Path;

/// Rend la `rust_target` que le manifeste associe à `source` dans `package`.
///
/// Une entrée ne compte que si le dernier `"package"` qui la précède vaut `package` :
/// les deux paquets partagent la forme `src/…`. La cible est lue après le `"path"`,
/// quel que soit l'ordre des autres clés.
pub fn rust_target(package: &str, source: &str) -> Option<String> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/compat/php/file-map.json");
    let map = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let entry = format!("\"path\": \"{source}\",");
    let package_key = "\"package\": \"";
    let target_key = "\"rust_target\": \"";

    map.match_indices(&entry).find_map(|(at, _)| {
        let before = &map[..at];
        let owner = &before[before.rfind(package_key)? + package_key.len()..];
        if owner.split('"').next() != Some(package) {
            return None;
        }
        let after = &map[at..];
        let next_entry = after[1..].find(package_key).map_or(after.len(), |n| n + 1);
        let target = &after[after[..next_entry].find(target_key)? + target_key.len()..];
        target.split('"').next().map(str::to_owned)
    })
}

/// Vérifie qu'un miroir est compilé depuis `expected_target`, que le manifeste associe
/// cette cible à `source`, et que le module porte le chemin Doctrine.
///
/// `file!()` rend le chemin tel qu'écrit dans `#[path]`, pas la casse réelle du disque :
/// sous Windows la casse n'est donc prouvée que par la compilation Linux (CI) et par
/// `check-map` (K1.2.d).
pub fn assert_mirror(
    package: &str,
    source: &str,
    mirror: (&str, &str, &str),
    expected_target: &str,
    expected_module: &str,
) {
    let (mirror_source, file, module) = mirror;
    assert_eq!(mirror_source, source, "SOURCE du miroir");
    let file = file.replace('\\', "/");
    assert!(
        file.ends_with(expected_target),
        "{file} doit se terminer par {expected_target}"
    );
    assert_eq!(module, expected_module);
    assert_eq!(
        rust_target(package, source).as_deref(),
        Some(expected_target),
        "file-map.json doit associer {package} {source} à {expected_target}"
    );
}
