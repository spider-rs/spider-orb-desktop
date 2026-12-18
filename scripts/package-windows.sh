#!/usr/bin/env bash
# Package a built Windows program as an installer, and leave it in dist/.
# Runs on macOS or Linux with makensis (brew install makensis).
#
#   ORB_PROGRAM=path/to/spider-orb.exe scripts/package-windows.sh
#
# Build the program on Windows with Visual Studio's C++ tools:
#   set RUSTFLAGS=--remap-path-prefix=%USERPROFILE%=/build -Ctarget-feature=+crt-static
#   cargo build --release -p orb_app
set -euo pipefail
die() { echo "package: $*" >&2; exit 1; }

cd "$(dirname "$0")/.."
command -v makensis >/dev/null || die "makensis is required"
PROGRAM="${ORB_PROGRAM:?the path of the built spider-orb.exe}"
[ -f "$PROGRAM" ] || die "there is no program at $PROGRAM"
# Counted, not tested with grep -q: -q stops at the first match, strings then dies on the
# closed pipe, and pipefail would hide the match.
if [ "$(strings "$PROGRAM" | grep -ci '[A-Z]:[\\/]Users[\\/]')" != 0 ]; then
  die "$PROGRAM holds a home folder path; build it with --remap-path-prefix"
fi
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="$PWD/dist/Spider-Orb-$VERSION-x64-setup.exe"
mkdir -p dist
makensis -V2 "-DVERSION=$VERSION" "-DPROGRAM=$(cd "$(dirname "$PROGRAM")" && pwd)/$(basename "$PROGRAM")" \
  "-DICON=$PWD/assets/icon.ico" "-DOUT=$OUT" scripts/windows-installer.nsi
shasum -a 256 "$OUT"
