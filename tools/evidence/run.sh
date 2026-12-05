#!/bin/sh
# Enregistreur de preuves Doctrust (docs/plan.md § E0.2).
#
#   tools/evidence/run.sh --task <ID> [options] -- <commande> [arguments...]
#   tools/evidence/run.sh --print-root
#
# Options (toutes facultatives sauf --task) :
#   --param clé=valeur   paramètre non sensible (répétable ; clé secrète masquée)
#   --seed N             graine du scénario
#   --toolchain TEXTE    chaîne de compilation (ex. image rust:1.99.1-bookworm)
#   --server TEXTE       version du serveur de base de données
#   --driver TEXTE       version d'un pilote (répétable)
#   --scope TEXTE        scope affecté, repris dans la fiche de reprise
#   --tried TEXTE        correction déjà essayée (répétable)
#   --next TEXTE         prochaine action vérifiable en cas d'échec
#
# Produit commands.txt, stdout.log, stderr.log, run.json et, en échec, reprise.md.
# Rend le code retour de la commande ; 64 pour un usage invalide.
#
# Chaque exécution reçoit son dossier <racine>/<ID>/<run-id>/, où run-id vaut
# <date UTC>-<commit abrégé>, suffixé -2, -3… en cas de collision. La racine est
# $DOCTRUST_ARTIFACTS, sinon artifacts/ du checkout principal (dossier parent du
# git common dir), pour que les preuves survivent à la suppression d'un worktree.
# Le chemin du dossier est écrit sur stderr : « preuve: <chemin> ».
set -u

