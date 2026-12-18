#!/usr/bin/env bash
# Build, sign and notarize Spider Orb for macOS, and leave a DMG in dist/.
#
#   scripts/release-macos.sh            build, sign, notarize
#   scripts/release-macos.sh --unsigned build an unsigned app, for a local look
#
# Signing reads these from the environment. No secret is written in this file.
#   APPLE_SIGNING_IDENTITY  the "Developer ID Application: ..." name. When it is not
#                           set, the first such certificate in the keychain is used.
#   APPLE_API_KEY_PATH      the App Store Connect key file (.p8), for notarizing
#   APPLE_API_KEY           that key's id
#   APPLE_API_ISSUER        that key's issuer id
#   ORB_PROGRAM             a program built elsewhere, to package without building
#   ORB_ARCH                arm64 or x86_64, when it is not this machine's own
set -euo pipefail

die() { echo "release: $*" >&2; exit 1; }

APP_NAME="Spider Orb"
APP_FILE="Spider-Orb"
BIN="spider-orb"
# macOS permissions and the keychain entry hang on this id. Never change it.
BUNDLE_ID="cloud.spider.orb"
MIN_MACOS="13.0"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SIGN=1
[ "${1:-}" = "--unsigned" ] && SIGN=0

for tool in cargo codesign hdiutil iconutil sips xcrun; do
  command -v "$tool" >/dev/null || die "$tool is required"
done

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="orb_app"))')"
ARCH="${ORB_ARCH:-$(uname -m)}"
case "$ARCH" in
  arm64) TARGET="aarch64-apple-darwin" ;;
  x86_64) TARGET="x86_64-apple-darwin" ;;
  *) die "unknown machine $ARCH" ;;
esac

if [ "$SIGN" = 1 ]; then
  : "${APPLE_SIGNING_IDENTITY:=$(security find-identity -v -p codesigning \
    | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)}"
  [ -n "$APPLE_SIGNING_IDENTITY" ] || die "no Developer ID certificate in the keychain, or it is locked"
  for v in APPLE_API_KEY_PATH APPLE_API_KEY APPLE_API_ISSUER; do
    [ -n "${!v:-}" ] || die "$v is not set"
  done
fi

# ORB_PROGRAM names a program that is already built, for a build made on another
# machine. An Intel program needs Rosetta here for the version check. Without it the program is built here.
if [ -n "${ORB_PROGRAM:-}" ]; then
  BUILT="$ORB_PROGRAM"
else
  # Without this the program holds the build machine's home folder in every panic
  # message, and with it the user's name.
  case "$HOME" in *" "*) die "the home folder's path has a space, which RUSTFLAGS cannot carry" ;; esac
  RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build" \
    MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS" cargo build --release -p orb_app --target "$TARGET"
  # Cargo may put the program in a shared target directory, so ask it where.
  TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
  BUILT="$TARGET_DIR/$TARGET/release/$BIN"
fi
[ -x "$BUILT" ] || die "there is no program at $BUILT"
[ "$("$BUILT" --version)" = "$APP_NAME $VERSION" ] || die "$BUILT is not version $VERSION"
# grep counts to the end of its input on purpose. With -q it would stop at the first
# match, strings would die on the closed pipe, and pipefail would hide the match.
if [ "$(strings "$BUILT" | grep -c '/Users/\|/home/')" != 0 ]; then
  die "$BUILT holds a home folder path; build it with --remap-path-prefix as this script does"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/spider-orb-release.XXXXXX")"
trap 'rm -r "$WORK"' EXIT
APP="$WORK/dmg/$APP_NAME.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$ROOT/dist"
cp "$BUILT" "$APP/Contents/MacOS/$BIN"

ICON="$ROOT/assets/icon-1024.png"
[ -f "$ICON" ] || die "assets/icon-1024.png is missing"
mkdir "$WORK/icon.iconset"
for s in 16 32 128 256 512; do
  sips -z "$s" "$s" "$ICON" --out "$WORK/icon.iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z "$d" "$d" "$ICON" --out "$WORK/icon.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$WORK/icon.iconset" -o "$APP/Contents/Resources/icon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>$MIN_MACOS</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT License</string>
</dict>
</plist>
PLIST

DMG="$ROOT/dist/$APP_FILE-$VERSION-$ARCH.dmg"
rm -f "$DMG"
ln -s /Applications "$WORK/dmg/Applications"

if [ "$SIGN" = 1 ]; then
  codesign --force --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$APP"
  codesign --verify --strict --deep "$APP"
fi

hdiutil create -quiet -volname "$APP_NAME" -srcfolder "$WORK/dmg" -format UDZO "$DMG"

if [ "$SIGN" = 1 ]; then
  codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG"
  xcrun notarytool submit "$DMG" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" \
    --issuer "$APPLE_API_ISSUER" --wait
  xcrun stapler staple "$DMG"
  spctl --assess --type open --context context:primary-signature "$DMG" \
    || die "Gatekeeper does not accept the DMG"
fi

shasum -a 256 "$DMG"
echo "release: $DMG"
