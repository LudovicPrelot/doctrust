#!/bin/sh
# Tests du profil d'application Caracal (docs/compatibilite-php.md § K1.1 point 2 et « Fini »).
# Lancement : sh tools/compat/tests/profile_test.sh
# Dépendances hôte : sh, jq ; pour la régénération : git, docker et le checkout
# voisin ../caracal (sinon le cas est ignoré avec son motif).
# DOCTRUST_COMPAT_STATIC=1 ne lance que les cas statiques.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
PROFILE="$ROOT_DIR/contracts/compat/php/profiles/caracal.json"
SURFACE="$ROOT_DIR/contracts/compat/php/surface.json"
SOURCES="$ROOT_DIR/sources.json"
SCRIPT="$ROOT_DIR/tools/compat/profile.sh"

passed=0
failed=0
skipped=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
skip() { skipped=$((skipped + 1)); printf 'ignoré  %s\n        motif : %s\n' "$1" "$2"; }

expect() { # expect <nom> <filtre jq sur le profil> <valeur compacte attendue>
  got=$(jq -c "$2" "$PROFILE" 2>&1)
  if [ "$got" = "$3" ]; then ok "$1"; else ko "$1" "attendu $3, obtenu $got"; fi
}

sym() { printf '.symbols[] | select(.name == "%s")' "$1"; }

# --- K1.1.e : profil Caracal ---------------------------------------------------

test_profile_exists_and_is_json() {
  if [ -f "$PROFILE" ] && jq -e . "$PROFILE" >/dev/null 2>&1; then ok "profiles/caracal.json existe et se lit en JSON"
  else ko "profiles/caracal.json existe et se lit en JSON" "$PROFILE"; return 1; fi
}

test_application_and_environment() {
  expect "l'application est Caracal, à un commit identifié" \
    '[.application.name, (.application.commit | test("^[0-9a-f]{40}$"))]' '["caracal",true]'
  orm=$(jq -r '.repositories[] | select(.package == "doctrine/orm") | .version' "$SOURCES")
  dbal=$(jq -r '.repositories[] | select(.package == "doctrine/dbal") | .version' "$SOURCES")
  expect "la combinaison cible est celle de sources.json (PHP 8.4, orm, dbal)" \
    '[.environment.target.php, .environment.target["doctrine/orm"], .environment.target["doctrine/dbal"]]' \
    "[\"8.4\",\"$orm\",\"$dbal\"]"
  expect "l'environnement actuel de Caracal est relevé depuis son composer.lock" \
    '[.environment.current["doctrine/orm"], .environment.current["doctrine/dbal"], .environment.current["symfony/framework-bundle"]] | map(type == "string" and . != "")' \
    '[true,true,true]'
  expect "le moteur PostgreSQL est relevé depuis la configuration Doctrine" '.environment.engines | index("postgresql") != null' 'true'
}

test_known_usages() {
  expect "EntityManagerInterface : persist, flush, remove, wrapInTransaction et createNativeQuery relevés" \
    "[$(sym 'Doctrine\\ORM\\EntityManagerInterface') | .methods[].name] | contains([\"persist\",\"flush\",\"remove\",\"wrapInTransaction\",\"createNativeQuery\"])" 'true'
  expect "ORM\\Column est relevé comme attribut de mapping" \
    "$(sym 'Doctrine\\ORM\\Mapping\\Column') | .usages | index(\"attribute\") != null" 'true'
  expect "Connection::fetchAllAssociative est relevé" \
    "[$(sym 'Doctrine\\DBAL\\Connection') | .methods[].name] | index(\"fetchAllAssociative\") != null" 'true'
  expect "chaque symbole relevé porte ses fichiers, en chemins relatifs à src/, tests/ ou migrations/" \
    '[.symbols[] | select((.files | length) == 0 or any(.files[]; test("^(src|tests|migrations)/") | not))] | length' '0'
  expect "AbstractQuery::getResult est atteint par la chaîne createQueryBuilder → getQuery → getResult" \
    '[.symbols[].methods[] | select(.declaring_class == "Doctrine\\ORM\\AbstractQuery" and .name == "getResult")] | length > 0' 'true'
  expect "EntityRepository::getEntityManager, protégé, est relevé depuis les dépôts" \
    '[.symbols[].methods[] | select(.name == "getEntityManager" and .visibility == "protected")] | length > 0' 'true'
  expect "les migrations sont lues : Doctrine\\DBAL\\Schema\\Schema est relevé" \
    '[.symbols[] | select(.name == "Doctrine\\DBAL\\Schema\\Schema") | .files[] | select(startswith("migrations/"))] | length > 0' 'true'
  expect "les intégrations Symfony\\Bridge\\Doctrine sont relevées" \
    '[.symbols[] | select(.name | startswith("Symfony\\Bridge\\Doctrine\\")) | .name] | length > 0' 'true'
  expect "close et contains d'autres receveurs ne sont pas prêtés à EntityManagerInterface" \
    "[$(sym 'Doctrine\\ORM\\EntityManagerInterface') | .methods[].name | select(. == \"close\" or . == \"contains\")]" '[]'
  expect "chaque méthode porte son mode d'appariement" \
    '[.symbols[].methods[] | select(.match | IN("new", "static", "typed_property", "return_type", "by_name") | not)] | length' '0'
  expect "les transports Messenger sont relevés par nature de DSN (doctrine, env), sans leur valeur" \
    '[.environment.messenger_transports[] | select(.name == "failed" or .name == "async")] | map("\(.name):\(.dsn_kind)") | sort' '["async:env","failed:doctrine"]'
}

