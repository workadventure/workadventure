#!/usr/bin/env sh
# Deployment and rehearsal scripts need the same protocol version as the TypeScript images.
exec sh "$(dirname "$0")/../messages/api-version.sh"