usage() {
  sed -n '3,18p' "$0" | sed 's/^# \{0,1\}//' >&2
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

# Masquage des secrets (docs/plan.md § E0.2 : DSN avec secrets et jetons hors des
# preuves). Filtre stdin → stdout. Masque, en gardant la clé lisible :
# - les valeurs des variables d'environnement dont le nom désigne un secret ;
# - le mot de passe d'une URL (scheme://user:***@hôte) ;
# - les affectations CLE=valeur dont la clé désigne un secret ;
# - les jetons des en-têtes Authorization (Bearer, Basic).
SECRET_NAME='PASSWORD|PASSWD|SECRET|TOKEN|API_?KEY|CREDENTIAL'
redact() {
  SECRET_NAME=$SECRET_NAME perl -pe '
    BEGIN {
      my $n = $ENV{SECRET_NAME};
      @values = sort { length($b) <=> length($a) }
        grep { defined && length >= 4 }
        map { $ENV{$_} } grep { $_ ne "SECRET_NAME" && /$n/i } keys %ENV;
    }
    my $n = $ENV{SECRET_NAME};
    for my $v (@values) { s/\Q$v\E/***/g }
    s{(\b[a-z][a-z0-9+.-]*://[^\s:/@]*:)[^\s@/]+@}{$1***@}gi;
    s{\b([A-Za-z0-9_]*(?:$n)[A-Za-z0-9_]*)=[^\s\x27"]+}{$1=***}gi;
    s{\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+}{$1 ***}g;
  '
}

is_secret_name() { printf '%s' "$1" | grep -Eqi "$SECRET_NAME"; }

valid_task_id() {
  case $1 in
    ''|.|..|*..*) return 1 ;;
  esac
  printf '%s' "$1" | grep -Eq '^[A-Za-z0-9][A-Za-z0-9._-]*$'
}

NL='
'
task=
scope=
tried=
next_action=
toolchain=null
server=null
seed=null
params="{}"
drivers="[]"
while [ $# -gt 0 ]; do
  case $1 in
    --print-root) artifacts_root; exit 0 ;;
    --task) [ $# -ge 2 ] || usage; task=$2; shift 2 ;;
    --toolchain) [ $# -ge 2 ] || usage; toolchain=$(jq -n --arg v "$2" '$v'); shift 2 ;;
    --server) [ $# -ge 2 ] || usage; server=$(jq -n --arg v "$2" '$v'); shift 2 ;;
    --scope) [ $# -ge 2 ] || usage; scope=$2; shift 2 ;;
    --tried) [ $# -ge 2 ] || usage; tried="$tried${tried:+$NL}$2"; shift 2 ;;
    --next) [ $# -ge 2 ] || usage; next_action=$2; shift 2 ;;
    --seed) [ $# -ge 2 ] || usage; seed=$(jq -n --arg v "$2" '$v'); shift 2 ;;
    --driver) [ $# -ge 2 ] || usage; drivers=$(printf '%s' "$drivers" | jq -c --arg v "$2" '. + [$v]'); shift 2 ;;
    --param)
      [ $# -ge 2 ] || usage
      case $2 in
        [A-Za-z_]*=*) ;;
        *) die "paramètre attendu sous la forme clé=valeur : « $2 »" ;;
      esac
      value=${2#*=}
      if is_secret_name "${2%%=*}"; then value='***'; fi
      params=$(printf '%s' "$params" | jq -c --arg k "${2%%=*}" --arg v "$value" '. + {($k): $v}')
      shift 2 ;;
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

# État Git et hôte relevés avant l'exécution : c'est le point de départ du run.
commit=$(git rev-parse HEAD 2>/dev/null) || commit=
branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null) || branch=
git_status=$(git status --porcelain=v1 2>/dev/null) || git_status=
distribution=
if [ -r /etc/os-release ]; then
  distribution=$(. /etc/os-release && printf '%s' "${PRETTY_NAME:-}")
fi

started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
"$@" >"$dir/stdout.log" 2>"$dir/stderr.log"
rc=$?
finished_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)

# Les secrets sont masqués avant toute empreinte ou lecture des journaux.
for f in commands.txt stdout.log stderr.log; do
  redact <"$dir/$f" >"$dir/$f.tmp" && mv "$dir/$f.tmp" "$dir/$f"
done

# Compteurs lus sur les lignes « test result: » de cargo test, cumulées sur tous
# les binaires. Sans ligne de résultat, les compteurs valent null.
counts=$(cat "$dir/stdout.log" "$dir/stderr.log" | awk '
  /^test result: / {
    seen = 1
    for (i = 2; i <= NF; i++) {
      v = $(i - 1) + 0
      if ($i ~ /^passed;?$/) p += v
      else if ($i ~ /^failed;?$/) f += v
      else if ($i ~ /^ignored;?$/) s += v
    }
  }
  END {
    if (seen) printf "{\"passed\":%d,\"failed\":%d,\"skipped\":%d}", p, f, s
    else printf "{\"passed\":null,\"failed\":null,\"skipped\":null}"
  }')

# Fiche de reprise d'un échec (docs/plan.md § E0.2 point 3), tirée des journaux
# déjà masqués : code, symptôme, scope, corrections essayées, action suivante.
if [ "$rc" -ne 0 ]; then
  symptom=$(cat "$dir/stdout.log" "$dir/stderr.log" \
    | grep -E 'FAILED$|panicked|^error|^Error|error\[|: error' | head -n 20)
  [ -n "$symptom" ] || symptom=$(tail -n 10 "$dir/stderr.log")
  [ -n "$symptom" ] || symptom=$(tail -n 10 "$dir/stdout.log")
  {
    printf '# Reprise %s %s\n\n' "$task" "$run_id"
    printf -- '- Code retour : %s\n' "$rc"
    printf -- '- Scope affecté : %s\n' "${scope:-non renseigné}"
    printf -- '- Prochaine action : %s\n\n' \
      "${next_action:-analyser le symptôme ci-dessous dans stdout.log et stderr.log, puis relancer}"
    printf '## Symptôme\n\n```text\n%s\n```\n\n' "${symptom:-aucune sortie}"
    printf '## Corrections essayées\n\n'
    if [ -n "$tried" ]; then
      printf '%s\n' "$tried" | sed 's/^/- /'
    else
      printf -- '- aucune\n'
    fi
    printf '\n## Relance\n\n```sh\ncd %s && %s\n```\n' "$(quote "$PWD")" "$command_line"
  } | redact >"$dir/reprise.md"
fi

# Cas ignorés : « test <nom> ... ignored[, <motif>] ». Un cas sans motif est signalé.
skipped=$(cat "$dir/stdout.log" "$dir/stderr.log" | sed -n 's/^test \(.*\) \.\.\. ignored\(, \(.*\)\)\{0,1\}$/\1\t\3/p' \
  | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t") | {name: .[0], reason: (if .[1] == "" then null else .[1] end)})')

files=$(cd "$dir" && for f in *; do
  [ "$f" = run.json ] && continue
  printf '%s\t%s\t%s\n' "$f" "$(sha256sum "$f" | cut -d' ' -f1)" "$(wc -c <"$f" | tr -d ' ')"
done | LC_ALL=C sort | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t") | {path: .[0], sha256: .[1], bytes: (.[2] | tonumber)})')

jq -n \
  --arg task_id "$task" --arg run_id "$run_id" \
  --arg commit "$commit" --arg short "$revision" \
  --arg branch "$branch" --arg git_status "$git_status" \
  --arg os "$(uname -s)" --arg kernel "$(uname -r)" --arg arch "$(uname -m)" \
  --arg distribution "$distribution" \
  --argjson toolchain "$toolchain" --argjson server "$server" --argjson drivers "$drivers" \
  --arg cwd "$PWD" --arg command_line "$command_line" \
  --argjson params "$params" --argjson seed "$seed" \
  --arg started_at "$started_at" --arg finished_at "$finished_at" \
  --argjson skipped "$skipped" \
  --argjson exit_code "$rc" --argjson counts "$counts" --argjson files "$files" \
  --argjson command "$(printf '%s\0' "$@" | jq -Rsc 'split("\u0000") | .[:-1]')" \
  '
  def nullable: if . == "" then null else . end;
  {
    format_version: 1,
    task_id: $task_id,
    run_id: $run_id,
    revision: {commit: ($commit | nullable), short: $short},
    git: {
      branch: ($branch | nullable),
      dirty: ($git_status != ""),
      status: ($git_status | split("\n") | map(select(length > 0)))
    },
    host: {os: $os, kernel: $kernel, arch: $arch, distribution: ($distribution | nullable)},
    toolchain: $toolchain,
    server: $server,
    drivers: $drivers,
    cwd: $cwd,
    command: $command,
    command_line: $command_line,
    params: $params,
    seed: $seed,
    started_at: $started_at,
    finished_at: $finished_at,
    exit_code: $exit_code,
    counts: $counts,
    skipped: $skipped,
    warnings: [$skipped[] | select(.reason == null) | "cas ignoré sans motif : \(.name)"],
    files: $files
  }' | redact >"$dir/run.json"

# Les journaux restent lisibles par l'appelant une fois enregistrés.
cat "$dir/stdout.log"
cat "$dir/stderr.log" >&2
printf 'preuve: %s\n' "$dir" >&2
exit "$rc"