test_orm_dbal_symbols_are_in_the_surface() {
  # Tout symbole ORM/DBAL du profil est dans surface.json, ou figure dans gaps avec son motif.
  jq -r '.classes[].name' "$SURFACE" | sort > "$TMP/surface"
  jq -r '.symbols[] | select(.name | test("^Doctrine\\\\(ORM|DBAL)\\\\")) | .name' "$PROFILE" | sort > "$TMP/used"
  jq -r '.gaps[] | select(.kind == "symbol") | .name' "$PROFILE" | sort > "$TMP/gaps"
  comm -23 "$TMP/used" "$TMP/surface" > "$TMP/missing"
  if cmp -s "$TMP/missing" "$TMP/gaps"; then
    ok "chaque symbole ORM/DBAL du profil est dans surface.json ou déclaré en écart ($(wc -l < "$TMP/gaps") écarts)"
  else
    ko "chaque symbole ORM/DBAL du profil est dans surface.json ou déclaré en écart" "$(diff "$TMP/missing" "$TMP/gaps" | head -n 4 | tr '\n' ' ')"
  fi
  # Même règle pour les méthodes déclarées par une classe ORM/DBAL.
  jq -r '.classes[] | .name as $c | .methods[] | "\($c)::\(.name)"' "$SURFACE" | sort > "$TMP/surface-methods"
  jq -r '.symbols[].methods[] | select(.declaring_class | test("^Doctrine\\\\(ORM|DBAL)\\\\")) | "\(.declaring_class)::\(.name)"' "$PROFILE" | sort -u > "$TMP/used-methods"
  jq -r '.gaps[] | select(.kind == "method") | .name' "$PROFILE" | sort > "$TMP/gap-methods"
  comm -23 "$TMP/used-methods" "$TMP/surface-methods" > "$TMP/missing-methods"
  if cmp -s "$TMP/missing-methods" "$TMP/gap-methods"; then ok "chaque méthode ORM/DBAL utilisée est dans surface.json ou déclarée en écart"
  else ko "chaque méthode ORM/DBAL utilisée est dans surface.json ou déclarée en écart" "$(diff "$TMP/missing-methods" "$TMP/gap-methods" | head -n 4 | tr '\n' ' ')"; fi
  expect "chaque écart porte son motif" '[.gaps[] | select((.reason // "") == "")] | length' '0'
}

test_scenarios() {
  expect "le profil déclare des scénarios obligatoires" '.scenarios | length > 0' 'true'
  expect "chaque scénario a un id, un titre, des symboles du profil et des preuves" \
    '[.symbols[].name] as $known | [.scenarios[] | select((.id // "") == "" or (.title // "") == ""
      or (.symbols | length) == 0 or any(.symbols[]; . as $s | $known | index($s) | not) or (.evidence | length) == 0)] | map(.id)' '[]'
  expect "chaque méthode citée par un scénario est relevée dans le profil" \
    '[.symbols[] | .name as $c | .methods[] | "\($c)::\(.name)"] as $known | [.scenarios[].methods[] | select(. as $m | $known | index($m) | not)]' '[]'
}

test_no_secret_enters_the_profile() {
  if grep -Eiq '(postgres(ql)?|mysql|sqlite)://|DATABASE_URL=|APP_SECRET=|password\s*[=:]' "$PROFILE"; then
    ko "aucun DSN, secret ni mot de passe dans le profil" "$(grep -Eio '(postgres(ql)?|mysql|sqlite)://|DATABASE_URL=|APP_SECRET=|password\s*[=:]' "$PROFILE" | head -n 2 | tr '\n' ' ')"
  else
    ok "aucun DSN, secret ni mot de passe dans le profil"
  fi
}

