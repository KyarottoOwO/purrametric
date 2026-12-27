#!/usr/bin/env bash
# Says whether a version can be released:
#
#   tools/release/check.sh            before tagging: also looks at the state of the working copy
#   tools/release/check.sh 0.1.0      only whether the files are right for this version
#
# To release: change the version in Cargo.toml, run "cargo update --workspace", write its section in
# CHANGELOG.md, commit, run this, then do what it prints.
set -euo pipefail
cd "$(dirname "$0")/../.."

fail() {
    echo "$1" >&2
    exit 1
}

python=$(command -v python3 || command -v python)
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)

if [ $# -gt 0 ] && [ "$1" != "$version" ]; then
    fail "This is about $1, but Cargo.toml says $version."
fi
grep -A 1 '^name = "purrametric"$' Cargo.lock | grep -qxF "version = \"$version\"" \
    || fail "Cargo.lock still has another version. Run: cargo update --workspace"
"$python" tools/release/notes.py "$version" > /dev/null
if [ $# -gt 0 ]; then
    exit
fi

[ -z "$(git status --porcelain)" ] || fail "There are changes that aren't committed."
if git rev-parse --quiet --verify "refs/tags/v$version" > /dev/null; then
    fail "The tag v$version is there already."
fi
"$python" tools/release/third_party.py target/THIRD-PARTY.md
branch=$(git branch --show-current)
echo "Ready. To release $version:"
echo "  git tag -a v$version -m \"Purrametric $version\""
echo "  git push --atomic origin $branch v$version"
