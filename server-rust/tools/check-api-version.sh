#!/usr/bin/env sh
# Exercise the image tagger without changing the working tree.
set -eu
cd "$(dirname "$0")/../.."
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/messages/protos" "$fixture/libs/messages/src" "$fixture/server-rust"
cp messages/package.json messages/api-version.sh "$fixture/messages/"
cp messages/protos/messages.proto "$fixture/messages/protos/"
cp -R libs/messages/src/JsonMessages "$fixture/libs/messages/src/"
cp server-rust/api-version.sh "$fixture/server-rust/"
cd "$fixture/messages"
source_file=../libs/messages/src/JsonMessages/ApiVersion.ts
sed 's/apiVersionHash = ".*"/apiVersionHash = "dev"/' "$source_file" > version.ts
mv version.ts "$source_file"
export LC_ALL=C
checksum() {
    if command -v sha1sum >/dev/null 2>&1; then sha1sum "$@"; else shasum -a 1 "$@"; fi
}
expected=$(checksum protos/messages.proto ../libs/messages/src/JsonMessages/* | checksum | cut -c1-8)
check_tag() {
    npm run --silent tag-version
    grep -Fq "apiVersionHash = \"$1\"" "$source_file"
    actual=$(sh ../server-rust/api-version.sh)
    if [ "$actual" != "$1" ]; then
        echo "Rust returned $actual after TypeScript tagged $1" >&2
        exit 1
    fi
}
check_tag "$expected"
check_tag "$expected"
echo '// protocol change' >> protos/messages.proto
changed=$(sh ../server-rust/api-version.sh)
test "$changed" != "$expected"
check_tag "$changed"
echo "Repeated builds agree on $expected and detect a protocol change."
