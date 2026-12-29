#!/bin/sh
# Tests statiques du workflow CI .github/workflows/ci.yml (docs/plan.md § E0.3).
# Lancement depuis la racine du dépôt : sh tools/ci/tests/workflow_test.sh
# Dépendances : sh, git, grep, sed, awk (rejoué aussi par le job fmt de la CI).
# L'exécution réelle se constate sur GitHub.
set -u

ROOT_DIR=$(git rev-parse --show-toplevel 2>/dev/null) || ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd) || exit 2
WF="$ROOT_DIR/.github/workflows/ci.yml"
CHANNEL=$(sed -n "s/^[[:space:]]*channel[[:space:]]*=[[:space:]]*[\"']\\([^\"']*\\)[\"'].*/\\1/p" \
  "$ROOT_DIR/rust-toolchain.toml" | head -n 1)
[ -n "$CHANNEL" ] || { echo 'workflow_test: canal introuvable dans rust-toolchain.toml' >&2; exit 2; }

passed=0
failed=0

ok() { passed=$((passed + 1)); printf 'ok      %s\n' "$1"; }
ko() { failed=$((failed + 1)); printf 'ECHEC   %s\n' "$1"; [ $# -gt 1 ] && printf '        %s\n' "$2"; }
has() { # has <nom> <motif grep -E>
  if grep -Eq "$2" "$WF"; then ok "$1"; else ko "$1" "motif absent : $2"; fi
}
has_not() { # has_not <nom> <motif grep -E>
  if grep -Eq "$2" "$WF"; then ko "$1" "$(grep -En "$2" "$WF" | head -n 1)"; else ok "$1"; fi
}
job_block() { # job_block <clé du job> : ses lignes, jusqu'au job suivant (vide si le job manque)
  sed -E -n "/^  $1:[[:space:]]*(#.*)?\$/,/^  [A-Za-z_][A-Za-z0-9_-]*:[[:space:]]*(#.*)?\$/p" "$WF"
}
step_block() { # step_block <clé du job> <nom de l'étape> : ses lignes, sans l'étape suivante
  job_block "$1" | awk -v name="$2" '/^      - / { inside = ($0 == "      - name: " name) } inside'
}
in_job() { # in_job <nom> <clé du job> <motif grep -E>
  block=$(job_block "$2")
  if [ -z "$block" ]; then ko "$1" "job absent : $2"
  elif printf '%s\n' "$block" | grep -Eq -- "$3"; then ok "$1"
  else ko "$1" "motif absent du job $2 : $3"; fi
}
count_in_job() { # count_in_job <nom> <clé du job> <motif grep -E> <nombre attendu>
  block=$(job_block "$2")
  if [ -z "$block" ]; then ko "$1" "job absent : $2"; return; fi
  n=$(printf '%s\n' "$block" | grep -Ec -- "$3")
  if [ "$n" -eq "$4" ]; then ok "$1"; else ko "$1" "$n occurrence(s) dans le job $2 pour $4 attendue(s) : $3"; fi
}
in_step() { # in_step <nom> <clé du job> <nom de l'étape> <motif grep -E>
  block=$(step_block "$2" "$3")
  if [ -z "$block" ]; then ko "$1" "étape absente du job $2 : $3"
  elif printf '%s\n' "$block" | grep -Eq -- "$4"; then ok "$1"
  else ko "$1" "motif absent de l'étape « $3 » du job $2 : $4"; fi
}

# --- E0.3.c : la CI rejoue les contrôles locaux -------------------------------

if [ ! -f "$WF" ]; then
  ko ".github/workflows/ci.yml existe" "$WF"
else
  ok ".github/workflows/ci.yml existe"
  # Le bloc on: est figé : tout push et toute pull request, sans filtre.
  on_block=$(sed -n '/^on:/,/^[^[:space:]]/p' "$WF" | sed '$d' | grep -v '^[[:space:]]*$' | tr -d ' ' | tr '\n' ' ')
  if [ "$on_block" = "on: push: pull_request: " ]; then
    ok "déclenché sur chaque push et chaque pull request, sans filtre"
  else
    ko "déclenché sur chaque push et chaque pull request, sans filtre" "$on_block"
  fi
  has_not "pas de pull_request_target" 'pull_request_target'
  has "permissions limitées à contents: read" '^[[:space:]]*contents:[[:space:]]*read[[:space:]]*$'
  has_not "aucun droit d'écriture" ':[[:space:]]*write([[:space:]]|$)|write-all'
  has_not "aucun secret" 'secrets\.'
  images=$(sed -n 's/^[[:space:]]*image:[[:space:]]*\([^[:space:]#]*\).*/\1/p' "$WF")
  rust_images=$(printf '%s\n' "$images" | grep -v '^postgres:' | sort -u)
  if [ "$rust_images" = "rust:$CHANNEL-bookworm" ]; then
    ok "une seule image de job, alignée sur rust-toolchain.toml (rust:$CHANNEL-bookworm)"
  else
    ko "une seule image de job, alignée sur rust-toolchain.toml (rust:$CHANNEL-bookworm)" "$(printf '%s' "$rust_images" | tr '\n' ' ')"
  fi
  # R3.3 : le service PostgreSQL de la CI est celui de l'instance de test locale.
  PG_IMAGE=$(sed -n 's/^IMAGE=\${DOCTRUST_PG_IMAGE:-\([^}]*\)}.*/\1/p' "$ROOT_DIR/tools/db/postgres-test.sh")
  pg_images=$(printf '%s\n' "$images" | grep '^postgres:' | sort -u)
  if [ -n "$PG_IMAGE" ] && [ "$pg_images" = "$PG_IMAGE" ]; then
    ok "le service PostgreSQL suit tools/db/postgres-test.sh ($PG_IMAGE)"
  else
    ko "le service PostgreSQL suit tools/db/postgres-test.sh (${PG_IMAGE:-image introuvable})" "$(printf '%s' "$pg_images" | tr '\n' ' ')"
  fi
  has_not "les actions sont épinglées par SHA" 'uses:[[:space:]]*[^[:space:]]+@([^0-9a-f[:space:]]|[0-9a-f]{0,39}([^0-9a-f]|$))'
  has "un job par contrôle (matrice fmt, clippy, test)" 'control:[[:space:]]*\[[[:space:]]*fmt,[[:space:]]*clippy,[[:space:]]*test[[:space:]]*\]'
  has "un échec n'annule pas les autres contrôles" 'fail-fast:[[:space:]]*false'
  has "main n'annule pas ses runs" "cancel-in-progress:[[:space:]]*\\$\\{\\{[[:space:]]*github\\.ref != 'refs/heads/main'"
  has "le job appelle le point d'entrée local" 'sh tools/ci/check\.sh "?\$\{\{ matrix\.control \}\}"?'
  has "la CI rejoue ce test" 'sh tools/ci/tests/workflow_test\.sh'
  # E0.3.d : les preuves des runs CI sont exportées (docs/plan.md § E0.2 point 1).
  has "le contrôle passe par l'enregistreur de preuves" 'sh tools/evidence/run\.sh --task ci '
  has "les preuves vont dans artifacts/ du checkout" 'DOCTRUST_ARTIFACTS="\$GITHUB_WORKSPACE/artifacts"'
  has "les preuves sont publiées en artefact CI" 'uses:[[:space:]]*actions/upload-artifact@'
  has "un nom d'artefact par contrôle" 'name:[[:space:]]*preuves-\$\{\{ matrix\.control \}\}[[:space:]]*$'
  has "l'artefact reprend le dossier de DOCTRUST_ARTIFACTS" '^[[:space:]]*path:[[:space:]]*artifacts/[[:space:]]*$'
  has "git lit le checkout malgré le root du conteneur" 'git config --global --add safe\.directory "\$GITHUB_WORKSPACE"'
  if grep -B2 'actions/upload-artifact@' "$WF" | grep -Eq 'if:[[:space:]]*always\(\)'; then
    ok "les preuves sont publiées même en échec"
  else
    ko "les preuves sont publiées même en échec"
  fi
  # R3.3 : la compilation (check test, tests PostgreSQL ignorés) et le résultat sur
  # un serveur réel sont deux statuts distincts.
  has "un job sur serveur PostgreSQL réel" 'name:[[:space:]]*postgres \(serveur réel\)[[:space:]]*$'
  has "le job serveur réel appelle check.sh postgres" 'sh tools/ci/check\.sh postgres[[:space:]]*$'
  has "la version du serveur est lue avant le run" '^[[:space:]]*echo "PG_SERVER_VERSION=\$version" >> "\$GITHUB_ENV"'
  has "le job serveur réel consigne la version du serveur" '[-]-server "PostgreSQL \$PG_SERVER_VERSION"'
  has "le rôle de test n'est pas privilégié" 'CREATE ROLE doctrust_test LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE '
  has "le rôle de test s'authentifie par SCRAM" "'host all doctrust_test all scram-sha-256'"
  has "un mauvais mot de passe du rôle doit être refusé" 'until ! PGPASSWORD=refuse psql '
  has "le mot de passe du rôle est masqué dans les journaux" 'echo "::add-mask::\$password"'
  has "le mot de passe est aussi masqué par l'enregistreur de preuves" '^[[:space:]]*echo "DOCTRUST_PG_PASSWORD=\$password" >> "\$GITHUB_ENV"'
  has "l'URL passe par GITHUB_ENV" '^[[:space:]]*echo "ORM_TEST_POSTGRES_URL=[^"]*" >> "\$GITHUB_ENV"[[:space:]]*$'
  url_elsewhere=$(grep -v '^[[:space:]]*#' "$WF" | grep 'ORM_TEST_POSTGRES_URL' | grep -cv '>> "\$GITHUB_ENV"')
  if [ "$url_elsewhere" -eq 0 ]; then ok "l'URL n'apparaît nulle part ailleurs (ni en argument)"
  else ko "l'URL n'apparaît nulle part ailleurs (ni en argument)" "$(grep -v '^[[:space:]]*#' "$WF" | grep 'ORM_TEST_POSTGRES_URL' | grep -v '>> "\$GITHUB_ENV"' | head -n 1)"; fi
  has_not "aucun mot de passe en clair dans le workflow" 'POSTGRES_PASSWORD'
  has "les preuves du serveur réel ont leur artefact" 'name:[[:space:]]*preuves-postgres[[:space:]]*$'
  # K1.2.e : compilation et check-map sous Linux (sensible à la casse) et Windows.
  has "un job chemins sur Linux et Windows" 'os:[[:space:]]*\[[[:space:]]*ubuntu-latest,[[:space:]]*windows-latest[[:space:]]*\]'
  has "le job chemins tourne sur l'OS de la matrice" 'runs-on:[[:space:]]*\$\{\{ matrix\.os \}\}'
  has "la chaîne vient de rust-toolchain.toml" 'rustup toolchain install[[:space:]]*$'
  has "le job chemins compile le workspace" 'cargo build --locked --workspace --all-targets'
  has "le job chemins lance les tests des miroirs" 'cargo test --locked --workspace'
  has "le job chemins lance check-map sur le checkout" 'tools/compat/check-map\.py --root \.'
  # X1.2 : les tests du lanceur sous Linux et Windows, puis le rejeu de conformité DBAL sur
  # SQLite (job sans serveur) et sur le serveur PostgreSQL réel. Seuls les écarts connus
  # versionnés sont admis ; chaque rapport est conservé en artefact.
  in_job "le job chemins lance les tests du lanceur" paths 'matrix\.python \}\} -I -m unittest discover -s tools/bench/tests -p .test_\*\.py.[[:space:]]*$'
  in_job "un job de conformité SQLite" conformance '^    name:[[:space:]]*conformance \(sqlite\)[[:space:]]*$'
  if [ -n "$(job_block conformance)" ] && ! job_block conformance | grep -q 'services:'; then
    ok "le job de conformité SQLite tourne sans serveur"
  else ko "le job de conformité SQLite tourne sans serveur"; fi
  in_job "le job SQLite compile le programme sous test" conformance 'cargo build --locked -p doctrust-conformance[[:space:]]*$'
  in_job "le job serveur réel compile le programme sous test" postgres 'cargo build --locked -p doctrust-conformance[[:space:]]*$'
  count_in_job "le rejeu SQLite passe par l'enregistreur de preuves (X1.2)" conformance 'sh tools/evidence/run\.sh --task X1\.2 ' 1
  count_in_job "le rejeu PostgreSQL passe par l'enregistreur de preuves (X1.2)" postgres 'sh tools/evidence/run\.sh --task X1\.2 ' 1
  in_job "le job SQLite rejoue le corpus DBAL sur SQLite" conformance '^[[:space:]]*-- python3 -I tools/bench/run\.py contract --engine sqlite --layer dbal[[:space:]]*$'
  in_job "le job serveur réel rejoue le corpus DBAL sur PostgreSQL" postgres '^[[:space:]]*-- python3 -I tools/bench/run\.py contract --engine postgres --layer dbal[[:space:]]*$'
  in_job "le rejeu SQLite n'admet que les écarts connus versionnés" conformance '^[[:space:]]*--fixtures contracts/fixtures --known-gaps tools/bench/known-gaps\.json --out artifacts/X1\.2/sqlite-dbal[[:space:]]*$'
  in_job "le rejeu PostgreSQL n'admet que les écarts connus versionnés" postgres '^[[:space:]]*--fixtures contracts/fixtures --known-gaps tools/bench/known-gaps\.json --out artifacts/X1\.2/postgres-dbal[[:space:]]*$'
  # Les conditions se vérifient sur l'étape qui les porte, pas sur le job entier.
  in_step "le programme est compilé même si les tests du pilote échouent" postgres "Programme sous test" '^[[:space:]]*if:[[:space:]]*\$\{\{ !cancelled\(\) \}\}[[:space:]]*$'
  in_step "la compilation du programme porte un id" postgres "Programme sous test" '^[[:space:]]*id:[[:space:]]*conformance-build[[:space:]]*$'
  in_step "le rejeu PostgreSQL a lieu même si les tests du pilote échouent, pas sans programme" postgres "conformance postgres" "^[[:space:]]*if:[[:space:]]*\\\$\\{\\{ !cancelled\\(\\) && steps\\.conformance-build\\.outcome == 'success' \\}\\}[[:space:]]*\$"
  in_step "le rejeu PostgreSQL passe par l'enregistreur" postgres "conformance postgres" 'sh tools/evidence/run\.sh --task X1\.2 '
  count_in_job "le rejeu PostgreSQL consigne aussi la version du serveur" postgres '[-]-server "PostgreSQL \$PG_SERVER_VERSION"' 2
  in_step "le rejeu SQLite passe par l'enregistreur" conformance "conformance sqlite" 'sh tools/evidence/run\.sh --task X1\.2 '
  in_step "le rapport SQLite est publié en artefact" conformance "Preuves du run" 'name:[[:space:]]*preuves-conformance-sqlite[[:space:]]*$'
  in_step "le rapport SQLite est publié même en échec" conformance "Preuves du run" '^[[:space:]]*if:[[:space:]]*always\(\)[[:space:]]*$'
  in_step "le rapport PostgreSQL est publié même en échec" postgres "Preuves du run" '^[[:space:]]*if:[[:space:]]*always\(\)[[:space:]]*$'
  # X1.3 : run.py load rejoue writes, reads, le témoin buffered, le worker durable, le
  # consommateur lent et la croissance des entrées, et run.py witness rejoue le worker sur
  # doctrust et sur le témoin SQLx, sous --observe (X1.4.b), sur le vrai programme, dans le
  # job SQLite, même si le rejeu X1.2 diverge, mais pas sans programme compilé.
  in_step "le job SQLite compile le programme de charge" conformance "Programme de charge" 'cargo build --locked -p doctrust-load[[:space:]]*$'
  in_step "la compilation du programme de charge porte un id" conformance "Programme de charge" '^[[:space:]]*id:[[:space:]]*load-build[[:space:]]*$'
  in_step "le programme de charge est compilé même si le rejeu X1.2 diverge" conformance "Programme de charge" '^[[:space:]]*if:[[:space:]]*\$\{\{ !cancelled\(\) \}\}[[:space:]]*$'
  count_in_job "les sept charges passent par l'enregistreur de preuves (X1.3)" conformance 'sh tools/evidence/run\.sh --task X1\.3 ' 7
  count_in_job "aucun job serveur ne rejoue de charge X1.3" postgres 'tools/evidence/run\.sh --task X1\.3 ' 0
  load_if="^[[:space:]]*if:[[:space:]]*\\\$\\{\\{ !cancelled\\(\\) && steps\\.load-build\\.outcome == 'success' \\}\\}[[:space:]]*\$"
  for step in "charge writes sqlite" "charge reads sqlite" "témoin diagnostique reads sqlite" "worker durable sqlite" \
    "consommateur lent sqlite" "croissance des entrées sqlite" "témoin sqlx worker sqlite"; do
    in_step "« $step » a lieu même si X1.2 diverge, pas sans programme" conformance "$step" "$load_if"
    in_step "« $step » passe par l'enregistreur" conformance "$step" 'sh tools/evidence/run\.sh --task X1\.3 '
  done
  in_step "la charge writes vérifie le paquet incomplet" conformance "charge writes sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py load --engine sqlite --scenario writes[[:space:]]*$'
  in_step "la charge writes garde son rapport" conformance "charge writes sqlite" '--incomplete-batch 7 --out artifacts/X1\.3/sqlite-writes[[:space:]]*$'
  in_step "la charge reads lit en flux" conformance "charge reads sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py load --engine sqlite --scenario reads[[:space:]]*$'
  in_step "la charge reads garde son rapport" conformance "charge reads sqlite" '--mode stream --out artifacts/X1\.3/sqlite-reads[[:space:]]*$'
  in_step "le témoin buffered garde son rapport à part" conformance "témoin diagnostique reads sqlite" '--mode buffered --out artifacts/X1\.3/sqlite-reads-buffered[[:space:]]*$'
  in_step "le worker durable injecte ses fautes" conformance "worker durable sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py load --engine sqlite --scenario worker[[:space:]]*$'
  in_step "le worker durable traite 2000 lots, quatre à la fois" conformance "worker durable sqlite" '^[[:space:]]*--requests 2000 --concurrency 4 '
  in_step "le worker durable garde son rapport" conformance "worker durable sqlite" '--out artifacts/X1\.3/sqlite-worker[[:space:]]*$'
  in_step "le consommateur lent lit sans faute" conformance "consommateur lent sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py load --engine sqlite --scenario slow-consumer[[:space:]]*$'
  in_step "le consommateur lent attend 200 µs par ligne" conformance "consommateur lent sqlite" ' --consumer-delay-us 200 '
  in_step "le consommateur lent garde son rapport" conformance "consommateur lent sqlite" '--out artifacts/X1\.3/sqlite-slow-consumer[[:space:]]*$'
  in_step "la croissance écrit des entrées de 2 Kio" conformance "croissance des entrées sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py load --engine sqlite --scenario growth --rows 300 --batch-size 100 --payload 2048[[:space:]]*$'
  in_step "la croissance garde son rapport" conformance "croissance des entrées sqlite" '^[[:space:]]*--out artifacts/X1\.3/sqlite-growth[[:space:]]*$'
  in_step "le témoin rejoue le worker sur doctrust et sur SQLx" conformance "témoin sqlx worker sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py witness --engine sqlite --scenario worker[[:space:]]*$'
  in_step "le témoin injecte les fautes du worker" conformance "témoin sqlx worker sqlite" '^[[:space:]]*--requests 400 --concurrency 4 '
  in_step "le témoin relève la mémoire de ses deux runs (X1.4.b)" conformance "témoin sqlx worker sqlite" ' --corpus 1000 --observe[[:space:]]*$'
  in_step "le témoin garde ses deux runs" conformance "témoin sqlx worker sqlite" '^[[:space:]]*--out artifacts/X1\.3/sqlite-witness-worker[[:space:]]*$'
  # X1.4.e : la CI construit aussi le binaire release et rejoue sur SQLite un essai d'endurance
  # court, par la commande de la campagne. Elle contrôle la commande, pas les durées : à deux
  # répétitions, le lanceur marque ses ratios incertains sans échouer.
  in_step "le job SQLite compile le programme de charge en release" conformance "Programme de charge release" '^[[:space:]]*run:[[:space:]]*cargo build --release --locked -p doctrust-load[[:space:]]*$'
  in_step "la compilation release porte un id" conformance "Programme de charge release" '^[[:space:]]*id:[[:space:]]*load-release[[:space:]]*$'
  in_step "le programme release est compilé même si un rejeu précédent diverge" conformance "Programme de charge release" '^[[:space:]]*if:[[:space:]]*\$\{\{ !cancelled\(\) \}\}[[:space:]]*$'
  count_in_job "le job SQLite rejoue un seul essai X1.4" conformance 'tools/evidence/run\.sh --task X1\.4 ' 1
  count_in_job "aucun job serveur ne rejoue d'essai X1.4" postgres 'tools/evidence/run\.sh --task X1\.4 ' 0
  in_step "l'essai court a lieu même si un rejeu précédent diverge, pas sans binaire release" conformance "endurance courte sqlite" "^[[:space:]]*if:[[:space:]]*\\\$\\{\\{ !cancelled\\(\\) && steps\\.load-release\\.outcome == 'success' \\}\\}[[:space:]]*\$"
  in_step "l'essai court passe par l'enregistreur" conformance "endurance courte sqlite" 'sh tools/evidence/run\.sh --task X1\.4 '
  in_step "l'essai court rejoue le profil smoke en deux répétitions" conformance "endurance courte sqlite" '^[[:space:]]*-- python3 -I tools/bench/run\.py endurance --profile smoke --engine sqlite --runs 2[[:space:]]*$'
  in_step "l'essai court garde sa série" conformance "endurance courte sqlite" '^[[:space:]]*--out artifacts/X1\.4/sqlite-endurance-smoke[[:space:]]*$'
  # Placé avant sa compilation, l'essai serait sauté sans bruit : sa condition lit un résultat encore vide.
  order=$(job_block conformance | sed -n 's/^      - name: //p' \
    | grep -Fx -e "Programme de charge release" -e "endurance courte sqlite" | tr '\n' '|')
  if [ "$order" = "Programme de charge release|endurance courte sqlite|" ]; then ok "l'essai court suit la compilation release"
  else ko "l'essai court suit la compilation release" "ordre lu : $order"; fi
  last_step=$(job_block conformance | sed -n 's/^      - name: //p' | tail -n 1)
  if [ "$last_step" = "Preuves du run" ]; then ok "les preuves du job SQLite sont publiées après le dernier essai"
  else ko "les preuves du job SQLite sont publiées après le dernier essai" "dernière étape : $last_step"; fi
  has_not "aucune étape ne masque son échec" '^[^#]*(continue-on-error:|\|\|[[:space:]]*(true|:)([[:space:]]|$))'
  others=$(grep -Eo 'rust:[0-9][^[:space:]"]*' "$WF" | grep -Fxv "rust:$CHANNEL-bookworm" || true)
  if [ -z "$others" ]; then ok "toute mention d'image Rust suit le canal"
  else ko "toute mention d'image Rust suit le canal" "$(printf '%s' "$others" | tr '\n' ' ')"; fi
fi

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
