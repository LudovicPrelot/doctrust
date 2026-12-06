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
# Rend le code retour de la commande ; 128 + signal si le run est interrompu
# (HUP, INT, TERM : le processus lancé reçoit TERM, ses descendants non ; docker
# run le relaie au conteneur ; le run est tout de même finalisé) ;
# 64 pour un usage invalide ; 70 si le masquage ou run.json échoue.
#
# Chaque exécution reçoit son dossier <racine>/<ID>/<run-id>/, où run-id vaut
# <date UTC>-<commit abrégé>, suffixé -2, -3… en cas de collision. La racine est
# $DOCTRUST_ARTIFACTS, sinon artifacts/ du checkout principal (dossier parent du
# git common dir), pour que les preuves survivent à la suppression d'un worktree.
# Le chemin du dossier est écrit sur stderr : « preuve: <chemin> ».
set -u

TAB=$(printf '\t')
ESC=$(printf '\033')
NL='
'

usage() {
  sed -n '3,21p' "$0" | sed 's/^# \{0,1\}//' >&2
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
# preuves). Filtre stdin → stdout, appliqué aux textes AVANT leur mise en JSON.
# Avec l'argument -0, les enregistrements sont séparés par NUL (un par argument).
# Masque, en gardant la clé lisible :
# - les valeurs (≥ 4 caractères) des variables d'environnement au nom de secret ;
# - le mot de passe d'une URL (scheme://user:***@hôte) ;
# - --<nom-secret>[= ]valeur et <nom-secret>[:=]valeur, valeur citée comprise ;
# - les jetons des en-têtes Authorization (Bearer, Basic).
SECRET_NAME='PASSWORD|PASSWD|SECRET|TOKEN|API_?KEY|CREDENTIAL'
redact() {
  SECRET_NAME=$SECRET_NAME perl ${1:-} -pe '
    BEGIN {
      my $n = $ENV{SECRET_NAME};
      @values = sort { length($b) <=> length($a) }
        grep { defined && length >= 4 }
        map { $ENV{$_} } grep { $_ ne "SECRET_NAME" && /$n/i } keys %ENV;
    }
    my $n = $ENV{SECRET_NAME};
    my $value = qr{(?:\x27[^\x27]*\x27|"(?:[^"\\]|\\.)*"|[^\s,;]+)};
    for my $v (@values) { s/\Q$v\E/***/g }
    s{(\b[a-z][a-z0-9+.-]*://[^\s:/@]*:)[^\s@]+@}{$1***@}gi;
    s{(--[A-Za-z0-9_-]*(?:$n)[A-Za-z0-9_-]*)(=|\s+)$value}{$1$2***}gi;
    s{(\b[A-Za-z0-9_]*(?:$n)[A-Za-z0-9_]*"?)(\s*[:=]\s*)$value}{$1$2***}gi;
    s{\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+}{$1 ***}g;
  '
}

redact_str() { printf '%s' "$1" | redact; }

# Chaîne JSON masquée, ou null pour une valeur absente.
json_str() {
  if [ -z "$1" ]; then printf 'null'; else redact_str "$1" | jq -Rsc .; fi
}

is_secret_name() { printf '%s' "$1" | grep -Eqi "$SECRET_NAME"; }

valid_task_id() {
  case $1 in
    ''|.|..|*..*|*[!A-Za-z0-9._-]*) return 1 ;;
    [A-Za-z0-9]*) return 0 ;;
    *) return 1 ;;
  esac
}

task=
scope=
tried=
next_action=
toolchain=
server=
seed=
params="{}"
drivers="[]"
while [ $# -gt 0 ]; do
  case $1 in
    --print-root) artifacts_root; exit 0 ;;
    --task) [ $# -ge 2 ] || usage; task=$2; shift 2 ;;
    --toolchain) [ $# -ge 2 ] || usage; toolchain=$2; shift 2 ;;
    --server) [ $# -ge 2 ] || usage; server=$2; shift 2 ;;
    --seed) [ $# -ge 2 ] || usage; seed=$2; shift 2 ;;
    --scope) [ $# -ge 2 ] || usage; scope=$2; shift 2 ;;
    --tried) [ $# -ge 2 ] || usage; tried="$tried${tried:+$NL}$2"; shift 2 ;;
    --next) [ $# -ge 2 ] || usage; next_action=$2; shift 2 ;;
    --driver)
      [ $# -ge 2 ] || usage
      drivers=$(printf '%s' "$drivers" | jq -c --argjson v "$(json_str "$2")" '. + [$v]')
      shift 2 ;;
    --param)
      [ $# -ge 2 ] || usage
      case $2 in
        [A-Za-z_]*=*) ;;
        *) die "paramètre attendu sous la forme clé=valeur : « $2 »" ;;
      esac
      key=${2%%=*}
      value=$(redact_str "${2#*=}")
      if is_secret_name "$key"; then value='***'; fi
      params=$(printf '%s' "$params" | jq -c --arg k "$key" --arg v "$value" '. + {($k): $v}')
      shift 2 ;;
    --) shift; break ;;
    *) usage ;;
  esac
