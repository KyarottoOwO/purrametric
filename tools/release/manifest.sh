#!/usr/bin/env bash
# Writes <folder>/latest.json, which the app looks for: what is in the release, and a signature.
#
#   UPDATE_SIGNING_KEY=<key> manifest.sh <version> <notes file> <folder with the installers>
#
# The key is a minisign key without a password: the whole file, or only its second line.
set -euo pipefail

version=$1
notes=$2
folder=$3
public_key=${UPDATE_PUBLIC_KEY:-$(dirname "$0")/../../crates/update/keys/update-current.pub}

if [ -z "${UPDATE_SIGNING_KEY:-}" ]; then
    echo "The secret UPDATE_SIGNING_KEY is missing." >&2
    exit 1
fi
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

files='{}'
for build in x86_64-pc-windows-msvc=x64 aarch64-pc-windows-msvc=arm64; do
    name=purrametric-$version-${build#*=}-setup.exe
    files=$(jq --arg target "${build%=*}" --arg name "$name" \
        --argjson size "$(stat --format %s "$folder/$name")" \
        --arg sha256 "$(sha256sum "$folder/$name" | cut -d ' ' -f 1)" \
        '.[$target] = {$name, $size, $sha256}' <<< "$files")
done
jq --null-input --arg version "$version" --rawfile notes "$notes" --argjson files "$files" \
    '{schema: 1, $version, $notes, $files}' | tr -d '\r' > "$work/manifest.json"

(
    umask 077
    printf 'untrusted comment: minisign secret key\n%s\n' \
        "$(tr -d '\r' <<< "$UPDATE_SIGNING_KEY" | grep -v '^$' | tail -n 1)" > "$work/key"
)
minisign -S -s "$work/key" -m "$work/manifest.json" -t "purrametric $version" < /dev/null
# With the wrong key, every installed app would refuse the update. Better to notice it here.
minisign -V -q -p "$public_key" -m "$work/manifest.json"

jq --null-input --rawfile manifest "$work/manifest.json" \
    --rawfile signature "$work/manifest.json.minisig" \
    '{$manifest, $signature}' | tr -d '\r' > "$folder/latest.json"
