#!/usr/bin/env bash
set -euo pipefail
builder=$(realpath "$(dirname "$0")/../tools/build-labs-repo.sh")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
mkdir -m 700 gnupg user system config
env -i HOME="$tmp" GNUPGHOME="$tmp/gnupg" LANG=C.UTF-8 PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$tmp" \
    FLATPAK_USER_DIR="$tmp/user" FLATPAK_SYSTEM_DIR="$tmp/system" FLATPAK_CONFIG_DIR="$tmp/config" \
    dbus-run-session -- bash -eu -s -- "$builder" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
trap 'gpgconf --kill all' EXIT
gpg --batch --passphrase '' --quick-generate-key 'Labs test <labs@example.invalid>' ed25519 sign 1d
fingerprint=$(gpg --with-colons --list-keys | awk -F: '$1=="fpr" {print $10; exit}')
arch=$(flatpak --default-arch)
mkdir -p app/{export,files/bin}
cat >app/metadata <<METADATA
[Application]
name=org.a5os.Labs.sample
runtime=org.a5os.Runtime/$arch/stable
sdk=org.a5os.Runtime/$arch/stable
command=sample
METADATA
echo sample >app/files/bin/sample
bash "$1" export https://labs.example.invalid/repo "$fingerprint" app
test -s export/repo/summary.sig
grep -Fxq 'Url=https://labs.example.invalid/repo' export/a5os-labs.flatpakrepo
# Use a private file URL for the local test only. Keep the exported key.
sed "s|^Url=.*|Url=file://$PWD/export/repo|" export/a5os-labs.flatpakrepo >test.flatpakrepo
flatpak remote-add --user --from a5os-labs test.flatpakrepo
flatpak remote-ls --user --app --columns=application a5os-labs | grep -Fxq org.a5os.Labs.sample
flatpak install --user --app --no-deps --noninteractive -y a5os-labs "app/org.a5os.Labs.sample/$arch/stable"
test "$(cat "$FLATPAK_USER_DIR/app/org.a5os.Labs.sample/$arch/stable/active/files/bin/sample")" = sample
echo "Signed A5OS Labs export and private installation passed."
SESSION
