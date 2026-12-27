#!/usr/bin/env bash
# Puts minisign for Linux (x64) into a folder: get-minisign.sh <folder>
set -euo pipefail

version=2.0.1
sha256=a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d

archive=$(mktemp)
trap 'rm "$archive"' EXIT
curl --fail --silent --show-error --location --retry 3 --output "$archive" \
    "https://github.com/jedisct1/minisign/releases/download/$version/minisign-$version-linux.tar.gz"
echo "$sha256  $archive" | sha256sum --check --quiet
mkdir -p "$1"
tar --extract --gzip --file "$archive" --directory "$1" --strip-components 2 minisign-linux/x86_64/minisign
