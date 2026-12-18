#!/usr/bin/env bash
# Package a built x86_64 Linux program as a .deb and an AppImage, and leave both in dist/.
#
#   ORB_PROGRAM=path/to/spider-orb ORB_LIBS=path/to/lib APPIMAGETOOL=path/to/appimagetool \
#     scripts/package-linux.sh
#
# ORB_LIBS is a folder with the Ubuntu 22.04 copies of the libraries the AppImage carries.
# Copies from a newer system ask for a newer glibc than the program does.
#
# Build the program against an old glibc, so it runs on more than the newest systems:
#   RUSTFLAGS="--remap-path-prefix=$HOME=/build" \
#     cargo zigbuild --release -p orb_app --target x86_64-unknown-linux-gnu.2.35
set -euo pipefail
die() { echo "package: $*" >&2; exit 1; }

cd "$(dirname "$0")/.."
command -v dpkg-deb >/dev/null || die "dpkg-deb is required"
PROGRAM="${ORB_PROGRAM:?the path of the built spider-orb}"
TOOL="${APPIMAGETOOL:?the path of appimagetool}"
LIBS="${ORB_LIBS:?the folder of Ubuntu 22.04 libraries}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ "$("$PROGRAM" --version)" = "Spider Orb $VERSION" ] || die "$PROGRAM is not version $VERSION"
# Counted, not tested with grep -q: -q stops at the first match, strings then dies on the
# closed pipe, and pipefail would hide the match.
if [ "$(strings "$PROGRAM" | grep -c '/home/\|/Users/')" != 0 ]; then
  die "$PROGRAM holds a home folder path; build it with --remap-path-prefix"
fi
# Left for the system to clear, like any other temporary folder.
WORK="$(mktemp -d)"
mkdir -p dist

layout() {
  install -Dm755 "$PROGRAM" "$1/usr/bin/spider-orb"
  install -Dm644 assets/spider-orb.desktop "$1/usr/share/applications/spider-orb.desktop"
  install -Dm644 assets/icon.svg "$1/usr/share/icons/hicolor/scalable/apps/spider-orb.svg"
  install -Dm644 assets/icon.png "$1/usr/share/icons/hicolor/256x256/apps/spider-orb.png"
  install -Dm644 LICENSE "$1/usr/share/doc/spider-orb/copyright"
}

DEB="$WORK/deb"
layout "$DEB"
mkdir "$DEB/DEBIAN"
cat > "$DEB/DEBIAN/control" <<CONTROL
Package: spider-orb
Version: $VERSION
Architecture: amd64
Maintainer: Spider <support@spider.cloud>
Section: devel
Priority: optional
Homepage: https://spider.cloud/browser
Depends: libc6 (>= 2.35), libxkbcommon0, libxkbcommon-x11-0, libxcb1, libwayland-client0, libfontconfig1, libssl3, libvulkan1
Recommends: mesa-vulkan-drivers, gnome-keyring
Description: A window on Spider's remote browser
 Open sessions on a cloud browser, watch the page and drive it.
CONTROL
dpkg-deb --root-owner-group --build "$DEB" "dist/Spider-Orb-$VERSION-amd64.deb" >/dev/null

# The graphics driver and its loader must come from the system, so they are not
# carried. The small window libraries are, for systems that do not have them.
DIR="$WORK/AppDir"
layout "$DIR"
mkdir -p "$DIR/usr/lib"
for lib in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1 libssl.so.3 libcrypto.so.3; do
  [ -f "$LIBS/$lib" ] || die "$lib is not in $LIBS"
  cp -L "$LIBS/$lib" "$DIR/usr/lib/"
done
cp assets/spider-orb.desktop "$DIR/"
cp assets/icon.png "$DIR/spider-orb.png"
cat > "$DIR/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
# A library the system has wins. The copies here are only for the ones it lacks.
known="$(PATH="$PATH:/sbin:/usr/sbin" ldconfig -p 2>/dev/null)"
for lib in "$here"/usr/lib/*; do
  name="${lib##*/}"
  case "$known" in *"$name "*) ;; *) missing=1 ;; esac
done
[ -z "${missing:-}" ] || export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$here/usr/lib"
exec "$here/usr/bin/spider-orb" "$@"
RUN
chmod +x "$DIR/AppRun"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --no-appstream "$DIR" "dist/Spider-Orb-$VERSION-x86_64.AppImage" >/dev/null
sha256sum "dist/Spider-Orb-$VERSION-amd64.deb" "dist/Spider-Orb-$VERSION-x86_64.AppImage"
