#!/bin/sh
# Enregistreur de preuves Doctrust (docs/plan.md § E0.2).
#
#   tools/evidence/run.sh --task <ID> [options] -- <commande> [arguments...]
#   tools/evidence/run.sh --print-root
#
# Chaque exécution reçoit son dossier <racine>/<ID>/<run-id>/, où run-id vaut
# <date UTC>-<commit abrégé>, suffixé -2, -3… en cas de collision. La racine est
# $DOCTRUST_ARTIFACTS, sinon artifacts/ du checkout principal (dossier parent du
# git common dir), pour que les preuves survivent à la suppression d'un worktree.
# Le chemin du dossier est écrit sur stderr : « preuve: <chemin> ».
set -u

usage() {
  sed -n '3,5p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 64
}

die() { printf 'run.sh: %s\n' "$1" >&2; exit "${2:-64}"; }

artifacts_root() {
  if [ -n "${DOCTRUST_ARTIFACTS:-}" ]; then
    printf '%s\n' "$DOCTRUST_ARTIFACTS"
    return
  fi
  common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) \
    || die "hors d'un dépôt Git : définir DOCTRUST_ARTIFACTS" 69
  printf '%s/artifacts\n' "$(dirname "$common")"
}

valid_task_id() {
  case $1 in
    ''|.|..|*..*) return 1 ;;
  esac
  printf '%s' "$1" | grep -Eq '^[A-Za-z0-9][A-Za-z0-9._-]*$'
}

task=
while [ $# -gt 0 ]; do
  case $1 in
    --print-root) artifacts_root; exit 0 ;;
    --task) [ $# -ge 2 ] || usage; task=$2; shift 2 ;;
    --) shift; break ;;
    *) usage ;;
  esac
done
[ $# -gt 0 ] || usage
valid_task_id "$task" || die "ID de tâche invalide : « $task »"

root=$(artifacts_root) || exit $?
stamp=${DOCTRUST_RUN_STAMP:-$(date -u +%Y%m%dT%H%M%SZ)}
revision=$(git rev-parse --short HEAD 2>/dev/null) || revision=nocommit
mkdir -p "$root/$task" || die "impossible de créer $root/$task" 73

# mkdir est atomique : deux runs simultanés ne partagent jamais un dossier.
run_id="$stamp-$revision"
n=1
while ! mkdir "$root/$task/$run_id" 2>/dev/null; do
  n=$((n + 1))
  [ "$n" -le 99 ] || die "trop de collisions pour $stamp-$revision" 73
  run_id="$stamp-$revision-$n"
done
dir="$root/$task/$run_id"

# Citation shell d'un argument : rejouable par copier-coller.
quote() {
  case $1 in
    '') printf "''" ;;
    *[!A-Za-z0-9_./:=@%+,-]*) printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")" ;;
    *) printf '%s' "$1" ;;
  esac
}

command_line=
for arg in "$@"; do
  command_line="$command_line${command_line:+ }$(quote "$arg")"
done
{
  printf '# cwd: %s\n' "$PWD"
  printf '%s\n' "$command_line"
} >"$dir/commands.txt"

"$@" >"$dir/stdout.log" 2>"$dir/stderr.log"
rc=$?

# Les journaux restent lisibles par l'appelant une fois enregistrés.
cat "$dir/stdout.log"
cat "$dir/stderr.log" >&2
printf 'preuve: %s\n' "$dir" >&2
exit "$rc"