done
[ $# -gt 0 ] || usage
valid_task_id "$task" || die "ID de tâche invalide : « $task »"

root=$(artifacts_root) || exit $?
stamp=${DOCTRUST_RUN_STAMP:-$(date -u +%Y%m%dT%H%M%SZ)}
case $stamp in
  ''|*[!0-9TZ]*) die "horodatage invalide : « $stamp »" ;;
esac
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
command_line=$(redact_str "$command_line")
cwd=$(redact_str "$PWD")
printf '# cwd: %s\n%s\n' "$cwd" "$command_line" >"$dir/commands.txt"
command_json=$(printf '%s\0' "$@" | redact -0 | jq -Rsc 'split("\u0000") | .[:-1]') \
  || die "masquage impossible : commande" 70

# État Git et hôte relevés avant l'exécution : c'est le point de départ du run.
commit=$(git rev-parse HEAD 2>/dev/null) || commit=
branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null) || branch=
# git_readable=false : dépôt illisible (hors Git, « dubious ownership »), propreté inconnue.
git_readable=true
git_status=$(git status --porcelain=v1 2>/dev/null) || { git_status=; git_readable=false; }
distribution=
if [ -r /etc/os-release ]; then
  distribution=$(. /etc/os-release && printf '%s' "${PRETTY_NAME:-}")
fi

# La commande tourne en arrière-plan pour que HUP, INT et TERM interrompent
# l'attente : elle reçoit alors TERM, et le run est finalisé (masquage, run.json).
child=
interrupted=
signal_name=
on_signal() {
  interrupted=$1
  signal_name=$2
  [ -n "$child" ] && kill -TERM "$child" 2>/dev/null
}
trap 'on_signal 129 HUP' HUP
trap 'on_signal 130 INT' INT
trap 'on_signal 143 TERM' TERM

started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
"$@" <&0 >"$dir/stdout.log" 2>"$dir/stderr.log" &
child=$!
while :; do
  wait "$child"
  rc=$?
  kill -0 "$child" 2>/dev/null || break
done
finished_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
[ -n "$interrupted" ] && rc=$interrupted
# Un second signal ne doit pas interrompre le masquage.
trap '' HUP INT TERM

# Compteurs et cas ignorés lus sur les journaux bruts normalisés (sans CR ni
# couleurs de pseudo-TTY), avant masquage : un secret court comme « test » ne
# doit pas effacer « test result: ».
normalized() {
  cat "$dir/stdout.log" "$dir/stderr.log" | tr -d '\r' | sed "s/$ESC\[[0-9;]*m//g"
}

