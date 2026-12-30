#!/usr/bin/env bash
# Export reviewed, finished Flatpak build directories into a new local tree.
# The operator supplies a signing key. This script never deploys the tree.
set -euo pipefail
if (( $# < 4 )); then
    echo "Usage: $0 OUTPUT HTTPS_REPOSITORY_URL GPG_FINGERPRINT BUILD_DIR..." >&2
    exit 2
fi
out=$(realpath -m "$1")
url=$2
key=$3
shift 3
[[ $url =~ ^https://[a-zA-Z0-9._-]+(/[a-zA-Z0-9._/-]*)?$ ]]
[[ $key =~ ^[[:xdigit:]]{40}$ || $key =~ ^[[:xdigit:]]{64}$ ]]
[[ ! -e "$out" && ! -L "$out" ]]
for build in "$@"; do test -f "$build/metadata"; done
stage=$(mktemp -d "$(dirname "$out")/.labs-XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
gpg --batch --export "$key" >"$stage/labs.gpg"
test -s "$stage/labs.gpg"
for build in "$@"; do
    flatpak build-export --gpg-sign="$key" --no-update-summary "$stage/repo" "$(realpath "$build")" stable
done
flatpak build-update-repo --title="A5OS Labs" --default-branch=stable \
    --gpg-sign="$key" --gpg-import="$stage/labs.gpg" "$stage/repo"
cat >"$stage/a5os-labs.flatpakrepo" <<REPO
[Flatpak Repo]
Title=A5OS Labs
Url=$url
DefaultBranch=stable
GPGKey=$(base64 -w0 "$stage/labs.gpg")
REPO
mv -Tn "$stage" "$out"
test ! -d "$stage"
echo "Prepared the signed repository in $out/repo"
