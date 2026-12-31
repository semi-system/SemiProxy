# SemiProxy

A native desktop tool to intercept, inspect and replay HTTP traffic when testing the security of web applications. For Windows and Linux, without artificial limits.

![HTTP history](docs/pictures/history.png)

![Intruder](docs/pictures/intruder.png)

Only use it on systems that are yours or that you are allowed to test.

## What works

- A proxy for HTTP/1.1, HTTP/2 and HTTPS, from TLS 1.0 on. With HTTP/1.1 every byte of a message is kept as it was sent.
- **Open browser** starts the Edge, Chrome, Chromium or Brave that you have, with a profile of its own that goes through the proxy. Nothing has to be installed or set up. It does not sign in anywhere by itself, and has no SmartScreen, which would tell Microsoft every address that you test: use it for testing only.
- A history that stays fast with a hundred thousand requests: words or regular expressions, also inside compressed bodies, by status and kind, with notes and colours.
- **Intercept** holds requests, and responses if you like, until you have looked at them, changed them, or dropped them. The history keeps both versions.
- **Repeater** sends a request again exactly as you have written it, however wrong it is, and remembers everything that was sent.
- **Intruder** sends many versions of a request: Sniper, Battering ram, Pitchfork and Cluster bomb, with lists, files, numbers and brute force. There is no speed limit; tens of thousands of requests per second are possible.
- **Target** shows the hosts and folders you have seen as a tree, and has the scope, so that only what you work on is shown and held.
- **WebSockets history** shows what was said in both directions, also if it was compressed.
- **Match and replace** changes headers, first lines and bodies on their way.
- **Decoder** and **Comparer**, for any message or a part of it.
- An upstream proxy, HTTP or SOCKS5, if your servers are behind one.
- **AI access**: Claude Code, Cursor, VS Code and others can work with your history and send requests, within limits that you set.
- Projects in a single file, `.spx`, and what a crash has left can be recovered. The file is encrypted with a key that is part of SemiProxy: other programs cannot read it, but everybody with SemiProxy can, so be careful whom you give it to.

## Installing

From the [releases](https://github.com/semi-system/SemiProxy/releases):

| System | To install | Without installing |
|---|---|---|
| Windows 10 21H2 or later, 64-bit | `…-windows-x64-setup.exe` | `…-windows-x64.zip` |
| Linux with glibc 2.35 or later, 64-bit | `…-linux-x64.deb`, with `sudo apt install ./<file>` | `…-linux-x64.tar.gz` |

The programs for Windows are signed by *Semi System Org* with a certificate of its own, which nobody vouches for, so Windows still asks whether you trust an unknown publisher. Removing SemiProxy leaves your projects, settings and certificate where they are.

## If you know Burp Suite

Tabs, menus and shortcuts are where you expect them: Ctrl+R sends to Repeater, Ctrl+I to Intruder, Ctrl+F forwards, Ctrl+T turns Intercept on and off, Ctrl+Shift and a letter goes to a tab. To send a request with HTTP/2 or HTTP/1.1, write that in its first line.

Not there: a scanner, extensions, Collaborator, and changing WebSocket messages.

## Letting an AI in

Turn it on in **Settings, AI access**, and use **Copy setup for** there. For Claude Code it copies a command such as:

```bash
claude mcp add --transport http semiproxy http://127.0.0.1:8765/mcp --header "Authorization: Bearer <token>"
```

For VS Code save the copied text as `.mcp.json` in the folder that you open (in `.vscode/mcp.json` it is ignored), and for Cursor as `.cursor/mcp.json`. The token is in it, so do not commit it.

Programs that start a command instead can use `semiproxy --mcp`; SemiProxy itself has to be running. Both speak the [Model Context Protocol](https://modelcontextprotocol.io).

- It is off until you turn it on, only listens on this computer, and needs the token. Websites cannot reach it.
- An AI can search and read the history, the site map, WebSocket messages and results of Intruder. Only if you allow it, it can also send requests and start attacks of up to 10,000 requests, and only to addresses that a rule of your **scope** includes. Without such a rule it can send nothing.
- Cookies, tokens, passwords and keys are hidden from it, unless you turn that off beside the access itself. It sees a mark such as `[hidden:3fa94c21be07]`, and when it sends that to the same site, SemiProxy puts the real value in. What is a secret is guessed from names and shapes, so some can still get through, and by searching it can find out whether a text is there. Whatever an AI reads goes to whoever runs it.
- Sites can write text that is meant to mislead an AI. SemiProxy tells it so, but keep the scope small, and look at what it does: everything it sends is in the tab **AI** of Repeater or in Intruder, and the status bar shows its last calls.

## The certificate

SemiProxy makes a certificate authority of its own when it starts for the first time. Its private key stays in `ca.pem` in the data folder, which only you can read:

- Windows: `%LOCALAPPDATA%\semi-system\SemiProxy`
- Linux: `~/.local/share/semi-system/SemiProxy`

**Open browser** needs nothing else. For another browser or a phone, export the certificate in the settings and trust it there. To undo that, remove "SemiProxy CA" from the certificates you trust. Whoever has `ca.pem` could read the traffic of everything that trusts it, so never give it away.

## Taking part

[Contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), and how to [report a security problem](SECURITY.md) in private.

## Licence

[Apache License 2.0](LICENSE). SemiProxy comes with Qt (LGPL 3), Scintilla, OpenSSL, the fonts Inter and JetBrains Mono and libraries in Rust, each under its own licence. The folder `licenses` of every package has all of them.

## Building

On Ubuntu 26.04, or WSL:

```bash
bash tools/setup-wsl.sh
cmake --preset dev && cmake --build --preset dev && ctest --preset dev
bash tools/check.sh          # every check, as in CI
bash tools/test-windows.sh   # in WSL: builds for Windows and runs all tests on Windows itself
```

How it is tested, and what was tried by hand: [docs/testing.md](docs/testing.md). How it is built inside: [design](docs/superpowers/specs/2026-12-30-semiproxy-design.md).
