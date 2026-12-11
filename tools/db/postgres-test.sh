#!/bin/sh
# Instance PostgreSQL jetable des tests de pilote (docs/moteur-rust.md § R3.1).
#
#   sh tools/db/postgres-test.sh up     # démarre, attend, crée le rôle de test
#   sh tools/db/postgres-test.sh env    # chemin du fichier d'environnement (--env-file)
#   sh tools/db/postgres-test.sh down   # supprime conteneur, réseau et fichier
#
# Le conteneur $CONTAINER (image $IMAGE) vit sur le réseau docker $NETWORK, sans port
# publié sur l'hôte. Le rôle doctrust_test n'est ni superutilisateur, ni créateur de
# bases ou de rôles ; il possède la base doctrust_test, où chaque test crée son schéma.
# Les mots de passe sont tirés au hasard à chaque `up`. L'URL n'est écrite que dans un
# fichier d'environnement privé (mode 600, créé exclusivement, jamais à travers un lien)
# hors du dépôt, dans un dossier de l'utilisateur, à passer par --env-file : elle
# n'apparaît ni dans une ligne de commande, ni dans les preuves.
set -eu

IMAGE=${DOCTRUST_PG_IMAGE:-postgres:18.3-trixie}
CONTAINER=doctrust-pg-test
NETWORK=doctrust-test
RUNTIME_DIR=${XDG_RUNTIME_DIR:-$HOME/.cache}
ENV_FILE=${DOCTRUST_PG_ENV:-${RUNTIME_DIR%/}/doctrust-pg-test.env}

secret() { od -An -N16 -tx1 /dev/urandom | tr -d ' \n'; }

# private_file <chemin> : fichier vide neuf en mode 600 ; refuse un lien symbolique.
private_file() {
  [ ! -L "$1" ] || { echo "postgres-test: $1 est un lien symbolique, refusé" >&2; exit 1; }
  rm -f "$1"
  (umask 077 && set -C && : > "$1")
}

up() {
  docker network inspect "$NETWORK" >/dev/null 2>&1 || docker network create "$NETWORK" >/dev/null
  docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
  admin=$(secret)
  user=$(secret)
  # Mot de passe administrateur passé par fichier d'environnement, pas par -e ; le
  # fichier est supprimé à la sortie, même en échec.
  admin_file=$(umask 077 && mktemp)
  trap 'rm -f "$admin_file"' EXIT
  printf 'POSTGRES_PASSWORD=%s\n' "$admin" > "$admin_file"
  docker run -d --name "$CONTAINER" --network "$NETWORK" --env-file "$admin_file" \
    --tmpfs /var/lib/postgresql "$IMAGE" >/dev/null
  rm -f "$admin_file"
  tries=0
  until docker exec "$CONTAINER" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do
    tries=$((tries + 1))
    [ "$tries" -lt 60 ] || { echo "postgres-test: serveur non prêt après 60 s" >&2; exit 1; }
    sleep 1
  done
  docker exec -i "$CONTAINER" psql -q -v ON_ERROR_STOP=1 -U postgres >/dev/null <<SQL
CREATE ROLE doctrust_test LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD '$user';
CREATE DATABASE doctrust_test OWNER doctrust_test;
SQL
  mkdir -p "$(dirname -- "$ENV_FILE")"
  private_file "$ENV_FILE"
  printf 'ORM_TEST_POSTGRES_URL=postgres://doctrust_test:%s@%s:5432/doctrust_test\n' "$user" "$CONTAINER" > "$ENV_FILE"
  version=$(docker exec "$CONTAINER" postgres --version)
  echo "postgres-test: prêt ($version, réseau $NETWORK, rôle doctrust_test non privilégié)"
  echo "postgres-test: environnement dans $ENV_FILE"
}

down() {
  docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
  docker network rm "$NETWORK" >/dev/null 2>&1 || true
  rm -f "$ENV_FILE"
  echo "postgres-test: instance supprimée"
}

case ${1:-} in
  up) up ;;
  down) down ;;
  env) [ -f "$ENV_FILE" ] || { echo "postgres-test: lancer d'abord « up »" >&2; exit 1; }; echo "$ENV_FILE" ;;
  *) echo "usage : sh tools/db/postgres-test.sh up|env|down" >&2; exit 2 ;;
esac
