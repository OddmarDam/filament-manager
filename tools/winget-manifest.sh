#!/bin/sh
# Write the winget manifests for a published release that has the Windows installer.
#
#   tools/winget-manifest.sh v0.2.5
#
# They go to packaging/winget/manifests/o/OddmarDam/FilamentManager/<version>/, the same path
# as in github.com/microsoft/winget-pkgs. Submit them there as a pull request (fork, copy the
# folder, open the PR), or with `wingetcreate submit <folder>`. Check them first with
# `winget validate <folder>` on Windows if you can.
set -eu
TAG=${1:?usage: tools/winget-manifest.sh <tag>}
VER=${TAG#v}
REPO_DIR=$(cd "$(dirname "$0")/.." && pwd)
SETUP="filament-manager-$TAG-windows-x86_64-setup.exe"
URL="https://github.com/OddmarDam/filament-manager/releases/download/$TAG/$SETUP"
SHA=$(curl -sSfL "$URL.sha256" | cut -d' ' -f1 | tr a-f A-F)
[ ${#SHA} -eq 64 ] || { echo "no checksum for $SETUP: is $TAG published with the installer?" >&2; exit 1; }
ID=OddmarDam.FilamentManager
OUT="$REPO_DIR/packaging/winget/manifests/o/OddmarDam/FilamentManager/$VER"
mkdir -p "$OUT"

cat > "$OUT/$ID.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.version.1.28.0.schema.json
PackageIdentifier: $ID
PackageVersion: $VER
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.28.0
YAML

cat > "$OUT/$ID.installer.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.installer.1.28.0.schema.json
PackageIdentifier: $ID
PackageVersion: $VER
InstallerType: inno
Scope: user
UpgradeBehavior: install
ProductCode: '{1f7fc273-262c-412b-94ca-3ed53628bcc0}_is1'
Installers:
- Architecture: x64
  InstallerUrl: $URL
  InstallerSha256: $SHA
ManifestType: installer
ManifestVersion: 1.28.0
YAML

cat > "$OUT/$ID.locale.en-US.yaml" <<YAML
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.defaultLocale.1.28.0.schema.json
PackageIdentifier: $ID
PackageVersion: $VER
PackageLocale: en-US
Publisher: Oddmar Dam
PublisherUrl: https://github.com/OddmarDam
PackageName: Filament Manager
PackageUrl: https://github.com/OddmarDam/filament-manager
PrivacyUrl: https://github.com/OddmarDam/filament-manager#privacy
License: MIT OR Apache-2.0
LicenseUrl: https://github.com/OddmarDam/filament-manager/blob/main/LICENSE-MIT
ShortDescription: Manage Creality Print filament presets, the Creality K2 filament list and CFS slots.
Tags:
- 3d-printing
- creality
- k2
- filament
ReleaseNotesUrl: https://github.com/OddmarDam/filament-manager/releases/tag/$TAG
ManifestType: defaultLocale
ManifestVersion: 1.28.0
YAML
echo "Wrote $OUT"
