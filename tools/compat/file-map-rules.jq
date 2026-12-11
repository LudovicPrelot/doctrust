# Règles de statut et de tests du manifeste (docs/compatibilite-php.md § K1.2
# points 1 et 3). Une ligne « <paquet> <chemin> : <violation> » par écart, rien
# si le manifeste est conforme :
#
#   jq -r -f tools/compat/file-map-rules.jq contracts/compat/php/file-map.json
#
# pending : source inventoriée, pas encore portée ; ported : cible Rust présente,
# parité non démontrée ; parity : parité confirmée par au moins un test porté.
# La présence d'un fichier ou d'une méthode ne suffit pas : parity exige un test.
# Chaque test porté relie le test Rust à sa référence amont :
#   {"rust": "crates/<paquet>/{src,tests}/….rs::<test>", "upstream": "tests/….php::<méthode>"}
# Une ressource conservée (schéma, configuration) garde son chemin relatif sous
# crates/<paquet>/ et nomme son chemin public (public_path) et ses usages (used_by).
# Un fichier propre au projet (docs/moteur-rust.md § R2.1), qui n'est le miroir
# d'aucune source, est déclaré dans project_files : {"rust_target", "reason"}.
# L'existence des cibles et des tests amont, la forme et l'existence des fichiers
# propres relèvent de check-map et des tests.

def rust_ref: test("^crates/[a-z][a-z0-9_-]*/(src|tests)/.+\\.rs::[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*$");
def upstream_ref: test("^tests/.+\\.php::[A-Za-z_][A-Za-z0-9_]*$");
# Crate d'une entrée : celle du plus long préfixe de driver_crates qui couvre sa
# source dans son paquet (docs/moteur-rust.md § R3.1), sinon la crate du paquet.
def crate($drivers):
  . as $e
  | ([$drivers[]? | objects | select(. as $d | .package == $e.package and ($d.prefix | type) == "string"
       and ($d.prefix | test("^src/([A-Za-z0-9_]+/)+$")) and ($e.path | startswith($d.prefix)))]
     # Le premier des plus longs, comme check-map.py et signatures.php.
     | sort_by(-(.prefix | length)) | first | .crate)
    // ($e.package | sub("^doctrine/"; ""));

def test_violations:
  if (.tests | type) != "array" then "tests : liste attendue"
  else .tests | to_entries[] | (.key + 1) as $n | .value
    | if type != "object" then "test \($n) : objet {rust, upstream} attendu"
      else
        (if (.rust | type) == "string" and (.rust | rust_ref) then empty
         else "test \($n) : rust absent ou mal formé (crates/<paquet>/{src,tests}/….rs::<test>)" end),
        (if (.upstream | type) == "string" and (.upstream | upstream_ref) then empty
         else "test \($n) : upstream absent ou mal formé (tests/….php::<méthode>)" end)
      end
  end;

def status_violations($statuses):
  (.status as $s | if ($s | type) == "string" and ($statuses | has($s)) then empty
   else "statut inconnu « \(.status) »" end),
  test_violations,
  (if .status == "parity" and ([.tests[]? | objects] | length) == 0 then "parity sans test référencé" else empty end);

def resource_violations($drivers):
  crate($drivers) as $crate
  | (if .rust_target == "crates/\($crate)/\(.path)" then empty
   else "rust_target attendue crates/\($crate)/\(.path)" end),
  (if (.public_path | type) == "string" and .public_path != "" then empty else "public_path absent ou vide" end),
  (if (.used_by | type) == "array" then empty else "used_by : liste attendue" end);

(.statuses // {}) as $statuses
| (.driver_crates // []) as $drivers
| (if ($statuses | keys) == ["parity", "pending", "ported"] then empty
   else "manifeste : statuts pending, ported et parity attendus" end),
  (if (.resources | type) == "array" then empty else "manifeste : section resources attendue" end),
  (.files[]? | "\(.package) \(.path) : " + status_violations($statuses)),
  (.resources[]? | "\(.package) \(.path) : " + (resource_violations($drivers), status_violations($statuses))),
  (if (.project_files | type) != "array" then "manifeste : section project_files attendue"
   else .project_files | to_entries[] | (.key + 1) as $n | .value
     | if type != "object" or (.rust_target | type) != "string" then "project_files \($n) : objet {rust_target, reason} attendu"
       elif (.reason | type) == "string" and .reason != "" then empty
       else "project_files \(.rust_target) : reason absente ou vide" end
   end)
