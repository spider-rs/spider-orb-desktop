#!/usr/bin/env bash
# Write dist/latest.json, the feed the app reads to update itself, from the release files
# in dist/. Upload it to the release with the files it names.
#
#   scripts/update-feed.sh [NOTES_FILE]
#
# The app takes the newest published release's latest.json, so a draft is never offered.
# Each file is named by its address under this version's tag, with its size and SHA-256.
# A file that is missing leaves that system out, and those copies wait for the next
# release that has one.
set -euo pipefail
die() { echo "update-feed: $*" >&2; exit 1; }

cd "$(dirname "$0")/.."
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$VERSION" ] || die "no version in Cargo.toml"
NOTES="${1:-}"
[ -z "$NOTES" ] || [ -f "$NOTES" ] || die "$NOTES is not a file"

python3 - "$VERSION" "$NOTES" <<'PY'
import hashlib, json, os, sys

version, notes_file = sys.argv[1], sys.argv[2]
base = f"https://github.com/spider-rs/spider-orb-desktop/releases/download/v{version}/"
files = {
    "darwin-aarch64": f"Spider-Orb-{version}-arm64.dmg",
    "darwin-x86_64": f"Spider-Orb-{version}-x86_64.dmg",
    "windows-x86_64": f"Spider-Orb-{version}-x64-setup.exe",
    "linux-x86_64": f"Spider-Orb-{version}-x86_64.AppImage",
}
platforms = {}
for platform, name in files.items():
    path = os.path.join("dist", name)
    if not os.path.isfile(path):
        print(f"update-feed: no {name}, so {platform} is left out", file=sys.stderr)
        continue
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    platforms[platform] = {
        "url": base + name,
        "sha256": digest.hexdigest(),
        "size": os.path.getsize(path),
    }
if not platforms:
    sys.exit("update-feed: there are no release files in dist/")
notes = open(notes_file).read().strip() if notes_file else ""
feed = {"version": version, "notes": notes, "platforms": platforms}
with open("dist/latest.json", "w") as out:
    json.dump(feed, out, indent=2)
    out.write("\n")
print(f"update-feed: dist/latest.json names {len(platforms)} of {len(files)} systems")
PY
