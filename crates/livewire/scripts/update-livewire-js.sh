#!/usr/bin/env bash
# Replaces the vendored livewire.js with the build from a tagged Livewire 3 release.
#
#     crates/livewire/scripts/update-livewire-js.sh v3.8.13
#
# The script clones the tag from GitHub, copies dist/livewire.js, dist/livewire.min.js and the
# licence into crates/livewire/dist, and prints the commit and the SHA-256 of each file. Put
# them in the README's "The JavaScript" table: the crate's tests check that the README names the
# hash of every vendored file.
set -euo pipefail

tag="${1:-}"
if [[ ! "$tag" =~ ^v3\.[0-9]+\.[0-9]+$ ]]; then
    echo "usage: $0 v3.X.Y   (a Livewire 3 release tag)" >&2
    exit 64
fi

crate="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

git clone --quiet --depth 1 --branch "$tag" https://github.com/livewire/livewire.git "$work/livewire"
commit="$(git -C "$work/livewire" rev-parse HEAD)"

cp "$work/livewire/dist/livewire.js" "$crate/dist/livewire.js"
cp "$work/livewire/dist/livewire.min.js" "$crate/dist/livewire.min.js"
cp "$work/livewire/LICENSE.md" "$crate/dist/LICENSE.md"

echo "Livewire $tag (commit $commit)"
(cd "$crate/dist" && sha256sum livewire.js livewire.min.js LICENSE.md)
echo
echo "Now update the version, the commit and the hashes in crates/livewire/README.md,"
echo "and LIVEWIRE_JS_VERSION in crates/livewire/src/assets.rs."
