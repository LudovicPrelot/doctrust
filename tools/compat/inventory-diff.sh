#!/bin/sh
# Diff d'inventaire entre deux révisions amont (docs/compatibilite-php.md § K1.2,
# critère Fini).
#
#   sh tools/compat/inventory-diff.sh <ancien file-map.json> <nouveau file-map.json> > contracts/compat/php/inventory-diff.json
#   sh tools/compat/inventory-diff.sh --text <inventory-diff.json>
#   sh tools/compat/inventory-diff.sh accept <inventory-diff.json>
#
# Procédure : changer la révision dans sources.json, régénérer file-map.json
# (signatures.sh files, qui ramène à pending toute source modifiée), produire le
# diff depuis l'ancien manifeste, le relire, puis l'accepter. check-map échoue tant
# que la révision n'est pas inventoriée ou que le diff n'est pas accepté.
# Le diff liste révisions, fichiers et ressources ajoutés, supprimés, modifiés, et
# signale toute source modifiée dont la cible était ported ou parity.
# Rend 2 en usage invalide ou si jq échoue. Dépendances hôte : sh, jq.
set -u

usage() { sed -n '5,7p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }

case ${1:-} in
  --text)
    [ -f "${2:-}" ] || usage
    jq -r '(.revisions[] | "révision \(.package) \(.from) → \(.to)"),
      ("+ " + .added[]), ("- " + .removed[]),
      (.changed[] | "~ \(.package) \(.path) (était \(.previous_status)"
        + (if .ported_touched then ", cible portée touchée : \(.rust_target))" else ")" end)),
      .summary, "accepté : \(if .accepted then "oui" else "non" end)"' "$2" || exit 2
    ;;
  accept)
    [ -f "${2:-}" ] || usage
    tmp="$2.tmp"
    jq --indent 4 '.accepted = true' "$2" > "$tmp" && mv "$tmp" "$2" || { rm -f "$tmp"; exit 2; }
    ;;
  *)
    [ $# -eq 2 ] && [ -f "$1" ] && [ -f "$2" ] || usage
    jq -n --indent 4 --slurpfile old "$1" --slurpfile new "$2" '
      def key: "\(.package) \(.path)";
      def plural($n; $one; $many): "\($n) \(if $n > 1 then $many else $one end)";
      def entries($m): [$m.files[], ($m.resources // [])[]] | map({key: key, value: .}) | from_entries;
      entries($old[0]) as $o | entries($new[0]) as $n
      | ($old[0].packages | map({key: .package, value: .commit}) | from_entries) as $from
      | [($n | keys[]) as $k | select($o[$k] == null) | $k] as $added
      | [($o | keys[]) as $k | select($n[$k] == null) | $k] as $removed
      | [($n | keys[]) as $k | select($o[$k] != null and $o[$k].sha256 != $n[$k].sha256)
          | $o[$k] as $p | $n[$k]
          | {package, path, rust_target, previous_sha256: $p.sha256, sha256,
             previous_status: $p.status, status, ported_touched: ($p.status | IN("ported", "parity"))}] as $changed
      | ($changed | map(select(.ported_touched)) | length) as $touched
      | {
          schema_version: 1,
          generator: "tools/compat/inventory-diff.sh",
          accepted: false,
          revisions: [$new[0].packages[] | {package, from: $from[.package], to: .commit}],
          added: $added,
          removed: $removed,
          changed: $changed,
          summary: (plural($added | length; "ajouté"; "ajoutés") + ", "
            + plural($removed | length; "supprimé"; "supprimés") + ", "
            + plural($changed | length; "modifié"; "modifiés") + " dont "
            + plural($touched; "cible portée touchée"; "cibles portées touchées"))
        }' || exit 2
    ;;
esac
