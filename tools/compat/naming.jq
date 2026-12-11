# Règles de nommage Rust des symboles d'un profil (docs/compatibilite-php.md § K1.2
# point 2). Lancé par tools/compat/naming.sh avec --slurpfile profile, surface et map.
#
# Symbole : mirrored (doctrine/orm ou doctrine/dbal : type calqué dans le fichier
# miroir de file-map.json), php_dependency (paquet Doctrine de la combinaison non
# porté, fourni tel quel côté PHP) ou outside_combination (hors combinaison).
# Méthode : kept (identifiant PHP conservé), raw_identifier (mot réservé Rust :
# r#nom) ou runtime (méthode magique ou héritée du runtime PHP : nom observable
# gardé à la frontière, implémentation Rust associée dans rust, ou null si la
# façade la porte seule). La signature PHP exacte est recopiée de surface.json.

def keywords: ["as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
  "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self",
  "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await",
  "dyn", "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
  "virtual", "yield", "try", "gen"];
# Mots qu'aucun identifiant brut n'accepte.
def unrawable: ["self", "Self", "super", "crate", "_"];
def magic: {"__construct": "new", "__toString": "to_string", "__clone": "clone", "__invoke": "call", "__destruct": "drop"};
def ported: ["doctrine/orm", "doctrine/dbal"];
# Exemples nommés par docs/compatibilite-php.md § K1.2 point 2, couverts même si le profil ne les appelle pas.
def examples: [{"symbol": "Doctrine\\DBAL\\Connection", "method": "executeQuery"}];

def type_flags($t):
  if $t == null or $t == "mixed" then ["dynamic"]
  else (if ($t | startswith("?")) or ($t | split("|") | index("null")) then ["nullable"] else [] end)
     + (if ($t | contains("|")) then ["union"] else [] end)
     + (if $t == "static" or $t == "self" then ["static_return"] else [] end)
  end;

def representation($php):
  if . == null then []
  else ([.parameters[] | type_flags(.type)[], (if .optional then "optional" else empty end),
          (if .variadic then "variadic" else empty end), (if .by_ref then "by_ref" else empty end)]
        + (if .by_ref_return then ["by_ref"] else [] end)
        + (if .return_type == null and ($php | startswith("__")) then [] else type_flags(.return_type) end))
       | unique
  end;

