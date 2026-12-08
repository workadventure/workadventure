#!/busybox/sh
# Fills the folder MAS reads its templates from (templates.path in config.yaml) with MAS's own templates, then adds
# sso-skip.html to pages/sso.html: the "Continue to …?" page of the compat SSO login no longer waits for a click when
# the login goes back to the pusher's /matrix-callback. Run it with the -debug image of the MAS version in use.
# Usage: templates.sh <destination folder>, with PUSHER_URL set.
set -e
: "${PUSHER_URL:?PUSHER_URL is required}"
DEST="$1"
HERE=$(dirname "$0")
cp -r /usr/local/share/mas-cli/templates/. "$DEST/"
SSO="$DEST/pages/sso.html"
# A MAS upgrade that reshapes the page must fail here rather than silently bring the click back.
grep -q '{% endblock content %}' "$SSO"
sed "s#__MATRIX_CALLBACK__#${PUSHER_URL%/}/matrix-callback#" "$HERE/sso-skip.html" > /tmp/sso-skip.html
awk 'index($0, "{% endblock content %}") { while ((getline line < "/tmp/sso-skip.html") > 0) print line } { print }' \
    "$SSO" > /tmp/sso.html
cat /tmp/sso.html > "$SSO"
echo "MAS templates ready in $DEST (compat SSO page skipped for ${PUSHER_URL%/}/matrix-callback)"
