#!/bin/bash
apt update
apt-get install -y gettext-base sudo wget

set -e
#set -x

# Check if all variables used in the template is defined or not
grep -o '\${[0-9A-Za-z_]*}' /data/homeserver.template.yaml | while read line
do
    line=$(echo "$line" | sed 's/^..//' | sed 's/.$//')
    if [[ -z `printenv $line` ]]; then
      echo "---------------------------------------------"
      echo "------------------- ERROR -------------------"
      echo "Environment variable $line key is not defined"
      echo "---------------------------------------------"
      exit 1
    fi
done

envsubst < /data/homeserver.template.yaml > /data/homeserver.yaml

# Wait for the OIDC mock server to be up, exit with an error after 2 minutes.
# With MAS (docker-compose.mas.yaml), Synapse has no oidc_providers and does not wait: the mock is reached through
# the reverse proxy, which the e2e stack only starts once play is up, and play waits for the admin token that MAS
# can only issue once Synapse is up.
timeout=120
elapsed=0
grep -q '^oidc_providers:' /data/homeserver.yaml && echo "Waiting for OIDC mock server to be up..."
while grep -q '^oidc_providers:' /data/homeserver.yaml && ! wget -q http://oidc.workadventure.localhost/.well-known/openid-configuration; do
    if [ $elapsed -ge $timeout ]; then
        echo "Error: OIDC mock server did not start within 2 minutes."
        exit 1
    fi
    echo "Waiting for OIDC mock server to be up..."
    sleep 1
    elapsed=$((elapsed + 1))
done
echo "OIDC mock server is up."

python -m synapse.app.homeserver \
    --config-path /data/homeserver.yaml \
    --generate-config \
    --report-stats=yes
sudo chmod -R 777 /data

# Without a password (docker-compose.mas.yaml), MAS owns the accounts and creates the admin itself.
if [ -n "${MATRIX_ADMIN_PASSWORD}" ]; then
    sleep 10 && register_new_matrix_user -c /data/homeserver.yaml -u ${MATRIX_ADMIN_USER} -p ${MATRIX_ADMIN_PASSWORD} -a &
fi
exec "/start.py"