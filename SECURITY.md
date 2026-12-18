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
nowhere else.

## The local API

The local API is off until you switch it on. When it is on:

- It listens on `127.0.0.1` only. The code takes a port and never an address, so it
  cannot be bound to another interface.
- Every request needs the bearer token the app shows. The app makes a new token each
  time you switch the API on.
- It refuses a request whose `Host` header is not the local address, and it sends no
  CORS headers, so a web page in your browser cannot call it.

Any program on your computer that has the token can open sessions on your key, and
sessions cost credits. Switch the API off when you are not using it.

## What the app does not do

It collects no analytics, and it does not update itself. It makes one kind of network
connection, the browser session you open.
