# Contributing

## Build

You need the Rust toolchain named in `rust-toolchain.toml`. `rustup` installs it on
the first build.

```bash
cargo run -p orb_app            # open the window
cargo test --workspace          # every test, no network and no key needed
```

On Linux the window needs the usual X11 or Wayland development packages, and the
keychain needs `libdbus-1-dev`.

## How the code is split

| Crate | What it holds |
|---|---|
| `orb_core` | Sessions, the log, live pictures, the key. No window code. The only crate that uses `spider-browser`. |
| `orb_api` | The local HTTP API, over `orb_core`. |
| `orb_app` | The window, built with gpui. |
| `orb_fixture` | A stand-in for the browser service, for tests. |

The window and the local API both go through `orb_core::Sessions`. If you add
something a session can do, add it there first, with a test against `orb_fixture`.

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests never call the real service. Do not add one that needs a key.

## Pictures of the window

If you change how the window looks, look at it. The `shots` feature makes the app
draw each of its states to a PNG and quit. It works against `orb_fixture`, so it
needs no key and shows no window.

```bash
cargo build -p orb_app --features shots
SPIDER_ORB_SHOTS=/tmp/shots target/debug/spider-orb -NSAppSleepDisabled YES
SPIDER_ORB_SHOTS=/tmp/shots SPIDER_ORB_SHOTS_THEME=dark target/debug/spider-orb -NSAppSleepDisabled YES
```

`SPIDER_ORB_SHOTS_SIZE=940x700` sets the window size. To see the window on the real
service, add `SPIDER_ORB_SHOTS_LIVE=https://example.com` and `SPIDER_API_KEY`. That run
opens one session, saves one picture and uses credits. The pictures in `docs/` come
from these runs at 1280x820. Never turn the feature on in a release build.

## Rules for dependencies

Every dependency comes from crates.io. A git or path dependency outside this
workspace fails `crates/orb_core/tests/public_code_only.rs`, and `cargo deny check`
fails on a license that is not on the list in `deny.toml`.

## What belongs here

The app is a window onto the remote browser. Rendering and extraction happen
in the service, so a request to change how those behave belongs with
[Spider support](https://spider.cloud). Bugs in the window, the local API and the
session handling belong here.
