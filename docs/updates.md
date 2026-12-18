# How the app updates itself

The code is in `crates/orb_update`. The window's part, the line in the title bar and
the switch in About, is `crates/orb_app/src/update.rs`.

## The steps

1. **Check.** Twenty seconds after the app starts, then every six hours, the app reads
   `https://github.com/spider-rs/spider-orb-desktop/releases/latest/download/latest.json`.
   GitHub serves it from the newest published release, so a draft or a pre-release is
   never offered. The app refuses a feed over 64 KB, and an address that is not a file
   of this repo's releases.
2. **Download.** The file for this system goes to `updates/` in the app's data folder.
   It must match the size and the SHA-256 in the feed, or it is deleted.
3. **Ready.** The update is put beside the installed app under a name that starts with a
   dot, and checked there.
   - Mac: the disk image is opened and the app copied out. `codesign` must find
     Spider's Developer ID signature under the id `cloud.spider.orb`. The app must run
     on this macOS, and `spider-orb --version` must print the version the feed named.
   - AppImage: the copy must print that version too.
   - Windows: the installer waits in the data folder.
4. **Install.** When the app quits, or when the person clicks **Restart to update**:
   - Mac: the new app and the old one change places in one step, so the app's path
     always holds a whole app. The old one is deleted at the next start.
   - AppImage: the new file is renamed over the old one, also in one step.
   - Windows: the installer runs without a window. It waits up to ten seconds for the
     app to let go of `spider-orb.exe`. If a copy that an AI agent started still holds
     it, the installer renames the old program and writes the new one beside it. The
     app deletes the renamed copy at a later start.

## Who it applies to

Not every copy can replace itself. Such a copy says that a new version is out and links
to the release.

| Copy | What happens |
|---|---|
| Mac app run from the disk image, or straight from Downloads | It asks to be moved to Applications. |
| A folder the account cannot change | It links to the download. |
| The `.deb` | It links to the download. |
| Built from source | It never checks by itself. Check for updates still works. |

## What can go wrong

| Event | Result |
|---|---|
| No network, or GitHub down | A check the app ran by itself says nothing. One the person asked for says why it failed. Neither says the app is up to date. |
| The app quits during a download | The part download is deleted at the next start. |
| The download does not match the feed | It is deleted and nothing changes. |
| A Mac update that Spider did not sign | Refused before anything changes. |
| Two copies of the app at once | One lock beside the settings lets one copy check or install at a time. The other says so and tries later. |
| Someone installed this version or a newer one by hand | The Mac app checks the installed version just before the exchange and leaves a newer one alone. |
| The power goes during the exchange | The rename is one step, so the app's path holds the old app or the new one. |

## Trying it by hand

`cargo test -p orb_update -- --include-ignored` also fetches the signed 0.1.0 disk
image from GitHub and runs the whole Mac update with it. A debug build reads two more
settings: `SPIDER_ORB_TRIAL_FEED` points it at a feed on this computer, and
`SPIDER_ORB_TRIAL_VERSION` makes it think it is older. A release build reads neither.

## Making a release

After the release files are in `dist/`, run `scripts/update-feed.sh NOTES_FILE` and
upload `dist/latest.json` to the release with them. A system whose file is missing is
left out of the feed, and its copies wait for the next release.
