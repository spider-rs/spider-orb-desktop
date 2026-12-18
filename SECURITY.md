# Security

## Report a problem

Email maintainers@spider.cloud. Please do not open a public issue for a security
problem. Say what you found, how to reproduce it and which version you ran.

## What the app does with your key

Your Spider API key is stored in the system keychain. On macOS that is Keychain, on
Windows the Credential Manager, on Linux the Secret Service. The app writes the key to
no file and no log. If you set `SPIDER_API_KEY`, the app uses that for the run and
stores nothing.

The app sends the key to `browser.spider.cloud` when it opens a session. It sends it
nowhere else. For tests, `SPIDER_ORB_SERVER` can point the app at a stand-in service,
and the app accepts that address only when it is on this computer. It never sends the
key from your keychain there, only a key from `SPIDER_API_KEY`.

## The local API

The local API is off until you switch it on. When it is on:

- It listens on `127.0.0.1` only. The code takes a port and never an address, so it
  cannot be bound to another interface.
- Every request needs the bearer token the app shows. The app makes a new token each
  time you switch the API on.
- It refuses a request whose `Host` header is not the local address, and it sends no
  CORS headers, so a web page in your browser cannot call it.

Any program on your computer that has the token can open sessions on your key, and
sessions cost credits. It can also list, steer and close the sessions you opened in
the window, and read their addresses and titles. Switch the API off when you are not
using it.

## What the app does not do

The app collects no analytics, and it does not update itself. It makes one kind of
network connection, the browser session you open. The sign-up link it opens in your
browser carries a source tag, so Spider can tell the visit came from this app.
