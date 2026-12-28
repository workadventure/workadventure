#!/usr/bin/env bash
# Creates the certificate of the https dev stack (docker-compose.https.yaml), signed by the local mkcert CA.
# Run once per machine. Needs mkcert: brew install mkcert (macOS), or see https://github.com/FiloSottile/mkcert
set -euo pipefail
cd "$(dirname "$0")"
command -v mkcert >/dev/null || { echo "mkcert is not installed: see https://github.com/FiloSottile/mkcert" >&2; exit 1; }
# Adds the CA to the system and browser trust stores (asks for your password the first time).
mkcert -install
mkdir -p certs
mkcert -cert-file certs/workadventure.localhost.pem -key-file certs/workadventure.localhost-key.pem \
    "workadventure.localhost" "*.workadventure.localhost"
# The containers that call the public URLs trust the same CA.
cp "$(mkcert -CAROOT)/rootCA.pem" certs/rootCA.pem
echo "Done. Start the stack with: docker compose -f docker-compose.yaml -f docker-compose.https.yaml up -d"
