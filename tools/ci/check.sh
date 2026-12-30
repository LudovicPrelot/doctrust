#!/bin/sh
# Contrôles de qualité minimale de Doctrust (docs/plan.md § E0.3).
# Usage : sh tools/ci/check.sh [fmt] [clippy] [test] [postgres]
#         (sans argument : fmt, clippy et test)
# S'exécute là où la chaîne de rust-toolchain.toml est disponible : conteneur
# rust:<canal>-bookworm, poste avec rustup ou CI. Un contrôle en échec
# n'interrompt pas les suivants ; le code retour vaut 1 si l'un d'eux échoue,
# 2 pour un contrôle inconnu. Aucun contrôle ne réécrit Cargo.lock (--locked).
#
# test compile tout le workspace et exécute ce qui tourne sans serveur : les tests
# PostgreSQL y sont compilés mais signalés ignorés. postgres (docs/moteur-rust.md
# § R3.3) exécute ces tests sur un serveur réel, avec la feature test-postgres : ceux
# du pilote, ceux du programme de charge X1.3 (crates/load) et ceux du programme de
# conformité X1.2 (crates/conformance). Il exige ORM_TEST_POSTGRES_URL et échoue en le
# disant si elle manque.
set -u

CDPATH= cd -- "$(dirname -- "$0")/../.." && [ -f Cargo.toml ] || exit 2

run_control() { # run_control <nom>
  case $1 in
    fmt) cargo fmt --all -- --check ;;
    clippy) cargo clippy --locked --workspace --all-targets -- -D warnings ;;
    test) cargo test --locked --workspace ;;
    postgres)
      if [ -z "${ORM_TEST_POSTGRES_URL:-}" ]; then
        printf 'check: ORM_TEST_POSTGRES_URL absente : aucun serveur PostgreSQL à tester (sh tools/db/postgres-test.sh up)\n' >&2
        return 1
      fi
      cargo test --locked -p doctrust-driver-postgres -p doctrust-load -p doctrust-conformance \
        --features doctrust-driver-postgres/test-postgres,doctrust-load/test-postgres,doctrust-conformance/test-postgres ;;
  esac
}

[ $# -gt 0 ] || set -- fmt clippy test
for control in "$@"; do
  case $control in
    fmt | clippy | test | postgres) ;;
    *) printf 'check: contrôle inconnu « %s » (attendus : fmt, clippy, test, postgres)\n' "$control" >&2; exit 2 ;;
  esac
done

status=0
for control in "$@"; do
  printf '::: check %s\n' "$control"
  if run_control "$control"; then
    printf 'check %s: ok\n' "$control"
  else
    printf 'check %s: ECHEC\n' "$control"
    status=1
  fi
done
exit "$status"
