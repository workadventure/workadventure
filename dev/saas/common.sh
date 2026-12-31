# Sourced by up.sh and down.sh. Each runtime has its own project and volumes.
HERE=$(cd "$(dirname "$0")" && pwd)
SAAS_REPO=${SAAS_REPO:-/Users/yannisdiarra/Documents/Git/workadventure-saas}
GO_SRC=${GO_SRC:-$HERE/../../../lang-go/server-go}   # read-only: docker build context only
MODE=${1:-go}
case "$MODE" in
  go) PROJECT=wa-saas-go ;;
  rust)
    PROJECT=wa-saas-rust
    ROOT=$(cd "$HERE/../.." && pwd)
    WA_RUST_HASH=$("$ROOT/server-rust/api-version.sh")
    export WA_RUST_HASH
    ;;
  *) echo "usage: $0 [go|rust]" >&2; exit 2 ;;
esac
[ -f "$HERE/.env" ] || cp "$HERE/.env.example" "$HERE/.env"
dc() {
  if [ "$MODE" = rust ]; then
    set -- -f "$HERE/docker-compose.saas-rust.yaml" "$@"
  fi
  docker compose -p "$PROJECT" --project-directory "$SAAS_REPO" --env-file "$HERE/.env" \
    -f "$SAAS_REPO/docker-compose.yaml" -f "$HERE/docker-compose.saas-go.yaml" "$@"
}
