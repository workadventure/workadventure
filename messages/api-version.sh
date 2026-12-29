#!/usr/bin/env sh
# Match the original clean-build manifest, including the relative file names.
set -eu
cd "$(dirname "$0")"
export LC_ALL=C
checksum() {
    if command -v sha1sum >/dev/null 2>&1; then sha1sum "$@"; else shasum -a 1 "$@"; fi
}

version_file=../libs/messages/src/JsonMessages/ApiVersion.ts
# A previous build may already have stamped the output into one of the inputs.
normalized=$(sed 's/apiVersionHash = ".*"/apiVersionHash = "dev"/' "$version_file" | checksum)
manifest=$(checksum protos/messages.proto ../libs/messages/src/JsonMessages/*)
version=$(printf '%s\n' "$manifest" |
    awk -v file="$version_file" -v hash="${normalized%% *}" '$2 == file { $0 = hash "  " file } 1' |
    checksum | cut -c1-8)

case "${1:-}" in
    "") printf '%s\n' "$version" ;;
    --write)
        output=$(mktemp "${version_file%/*}/.ApiVersion.XXXXXX")
        trap 'rm -f "$output"' EXIT
        sed "s/apiVersionHash = \".*\"/apiVersionHash = \"$version\"/" "$version_file" > "$output"
        grep -Fq "apiVersionHash = \"$version\"" "$output"
        chmod 644 "$output"
        mv "$output" "$version_file"
        ;;
    *) exit 2 ;;
esac
