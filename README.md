# SemiProxy

A native desktop tool to intercept, inspect and replay HTTP traffic when testing the security of web applications. For Windows and Linux, without artificial limits. Work in progress.

![HTTP history](docs/pictures/history.png)

Only use it on systems that are yours or that you are allowed to test.

## What works

- A proxy for HTTP/1.1 and HTTPS, from TLS 1.0 on. Every byte of a message is kept as it was sent.
- **Open browser** starts the Edge, Chrome, Chromium or Brave that you have, with a profile of its own that goes through the proxy. Nothing has to be installed or set up.
- A history that stays fast with a hundred thousand requests: words or regular expressions, also inside compressed bodies, by status and kind, with notes and colours.
- **Intercept** holds requests, and responses if you like, until you have looked at them, changed them, or dropped them. The history keeps both versions.
- **Repeater** sends a request again exactly as you have written it, however wrong it is, and remembers everything that was sent.
- **Intruder** sends many versions of a request: Sniper, Battering ram, Pitchfork and Cluster bomb, with lists, files, numbers and brute force. There is no speed limit; tens of thousands of requests per second are possible.
- A scope, so that only what you work on is shown and held.
- Projects in a single file, and what a crash has left can be recovered.

## Installing

Take the archive for your system from the newest run of the `build` workflow, unpack it, and start `semiproxy`.

## The certificate

SemiProxy makes a certificate authority of its own when it starts for the first time. Its private key stays in `ca.pem` in the data folder, which only you can read:

- Windows: `%LOCALAPPDATA%\semi-system\SemiProxy`
- Linux: `~/.local/share/semi-system/SemiProxy`

**Open browser** needs nothing else. For another browser or a phone, export the certificate in the settings and trust it there. To undo that, remove "SemiProxy CA" from the certificates you trust. Whoever has `ca.pem` could read the traffic of everything that trusts it, so never give it away.

## Licence

[Apache License 2.0](LICENSE). SemiProxy comes with Qt (LGPL 3), Scintilla, OpenSSL and the fonts Inter and JetBrains Mono, each under its own licence.

## Building

On Ubuntu 26.04, or WSL:

```bash
bash tools/setup-wsl.sh
cmake --preset dev && cmake --build --preset dev && ctest --preset dev
bash tools/check.sh          # every check, as in CI
bash tools/test-windows.sh   # in WSL: builds for Windows and runs all tests on Windows itself
```

How it is tested, and what was tried by hand: [docs/testing.md](docs/testing.md). How it is built inside: [design](docs/superpowers/specs/2026-12-30-semiproxy-design.md).
