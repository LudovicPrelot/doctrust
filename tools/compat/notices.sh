#!/bin/sh
# Génère THIRD_PARTY_NOTICES.md depuis sources.json (docs/compatibilite-php.md § K1.1 point 1).
#
#   sh tools/compat/notices.sh [--sources <sources.json>] > THIRD_PARTY_NOTICES.md
#
# Pour chaque dépôt de sources.json, lit dans le checkout <php_root>/<directory>
# le composer.json et le fichier de licence de la révision épinglée, depuis Git
# (blobs, pas l'arbre de travail : fins de ligne et état local n'y entrent pas).
# Écrit le Markdown sur stdout. Rend 1 si une révision ou une licence est
# introuvable (paquet nommé sur stderr), 2 en usage invalide.
# Dépendances hôte : sh, git, jq.
set -u

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd) || exit 2
sources="$ROOT_DIR/sources.json"

while [ $# -gt 0 ]; do
  case $1 in
    --sources) [ $# -ge 2 ] || { echo 'notices.sh: --sources demande un fichier' >&2; exit 2; }; sources=$2; shift 2 ;;
    *) sed -n '4p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done
[ -f "$sources" ] || { echo "notices.sh: $sources introuvable" >&2; exit 2; }

php_root="$ROOT_DIR/$(jq -r .php_root "$sources")"
[ -d "$php_root" ] || { echo "notices.sh: $php_root introuvable" >&2; exit 2; }

cat <<'EOF'
# Notices de tiers

Doctrust traduit en Rust des sources des paquets Doctrine ci-dessous et s’y
réfère pour ses contrats de compatibilité. Chaque paquet garde sa licence et sa
provenance : dépôt d’origine, version et commit épinglés dans `sources.json`.
Le texte de licence est celui du dépôt à ce commit.

Fichier généré par `sh tools/compat/notices.sh` (voir README) ;
`sh tools/compat/tests/notices_test.sh` vérifie qu’il est à jour.
EOF

status=0
n=$(jq '.repositories | length' "$sources")
i=0
while [ "$i" -lt "$n" ]; do
  entry=$(jq -c ".repositories[$i]" "$sources")
  i=$((i + 1))
  pkg=$(printf '%s' "$entry" | jq -r .package)
  dir="$php_root/$(printf '%s' "$entry" | jq -r .directory)"
  rev=$(printf '%s' "$entry" | jq -r .revision)
  if ! git -C "$dir" cat-file -e "$rev^{commit}" 2>/dev/null; then
    echo "notices.sh: $pkg : révision $rev introuvable dans $dir" >&2
    status=1
    continue
  fi
  license_file=$(git -C "$dir" ls-tree --name-only "$rev" | grep -E '^(LICENSE|LICENCE|COPYING)(\.(txt|md))?$' | head -n 1)
  if [ -z "$license_file" ]; then
    echo "notices.sh: $pkg : aucun fichier de licence à $rev" >&2
    status=1
    continue
  fi
  if ! spdx=$(git -C "$dir" show "$rev:composer.json" 2>/dev/null |
    jq -er '.license | if type == "array" then join(" OR ") else . end | strings | select(. != "")'); then
    echo "notices.sh: $pkg : aucune licence déclarée dans composer.json à $rev" >&2
    status=1
    continue
  fi
  printf '\n## %s\n\n' "$pkg"
  printf -- '- Origine : %s\n' "$(printf '%s' "$entry" | jq -r .origin)"
  printf -- '- Version : %s\n' "$(printf '%s' "$entry" | jq -r '.version // "non publiée"')"
  printf -- '- Commit : `%s`\n' "$rev"
  printf -- '- Licence : %s (`%s`, déclarée dans `composer.json`)\n' "$spdx" "$license_file"
  printf -- '- Rôle : %s\n' "$(printf '%s' "$entry" | jq -r .role)"
  outside=$(printf '%s' "$entry" | jq -r '.outside_combination // empty')
  [ -z "$outside" ] || printf -- '- Hors combinaison : %s\n' "$outside"
  printf '\n```text\n'
  # Texte tel que versionné, fins de ligne normalisées et blancs finaux retirés.
  git -C "$dir" show "$rev:$license_file" | sed 's/\r$//; s/[[:space:]]*$//' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
  printf '```\n'
done
exit "$status"
