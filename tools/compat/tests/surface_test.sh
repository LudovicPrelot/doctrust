#!/bin/sh
# Tests de contracts/compat/php/surface.json (docs/compatibilite-php.md § K1.1 points 2 et 3).
# Lancement : sh tools/compat/tests/surface_test.sh
# Dépendances hôte : sh, jq ; docker pour la régénération (images composer:<version>
# et php:8.4-cli, réseau pour Packagist). DOCTRUST_COMPAT_STATIC=1 ne lance que
# les cas statiques.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
SURFACE="$ROOT_DIR/contracts/compat/php/surface.json"
MAP="$ROOT_DIR/contracts/compat/php/file-map.json"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/signatures.sh"

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

# expect <nom> <filtre jq sur surface.json> <valeur attendue>
expect() {
  got=$(jq -c "$2" "$SURFACE" 2>&1)
  if [ "$got" = "$3" ]; then ok "$1"; else ko "$1" "attendu $3, obtenu $got"; fi
}

cls() { printf '.classes[] | select(.name == "%s")' "$1"; }
meth() { printf '%s | .methods[] | select(.name == "%s")' "$(cls "$1")" "$2"; }

# --- K1.1.d : surface publique et protégée ------------------------------------

test_surface_exists_and_is_json() {
  if [ -f "$SURFACE" ] && jq -e . "$SURFACE" >/dev/null 2>&1; then ok "surface.json existe et se lit en JSON"
  else ko "surface.json existe et se lit en JSON" "$SURFACE"; return 1; fi
}

test_surface_declares_the_reference_commits() {
  for pkg in doctrine/orm doctrine/dbal; do
    want=$(jq -r --arg p "$pkg" '.repositories[] | select(.package == $p) | .revision' "$SOURCES")
    expect "$pkg est relevé à la révision de sources.json" \
      ".packages[] | select(.package == \"$pkg\") | .commit" "\"$want\""
  done
  expect "la surface est relevée sous PHP 8.4" '.php' '"8.4"'
}

test_every_declared_symbol_is_reflected_or_explained() {
  jq -r '.files[].symbols[] | select(.kind != "function") | .name' "$MAP" | sort -u > "$TMP/declared"
  jq -r '(.classes[].name), (.unloadable[].name)' "$SURFACE" | sort > "$TMP/seen"
  if cmp -s "$TMP/declared" "$TMP/seen"; then
    ok "chaque classe, interface, trait et enum de file-map.json est relevé ou déclaré non chargeable ($(wc -l < "$TMP/declared"))"
  else
    ko "chaque symbole de file-map.json est relevé ou déclaré non chargeable" "$(diff "$TMP/declared" "$TMP/seen" | head -n 4 | tr '\n' ' ')"
  fi
  expect "chaque entrée non chargeable porte son erreur" '[.unloadable[] | select((.error // "") == "")] | length' '0'
}

test_class_shapes() {
  expect "EntityManager : classe non finale qui implémente EntityManagerInterface" \
    "$(cls 'Doctrine\\ORM\\EntityManager') | [.kind, .final, (.interfaces | index(\"Doctrine\\\\ORM\\\\EntityManagerInterface\") != null)]" \
    '["class",false,true]'
  expect "Query étend AbstractQuery" "$(cls 'Doctrine\\ORM\\Query') | .parent" '"Doctrine\\ORM\\AbstractQuery"'
  expect "ParameterType est un enum pur, cas compris" \
    "$(cls 'Doctrine\\DBAL\\ParameterType') | [.kind, .enum_backing_type, ([.cases[].name] | index(\"STRING\") != null)]" \
    '["enum",null,true]'
  expect "aucune méthode privée n'est relevée" '[.classes[].methods[] | select(.visibility == "private")] | length' '0'
  expect "DriverManager déclare un constructeur privé (pas d'instanciation par new)" \
    "$(cls 'Doctrine\\DBAL\\DriverManager') | .constructor" '{"declaring_class":"Doctrine\\DBAL\\DriverManager","visibility":"private"}'
  expect "les cas d'un enum typé portent leur valeur" \
    "$(cls 'Doctrine\\DBAL\\Schema\\ForeignKeyConstraint\\Deferrability') | [.enum_backing_type, .cases[0]]" \
    '["string",{"name":"NOT_DEFERRABLE","value":"'"'"'NOT DEFERRABLE'"'"'"}]'
  expect "un défaut constant est résolu et garde son nom (AbstractQuery::getResult)" \
    "$(meth 'Doctrine\\ORM\\AbstractQuery' getResult) | .parameters[0] | [.default, .default_constant]" '["1","self::HYDRATE_OBJECT"]'
  expect "Query ne répète pas getResult, hérité d'AbstractQuery sans redéfinition" \
    "[$(cls 'Doctrine\\ORM\\Query') | .methods[].name] | index(\"getResult\")" 'null'
  expect "les symboles chargés par dépendance sont listés (Doctrine\\Persistence\\ObjectManager)" \
    '.loaded_symbols | index("Doctrine\\Persistence\\ObjectManager") != null' 'true'
}

