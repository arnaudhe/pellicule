#!/usr/bin/env bash
# Smoke test: starts the real binary on a throw-away media folder and checks
# the main HTTP endpoints, without and with a password.
#
#   scripts/smoke.sh [path/to/pellicule]     (default: target/debug/pellicule)
set -euo pipefail

BIN=${1:-target/debug/pellicule}
PORT=${PORT:-18080}
BASE="http://127.0.0.1:$PORT"
WORK=$(mktemp -d)
PID=""

cleanup() {
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

fail() { echo "✗ $*" >&2; [ -f "$WORK/log" ] && cat "$WORK/log" >&2; exit 1; }
ok() { echo "✓ $*"; }

# A 1×1 PNG and a subtitle-free tree.
mkdir -p "$WORK/media/2025/Été à la plage" "$WORK/cache"
echo 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC' \
  | base64 -d > "$WORK/media/2025/Été à la plage/plage-01.png"

start() {
  "$BIN" "$WORK/media" --port "$PORT" --title "Smoke" --cache-dir "$WORK/cache" "$@" > "$WORK/log" 2>&1 &
  PID=$!
  for _ in $(seq 50); do
    curl -fs -o /dev/null "$BASE/static/style.css" && return 0
    sleep 0.1
  done
  fail "le serveur n'a pas démarré"
}
stop() { kill "$PID"; wait "$PID" 2>/dev/null || true; PID=""; }
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }

# --- Without password -------------------------------------------------------
start
page=$(curl -fs "$BASE/")
ROOT=$(sed -n 's/.*data-root="\([^"]*\)".*/\1/p' <<< "$page")
[[ "$ROOT" =~ ^[A-Za-z0-9_-]{16}$ ]] || fail "identifiant racine absent de la page"
grep -q "<title>Smoke</title>" <<< "$page" || fail "titre non injecté"
grep -q 'data-confidential=""' <<< "$page" || fail "mode confidentiel actif par défaut"
ok "page d'accueil"

listing=$(curl -fs "$BASE/api/dir/$ROOT")
grep -q '"name":"2025"' <<< "$listing" || fail "listing racine : $listing"
ok "listing"

results=$(curl -fs "$BASE/api/search?q=ETE%20plage")
FILE=$(sed -n 's/.*"files":\[{"id":"\([^"]*\)".*/\1/p' <<< "$results")
[ -n "$FILE" ] || fail "recherche sans résultat : $results"
ok "recherche (casse et accents ignorés)"

[ "$(code "$BASE/raw/$FILE")" = 200 ] || fail "/raw"
[ "$(curl -s -o /dev/null -w '%{content_type}' "$BASE/thumb/$FILE")" = image/jpeg ] || fail "/thumb"
[ "$(code "$BASE/api/dir/AAAAAAAAAAAAAAAA")" = 404 ] || fail "id inconnu"
[ "$(code "$BASE/raw/..%2F..%2Fetc%2Fpasswd")" = 404 ] || fail "chemin hors racine"
grep -q '"date":{"value":"[0-9-]*T[0-9:]*Z","source":"file"}' <<< "$(curl -fs "$BASE/api/media/$FILE")" \
  || fail "date du média absente"
V=$(curl -fs "$BASE/api/media/$FILE" | sed -n 's/.*"v":"\([^"]*\)".*/\1/p')
[ -n "$V" ] || fail "version du média absente"
cc() { curl -s -o /dev/null -D - "$1" | tr -d '\r' | sed -n 's/^[Cc]ache-[Cc]ontrol: //p'; }
[[ "$(cc "$BASE/raw/$FILE?v=$V")" == *immutable* ]] || fail "/raw versionné non mis en cache"
[[ "$(cc "$BASE/raw/$FILE?v=perime")" == *no-cache* ]] || fail "/raw avec version périmée mis en cache"
[[ "$(cc "$BASE/thumb/$FILE?v=$V")" == *immutable* ]] || fail "/thumb versionné non mis en cache"
ok "fichiers, miniatures, date, versions et cache, 404"
stop

# --- With password ----------------------------------------------------------
HASH=$(printf 'tournesol' | "$BIN" --hash-password)
PELLICULE_CONFIDENTIAL=1 start --password-hash "$HASH"
[ "$(code "$BASE/api/dir/$ROOT")" = 401 ] || fail "API accessible sans session"
[ "$(code "$BASE/")" = 303 ] || fail "pas de redirection vers /login"
[ "$(code -d password=faux "$BASE/login")" = 401 ] || fail "mauvais mot de passe accepté"
COOKIE=$(curl -s -D - -o /dev/null -d password=tournesol "$BASE/login" \
  | sed -n 's/^[Ss]et-[Cc]ookie: \(pellicule_session=[^;]*\).*/\1/p' | tr -d '\r')
[ -n "$COOKIE" ] || fail "pas de cookie de session"
[ "$(code -b "$COOKIE" "$BASE/api/dir/$ROOT")" = 200 ] || fail "session refusée"
ok "authentification"
curl -fs -b "$COOKIE" "$BASE/" | grep -q 'data-confidential="1"' || fail "PELLICULE_CONFIDENTIAL ignorée"
ok "mode confidentiel (variable d'environnement)"
stop

# --- Configuration file -----------------------------------------------------
# The file gives the root (relative to the file), the title, confidential mode
# and a wrong port, which the command line (--port) must override.
cat > "$WORK/pellicule.toml" <<'TOML'
root = "media"
port = 1
title = "Depuis le fichier"
confidential = true
TOML
"$BIN" --config "$WORK/pellicule.toml" --port "$PORT" --cache-dir "$WORK/cache" > "$WORK/log" 2>&1 &
PID=$!
for _ in $(seq 50); do curl -fs -o /dev/null "$BASE/static/style.css" && break; sleep 0.1; done
[ "$(code "$BASE/")" = 200 ] || fail "--config : la ligne de commande ne l'emporte pas (port)"
page=$(curl -fs "$BASE/")
grep -q "<title>Depuis le fichier</title>" <<< "$page" || fail "--config : titre du fichier ignoré"
grep -q 'data-confidential="1"' <<< "$page" || fail "--config : confidential ignoré"
stop
echo 'prot = 8080' > "$WORK/faux.toml"
if "$BIN" --config "$WORK/faux.toml" "$WORK/media" > "$WORK/log" 2>&1; then fail "clé inconnue acceptée"; fi
grep -q prot "$WORK/log" || fail "l'erreur ne nomme pas la clé inconnue"
ok "fichier de configuration (priorités, clé inconnue)"

echo "Smoke test réussi."
