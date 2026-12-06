#!/bin/sh
# Contrôles de qualité minimale de Doctrust (docs/plan.md § E0.3).
# Usage : sh tools/ci/check.sh [fmt] [clippy] [test]   (sans argument : les trois)
# S'exécute là où la chaîne de rust-toolchain.toml est disponible : conteneur
# rust:<canal>-bookworm, poste avec rustup ou CI. Un contrôle en échec
# n'interrompt pas les suivants ; le code retour vaut 1 si l'un d'eux échoue,
# 2 pour un contrôle inconnu. Aucun contrôle ne réécrit Cargo.lock (--locked).
set -u

CDPATH= cd -- "$(dirname -- "$0")/../.." && [ -f Cargo.toml ] || exit 2

run_control() { # run_control <nom>
  case $1 in
    fmt) cargo fmt --all -- --check ;;
    clippy) cargo clippy --locked --workspace --all-targets -- -D warnings ;;
    test) cargo test --locked --workspace ;;
  esac
}

[ $# -gt 0 ] || set -- fmt clippy test
for control in "$@"; do
  case $control in
    fmt | clippy | test) ;;
    *) printf 'check: contrôle inconnu « %s » (attendus : fmt, clippy, test)\n' "$control" >&2; exit 2 ;;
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