($surface[0].classes | map({key: .name, value: .}) | from_entries) as $classes
| ($map[0].files | map(.symbols[] as $s | {key: $s.name, value: .}) | from_entries) as $files
# Signature : celle de la classe déclarante si elle est inventoriée, sinon celle d'une
# classe concrète du port qui implémente le symbole (méthode d'interface héritée).
| def signature($symbol; $method):
    [($classes[$method.declaring_class] // empty | select(.methods[]?.name == $method.name)),
     ($surface[0].classes[] | select(.abstract == false and ((.interfaces // []) | index($symbol))
       and (.methods | any(.name == $method.name))))]
    | first // null
    | if . == null then {from: null, signature: null}
      else {from: .name, signature: (.methods[] | select(.name == $method.name))} end;
  def method($symbol):
    . as $m
    | signature($symbol; $m) as $sig
    | (if (magic | has($m.name)) then {rule: "runtime", rust: magic[$m.name]}
       elif ($m.declaring_package == null and ($m.declaring_class | contains("\\") | not)) then {rule: "runtime", rust: null}
       elif (keywords | index($m.name)) then
         (if (unrawable | index($m.name)) then {rule: "runtime", rust: null} else {rule: "raw_identifier", rust: "r#\($m.name)"} end)
       else {rule: "kept", rust: $m.name} end) as $r
    | {php: $m.name, rust: $r.rust, rule: $r.rule, declaring_class: $m.declaring_class,
       allow_non_snake_case: (($r.rust // "") | test("[A-Z]")),
       representation: ($sig.signature | representation($m.name)),
       signature_from: $sig.from, signature: $sig.signature};
  ($profile[0].symbols + [examples[] | .symbol as $n
     | select($classes[$n] != null and (any($profile[0].symbols[]; .name == $n) | not))
     | {name: .symbol, kind: $classes[.symbol].kind, package: $classes[.symbol].package, status: "in_combination", methods: []}]) as $symbols
| [$symbols[] | . as $s
    | ([.methods[]] + [examples[] | select(.symbol == $s.name) | .method as $n
        | select(any($s.methods[]; .name == $n) | not) | {name: .method, declaring_class: $s.name, declaring_package: $s.package}]) as $methods
    | if (.package | IN(ported[])) and .status == "in_combination" then
        $files[.name] as $f
        | {name, kind, package, rule: "mirrored", rust_target: $f.rust_target,
           # La crate est celle de la cible : celle du paquet, ou celle d'un pilote
           # (driver_crates, docs/moteur-rust.md § R3.1).
           rust_path: (((($f.rust_target | capture("^crates/(?<crate>[a-z][a-z0-9-]*)/src/(?<module>.+)\\.rs$"))
               // error("naming: cible Rust hors convention : \($f.rust_target)"))
             | "doctrust_\(.crate | gsub("-"; "_"))::\(.module | gsub("/"; "::"))")
             + "::" + (.name | split("\\") | last)),
           methods: ([$methods[] | method($s.name)] | sort_by(.php))}
      elif .status == "in_combination" then
        {name, kind, package, rule: "php_dependency", rust_target: null, rust_path: null, methods: []}
      else
        {name, kind, package, rule: "outside_combination", rust_target: null, rust_path: null, methods: []}
      end] as $out
| {
    schema_version: 1,
    generator: "tools/compat/naming.sh",
    profile: {name: $profile[0].application.name, commit: $profile[0].application.commit},
    rules: {
      symbols: {
        mirrored: "type calqué de doctrine/orm ou doctrine/dbal : même nom de type dans le fichier miroir de file-map.json (rust_target), module déclaré par #[path]",
        php_dependency: "paquet Doctrine de la combinaison non porté (collections, persistence, bundle) : fourni tel quel côté PHP, la façade s'appuie dessus",
        outside_combination: "symbole hors combinaison de référence (fixtures, migrations, pont Symfony) : hors du port"
      },
      methods: {
        kept: "identifiant PHP conservé ; #[allow(non_snake_case)] posé sur la seule méthode calquée quand il contient une majuscule",
        raw_identifier: "mot réservé Rust : identifiant brut r#nom, nom PHP inchangé à la frontière",
        runtime: "méthode magique ou héritée du runtime PHP : nom observable gardé par la façade, implémentation Rust dans rust (null : portée par la façade seule)"
      },
      representation: {
        optional: "paramètre facultatif : Option<T> côté Rust ; la valeur par défaut PHP reste dans signature et la façade l'applique",
        nullable: "type ?T ou union avec null : Option<T>",
        union: "union de types : enum Rust dédiée, une variante par type",
        dynamic: "mixed ou non typé : valeur dynamique du moteur (modèle des valeurs, R2.1)",
        variadic: "paramètre variadique : Vec<T> en dernière position",
        by_ref: "passage ou retour par référence : &mut T, la façade recopie la valeur",
        static_return: "retour fluide static ou self : Self ou &mut Self"
      },
      boundary: {
        named_arguments: "noms et ordre des paramètres conservés dans signature ; la façade résout un appel nommé vers la position Rust",
        case_insensitive_calls: "PHP résout méthodes et classes sans tenir compte de la casse ; la façade ramène l'appel à l'identifiant canonique",
        inherited_from_dependency: "méthode héritée d'un paquet php_dependency (persistence) sans classe concrète du port qui la redéclare : signature_from null, la signature fait foi dans ce paquet",
        collisions: "deux méthodes d'un symbole vers le même identifiant Rust sont listées dans collisions et doivent être résolues avant le portage"
      }
    },
    examples: examples,
    symbols: $out,
    collisions: [$out[] | .name as $n | .methods | map(select(.rust != null)) | group_by(.rust)[]
      | select(length > 1) | {symbol: $n, rust: .[0].rust, php: map(.php)}]
  }
