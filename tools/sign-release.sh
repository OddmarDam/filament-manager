#!/bin/sh
# Sign a release's downloads so the app's updater will install them.
#
#   tools/sign-release.sh v0.1.4
#
# The key has a passphrase: ssh-keygen asks for it once per package (four times per release). Or load it
# into the agent first (`ssh-add <key>`) and run with FM_RELEASE_KEY=<key>.pub to be asked once.
#
# Run it on the machine that holds the release key, after CI has built the draft release and
# before publishing it. It downloads the packages, checks them against their .sha256 files, signs
# each one with `ssh-keygen -Y sign`, checks the signatures against assets/release-signing.pub
# (the key built into the app) and uploads the .sig files to the release. It doesn't publish.
#
# The private key must never be put on GitHub (not as a secret either): anyone who can change the
# workflow could then sign a release. Keep it on your own machine, with a backup somewhere safe.
set -eu
TAG=${1:?usage: tools/sign-release.sh <tag>}
KEY=${FM_RELEASE_KEY:-$HOME/.config/filament-manager-release/release_key}
NS=filament-manager-release
REPO_DIR=$(cd "$(dirname "$0")/.." && pwd)
PUB="$REPO_DIR/assets/release-signing.pub"
[ -f "$KEY" ] || { echo "no release key at $KEY (set FM_RELEASE_KEY)" >&2; exit 1; }

# The key on disk must be the one the app trusts (read from the .pub, so the passphrase is only
# asked for when signing; each signature is also checked against $PUB below).
case "$KEY" in *.pub) KEYPUB=$KEY ;; *) KEYPUB=$KEY.pub ;; esac
if [ "$(cut -d' ' -f1,2 "$KEYPUB")" != "$(cut -d' ' -f1,2 "$PUB")" ]; then
    echo "$KEYPUB is not the key in $PUB" >&2
    exit 1
fi

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cd "$WORK"
gh release download "$TAG" --repo OddmarDam/filament-manager --pattern '*.tar.gz' --pattern '*.zip' --pattern '*.deb' --pattern '*.exe' --pattern '*.sha256'
sha256sum -c ./*.sha256

printf 'release %s\n' "$(cut -d' ' -f1,2 "$PUB")" > allowed_signers
for f in ./*.tar.gz ./*.zip ./*.deb ./*.exe; do
    [ -f "$f" ] || continue
    rm -f "$f.sig"
    ssh-keygen -q -Y sign -f "$KEY" -n "$NS" "$f"
    ssh-keygen -q -Y verify -f allowed_signers -I release -n "$NS" -s "$f.sig" < "$f"
    echo "signed $f"
done
gh release upload "$TAG" --repo OddmarDam/filament-manager --clobber ./*.sig
echo "Uploaded the signatures to $TAG. Check the release, then publish it."
