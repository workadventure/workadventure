#!/bin/sh
# Creates the admin account used by the pusher and issues it a Synapse admin token (MAS has no password login here).
# The token is written to /mas-token/token, where the play container reads it at startup.
set -e
CONFIG=/mas/config.yaml
until mas-cli manage list-admin-users --config "$CONFIG" >/dev/null 2>&1; do sleep 1; done
if [ -s /mas-token/token ]; then echo "Admin token already issued"; exit 0; fi
# MAS asks Synapse whether the localpart is free: retry until Synapse is up (it installs packages on startup).
until mas-cli manage register-user --config "$CONFIG" --yes --admin "${MATRIX_ADMIN_USER}" 2>&1 | grep -qE "User registered|User already exists"; do
    sleep 3
done
mas-cli manage issue-compatibility-token --config "$CONFIG" --yes-i-want-to-grant-synapse-admin-privileges "${MATRIX_ADMIN_USER}" WORKADVENTURE_SERVICES 2>&1 \
  | grep -o 'mct_[A-Za-z0-9_]*' | head -n1 > /mas-token/token
test -s /mas-token/token
echo "Admin token issued"