test_method_signatures() {
  expect "EntityManager::find : noms et ordre des paramètres" \
    "[$(meth 'Doctrine\\ORM\\EntityManager' find) | .parameters[].name]" '["className","id","lockMode","lockVersion"]'
  expect "EntityManager::find : types, défaut constant et retour" \
    "$(meth 'Doctrine\\ORM\\EntityManager' find) | [.parameters[1].type, .parameters[2].type, .parameters[2].default_constant, .parameters[3].default, .return_type]" \
    '["mixed","Doctrine\\DBAL\\LockMode|int|null","Doctrine\\DBAL\\LockMode::NONE","null","?object"]'
  expect "EntityManager::find : paramètres facultatifs" \
    "[$(meth 'Doctrine\\ORM\\EntityManager' find) | .parameters[].optional]" '[false,false,true,true]'
  expect "Connection::executeQuery : paramètres, défauts et retour" \
    "$(meth 'Doctrine\\DBAL\\Connection' executeQuery) | [[.parameters[].name], [.parameters[].default], .return_type, .visibility]" \
    '[["sql","params","types","qcp"],[null,"[]","[]","null"],"Doctrine\\DBAL\\Result","public"]'
  expect "des paramètres par référence sont relevés" '[.classes[].methods[].parameters[] | select(.by_ref)] | length > 0' 'true'
  expect "des paramètres promus sont relevés (QueryCacheProfile::__construct)" \
    "[$(meth 'Doctrine\\DBAL\\Cache\\QueryCacheProfile' __construct) | .parameters[] | select(.promoted)] | length > 0" 'true'
  expect "au moins un paramètre variadique est relevé" '[.classes[].methods[].parameters[] | select(.variadic)] | length > 0' 'true'
}

test_surface_is_regenerated_identically() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "signatures.sh surface régénère surface.json à l'identique" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  if ! sh "$SCRIPT" surface > "$TMP/generated" 2>"$TMP/stderr"; then
    ko "signatures.sh surface réussit" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  ok "signatures.sh surface réussit"
  if cmp -s "$TMP/generated" "$SURFACE"; then ok "signatures.sh surface régénère surface.json à l'identique"
  else ko "signatures.sh surface régénère surface.json à l'identique" "$(diff "$SURFACE" "$TMP/generated" | head -n 4 | tr '\n' ' ')"; fi
}


test_unloadable_symbol_is_recorded() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "un symbole non chargeable va dans unloadable avec son erreur" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  jq '.files = [{package: "doctrine/orm", path: "src/Fantome.php", symbols: [{kind: "class", name: "Doctrine\\ORM\\Fantome"}]}]' \
    "$MAP" > "$TMP/file-map.json"
  if ! sh "$SCRIPT" surface "$TMP/file-map.json" > "$TMP/fantome.json" 2>"$TMP/stderr"; then
    ko "un symbole non chargeable va dans unloadable avec son erreur" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  got=$(jq -c '[(.classes | length), (.unloadable[0] | [.name, .exit_code, (.error | test("introuvable"))])]' "$TMP/fantome.json")
  if [ "$got" = '[0,["Doctrine\\ORM\\Fantome",3,true]]' ]; then ok "un symbole non chargeable va dans unloadable avec son erreur, sans interrompre l'inventaire"
  else ko "un symbole non chargeable va dans unloadable avec son erreur" "$got"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

if test_surface_exists_and_is_json; then
  test_surface_declares_the_reference_commits
  test_every_declared_symbol_is_reflected_or_explained
  test_class_shapes
  test_method_signatures
fi
test_unloadable_symbol_is_recorded
test_surface_is_regenerated_identically

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