# Lignes « test result: » de cargo test, cumulées sur tous les binaires.
counts=$(normalized | awk '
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

# « test <nom> ... ignored[, <motif>] ». Noms et motifs viennent du code source.
skipped=$(normalized \
  | sed -n "s/^test \(.*\) \.\.\. ignored\(, \(.*\)\)\{0,1\}\$/\1$TAB\3/p" \
  | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t")
      | {name: .[0], reason: (if (.[1] // "") == "" then null else .[1] end)})')

# Les secrets sont masqués avant toute empreinte ou lecture des journaux. En cas
# d'échec du masquage, le journal brut est supprimé plutôt que conservé.
for f in stdout.log stderr.log; do
  if ! redact <"$dir/$f" >"$dir/$f.tmp"; then
    rm -f "$dir/stdout.log" "$dir/stderr.log" "$dir/$f.tmp"
    die "masquage impossible : $f (journaux bruts supprimés)" 70
  fi
  mv "$dir/$f.tmp" "$dir/$f"
done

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
    [ -n "$interrupted" ] && printf -- '- Interruption : signal %s\n' "$signal_name"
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
  } | redact >"$dir/reprise.md" || die "masquage impossible : reprise.md" 70
fi

files=$(cd "$dir" && for f in *; do
  [ "$f" = run.json ] && continue
  printf '%s\t%s\t%s\n' "$f" "$(sha256sum "$f" | cut -d' ' -f1)" "$(wc -c <"$f" | tr -d ' ')"
done | LC_ALL=C sort | jq -R -s -c 'split("\n") | map(select(length > 0) | split("\t") | {path: .[0], sha256: .[1], bytes: (.[2] | tonumber)})')

# Toutes les chaînes libres sont masquées avant d'entrer dans le JSON : le texte
# JSON lui-même n'est jamais filtré, il reste donc toujours valide.
jq -n \
  --arg task_id "$task" --arg run_id "$run_id" \
  --arg commit "$commit" --arg short "$revision" \
  --argjson branch "$(json_str "$branch")" \
  --arg git_status "$(redact_str "$git_status")" --argjson git_readable "$git_readable" \
  --arg os "$(uname -s)" --arg kernel "$(uname -r)" --arg arch "$(uname -m)" \
  --argjson distribution "$(json_str "$distribution")" \
  --argjson toolchain "$(json_str "$toolchain")" \
  --argjson server "$(json_str "$server")" \
  --argjson drivers "$drivers" \
  --arg cwd "$cwd" --arg command_line "$command_line" --argjson command "$command_json" \
  --argjson params "$params" --argjson seed "$(json_str "$seed")" \
  --arg started_at "$started_at" --arg finished_at "$finished_at" \
  --argjson exit_code "$rc" --argjson counts "$counts" --argjson skipped "$skipped" \
  --arg signal "$signal_name" --argjson files "$files" \
  '
  def nullable: if . == "" then null else . end;
  {
    format_version: 1,
    task_id: $task_id,
    run_id: $run_id,
    revision: {commit: ($commit | nullable), short: $short},
    git: {
      branch: $branch,
      dirty: (if $git_readable then ($git_status != "") else null end),
      status: ($git_status | split("\n") | map(select(length > 0)))
    },
    host: {os: $os, kernel: $kernel, arch: $arch, distribution: $distribution},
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
    warnings: (
      [$skipped[] | select(.reason == null) | "cas ignoré sans motif : \(.name)"]
      + (if $counts.skipped != null and $counts.skipped != ($skipped | length)
         then ["\($counts.skipped) cas ignorés comptés, \($skipped | length) listés"] else [] end)
      + (if $signal != "" then ["run interrompu par le signal \($signal)"]
         elif $exit_code != 0 and ($counts.failed // 0) == 0
         then ["code retour \($exit_code) sans test en échec compté"] else [] end)
    ),
    files: $files
  }' >"$dir/run.json.tmp" && jq -e . "$dir/run.json.tmp" >/dev/null \
  && mv "$dir/run.json.tmp" "$dir/run.json" \
  || die "run.json invalide pour $dir" 70

# Les journaux restent lisibles par l'appelant une fois enregistrés.
cat "$dir/stdout.log"
cat "$dir/stderr.log" >&2
printf 'preuve: %s\n' "$dir" >&2
exit "$rc"