test_profile_is_regenerated_identically() {
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then
    skip "profile.sh régénère caracal.json à l'identique" "DOCTRUST_COMPAT_STATIC=1"
    return
  fi
  if [ ! -d "$ROOT_DIR/../caracal/backend/src" ]; then
    skip "profile.sh régénère caracal.json à l'identique" "../caracal absent (CI ou clone isolé)"
    return
  fi
  if ! sh "$SCRIPT" > "$TMP/generated" 2>"$TMP/stderr"; then
    ko "profile.sh réussit" "$(tail -n 3 "$TMP/stderr")"
    return
  fi
  ok "profile.sh réussit"
  # Le commit de Caracal évolue : seul le reste doit être identique, sauf si le commit est le même.
  if [ "$(jq -r .application.commit "$TMP/generated")" != "$(jq -r .application.commit "$PROFILE")" ]; then
    skip "profile.sh régénère caracal.json à l'identique" "Caracal a avancé depuis le profil versionné : régénérer"
  elif [ "$(jq -r .application.dirty "$TMP/generated")" = true ]; then
    skip "profile.sh régénère caracal.json à l'identique" "Caracal a des modifications locales"
  elif cmp -s "$TMP/generated" "$PROFILE"; then ok "profile.sh régénère caracal.json à l'identique"
  else ko "profile.sh régénère caracal.json à l'identique" "$(diff "$PROFILE" "$TMP/generated" | head -n 4 | tr '\n' ' ')"; fi
}


# Appariement des méthodes sur une application fixture aux pièges connus :
# close() d'une classe de l'application, self::contains() et persist() redéfinis
# par l'application, chaînes typées par les retours (pas de ManagerRegistry::getConnection),
# méthode protégée héritée, variable initialisée par new, argument nommé homonyme
# d'un alias, namespace à accolades, écart produit, transports Messenger.
test_fixture_method_matching() {
  name="appariement des méthodes sur l'application fixture"
  if [ "${DOCTRUST_COMPAT_STATIC:-0}" = 1 ]; then skip "$name" "DOCTRUST_COMPAT_STATIC=1"; return; fi
  fixture="$ROOT_DIR/tools/compat/tests/fixtures/app"
  if ! sh "$SCRIPT" --app "$fixture" --name fixture --scenarios "$fixture/scenarios.json" > "$TMP/fixture" 2>"$TMP/fixture.err"; then
    ko "profile.sh réussit sur la fixture" "$(tail -n 3 "$TMP/fixture.err")"
    return
  fi
  got=$(jq -c '
    def m($s): [.symbols[] | select(.name == $s) | .methods[] | "\(.name):\(.match)"] | sort;
    [ m("Doctrine\\ORM\\EntityManagerInterface"),
      m("Doctrine\\DBAL\\Connection"),
      m("Doctrine\\Bundle\\DoctrineBundle\\Repository\\ServiceEntityRepository"),
      m("Doctrine\\Common\\Collections\\ArrayCollection"),
      m("Doctrine\\ORM\\Query"),
      m("Doctrine\\Persistence\\ManagerRegistry"),
      [.symbols[].methods[] | select(.name == "getEntityManager") | .visibility],
      [.symbols[].name | select(. == "Doctrine\\DBAL\\Types\\Type")],
      .gaps,
      .environment.messenger_transports ]' "$TMP/fixture")
  want='[["flush:typed_property","getConnection:return_type","persist:typed_property"],["executeStatement:typed_property"],["__construct:static","createQueryBuilder:typed_property","findAll:typed_property","getEntityManager:typed_property"],["__construct:new","count:typed_property"],["getResult:return_type"],[],["protected"],[],[{"kind":"symbol","name":"Doctrine\\ORM\\Tools\\Setup","reason":"symbole utilisé absent de la combinaison de référence"}],[{"name":"async","dsn_kind":"env"},{"name":"failed","dsn_kind":"doctrine"},{"name":"sync","dsn_kind":"other"}]]'
  if [ "$got" = "$want" ]; then ok "$name"; else ko "$name" "attendu $want, obtenu $got"; fi
}

TMP=$(mktemp -d) || exit 2
trap 'rm -rf "$TMP"' EXIT

if test_profile_exists_and_is_json; then
  test_application_and_environment
  test_known_usages
  test_orm_dbal_symbols_are_in_the_surface
  test_scenarios
  test_no_secret_enters_the_profile
fi
test_profile_is_regenerated_identically
test_fixture_method_matching

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
[ "$failed" -eq 0 ]
