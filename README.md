# Spider Orb

A desktop app for [Spider](https://spider.cloud)'s remote browser. Open a session on
a cloud browser, watch the page as it loads, click and type in it, and take the same
session into your own code.

The browser runs on Spider. This app is the window onto it, and all of its source is
in this repo.

![The session view](docs/session.png)

## Get started

1. [Make a Spider account](https://spider.cloud/register/) and copy your API key from
   [spider.cloud/api-keys](https://spider.cloud/api-keys).
2. Download Spider Orb from [Releases](https://github.com/spider-rs/spider-orb-desktop/releases),
   or build it yourself as shown below.
3. Open the app and paste the key. It goes into your system keychain.
4. Type an address and press Enter.

Sessions use credits from your Spider account. See [pricing](https://spider.cloud/pricing).

| System | File |
|---|---|
| macOS 13 or later, Apple silicon | `Spider-Orb-0.1.0-arm64.dmg` |
| macOS 13 or later, Intel | `Spider-Orb-0.1.0-x86_64.dmg` |
| Windows 10 or later, x64 | `Spider-Orb-0.1.0-x64-setup.exe` |
| Linux x64, any distribution with glibc 2.35 or later | `Spider-Orb-0.1.0-x86_64.AppImage` |
| Debian 12, Ubuntu 22.04 or later, x64 | `Spider-Orb-0.1.0-amd64.deb` |

The Mac downloads are signed and notarized. The Windows installer is not signed yet, so
Windows may ask before it runs. Linux needs a Vulkan graphics driver, and a Secret
Service such as GNOME Keyring to keep your key.

### Updates

From version 0.2.0 the app updates itself. Every six hours it reads `latest.json` from
the newest release on this repo. When that names a newer version, the app downloads the
file for your system and checks its size and SHA-256 against the feed. On a Mac it also
checks that Spider signed the new app. The update goes in when you quit, or at once when
you click **Restart to update** in the title bar.

The Mac app, the Windows installer and the AppImage update themselves. The `.deb` is
updated by downloading the new one. Version 0.1.0 has no updater, so download 0.2.0 by
hand once.

The request goes to GitHub, and the only thing it says about the app is its version.
To stop it, untick **Install updates by themselves** in About, or start the app with
`SPIDER_ORB_UPDATES=off`.
[docs/updates.md](docs/updates.md) has the details.

## What you can do

- **Watch and drive a page.** The picture in the window is the remote page. Clicks,
  typing and scrolling go to the remote browser.
- **Run several sessions.** Each one has its own browser, and you choose the country
  and how CAPTCHAs are handled.
- **Read the page.** Get the rendered HTML or a screenshot. With an AI Studio plan on
  your Spider account, the app can also ask Spider to read structured data off the
  page without selectors from you.
- **See what happened.** The activity panel lists each load, each CAPTCHA and the credits
  used.
- **Copy the code.** The code panel writes the current session as TypeScript, Python
  or Go for the [spider-browser](https://github.com/spider-rs/spider-browser) SDK.
- **Call it over HTTP.** Switch on the local API and any program on your computer can
  open sessions through the app.

## Use it from an AI agent

Spider Orb speaks the [Model Context Protocol](https://modelcontextprotocol.io), so an
agent can open a page, read it, click, type and scroll. Save your key in the app first,
then add it to Claude Code:

```bash
# macOS
claude mcp add spider-orb -- "/Applications/Spider Orb.app/Contents/MacOS/spider-orb" mcp
```

The app's local API tab shows this command for your system. Any other MCP client can run
the same program with `mcp` after it.

To watch the agent work, open the app and switch on the local API. Its sessions then open
in the window. With the window closed or the local API off, they run with no window, and
they close when the agent quits. An agent that is given its own `SPIDER_API_KEY` always
runs with no window, on that key.

| Tool | What it does |
|---|---|
| `open_session`, `close_session`, `list_sessions` | Start, end and list browsers |
| `navigate`, `go_back` | Move between pages |
| `read_page` | Read the text, and the links, buttons and fields in view with their positions |
| `screenshot` | See the part of the page in view |
| `click`, `type_text`, `press_key`, `scroll` | Act on the page |

An open session uses credits from your Spider account, whoever opened it.

You can store the key without the window too. The program reads it from stdin, so it
stays off the command line:

```bash
spider-orb key set < key.txt
```

## The local API

The local API is off until you switch it on in the app. It listens on `127.0.0.1`
only, and every request needs the token the app shows.

```bash
export ORB=http://127.0.0.1:7717
export ORB_TOKEN=paste-the-token-from-the-app

# Open a session
curl -s -X POST $ORB/v1/sessions \
  -H "Authorization: Bearer $ORB_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"url": "https://example.com"}'

# Read a page in one call
curl -s -X POST $ORB/v1/scrape \
  -H "Authorization: Bearer $ORB_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"url": "https://example.com"}'

# Take a screenshot
curl -s -X POST $ORB/v1/screenshot \
  -H "Authorization: Bearer $ORB_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"url": "https://example.com"}' -o page.png
```

| Route | What it does |
|---|---|
| `POST /v1/sessions` | Open a session and wait until it is ready |
| `GET /v1/sessions` | List sessions |
| `GET /v1/sessions/{id}` | Read one session |
| `DELETE /v1/sessions/{id}` | Close a session |
| `POST /v1/sessions/{id}/navigate` | Load an address in a session |
| `POST /v1/scrape` | Open, load, return the HTML, close |
| `POST /v1/screenshot` | Open, load, return a PNG, close |
| `POST /mcp` | Take a Model Context Protocol message |

### Without the window

On a server, or in a script, run the same API with no window. It reads the key from
`SPIDER_API_KEY`, then prints the address and the token.

```bash
SPIDER_API_KEY=your-key cargo run --release -p orb_api --example serve -- 7717
```

## Build from source

You need Rust. `rustup` reads `rust-toolchain.toml` and installs the right version.

```bash
git clone https://github.com/spider-rs/spider-orb-desktop
cd spider-orb-desktop
cargo run --release -p orb_app
```

`scripts/` holds the program that packages each system: `release-macos.sh`,
`package-windows.sh` and `package-linux.sh`. The top of each says how to build for it.

## Your key and your data

The app stores your key in the system keychain and sends it only to Spider when it
opens a session. It collects no analytics. [SECURITY.md](SECURITY.md) has the details
and says how to report a problem.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is split and what to run
before a pull request.

## License

MIT
