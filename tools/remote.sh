#!/usr/bin/env bash
# Lets a Linux machine do the compiling, over SSH:
#
#   tools/remote.sh build                       programs land in target/remote
#   tools/remote.sh test [-p crate] [-- name]   compiled there, run here
#   tools/remote.sh clippy --all-targets
#
# PURRAMETRIC_BUILD_HOST or a file named .build-host says where, as user@host.
# tools/remote_build.py says what that machine needs.
set -euo pipefail
cd "$(dirname "$0")/.."

host=${PURRAMETRIC_BUILD_HOST:-$(cat .build-host)}
copy=${PURRAMETRIC_BUILD_COPY:-main}
out=target/remote/$copy
command=$1

for_cargo=("$@")
for_tests=()
if [ "$command" = test ]; then
    for_cargo=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do
        for_cargo+=("$1")
        shift
    done
    for_cargo+=(--no-run)
    for_tests=("${@:2}")
fi

list_sources() {
    git ls-files --cached --others --exclude-standard | while IFS= read -r file; do
        if [ -e "$file" ]; then
            printf '%s\n' "$file"
        fi
    done
}

mkdir -p "$out"
rm -f "$out"/*.exe "$out"/*.dll
on_host="cd purrametric-build && new=\$(mktemp -d -p \"\$PWD\") && trap 'rm -rf \"\$new\"' EXIT \
    && tar xf - -C \"\$new\" \
    && python3 \"\$new/tools/remote_build.py\" \"\$new\" $(printf ' %q' "$copy" "${for_cargo[@]}")"
status=0
list_sources | tar -cf - -T - | ssh -o BatchMode=yes "$host" "$on_host" > "$out/result.tar.zst" || status=$?
if [ -s "$out/result.tar.zst" ]; then
    "$SYSTEMROOT/System32/tar.exe" -xf "$out/result.tar.zst" -C "$out"
    cmp -s "$out/Cargo.lock" Cargo.lock || cp "$out/Cargo.lock" Cargo.lock
fi
rm "$out/result.tar.zst"
if [ "$status" != 0 ]; then
    exit "$status"
fi
if [ "$command" = test ]; then
    programs=$PWD/$out
    while IFS=$'\t' read -r program crate; do
        (cd "$crate" && "$programs/$program" --quiet "${for_tests[@]}" < /dev/null)
    done < "$out/index.tsv"
fi
