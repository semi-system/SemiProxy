# Testing

| What | How | Where |
|---|---|---|
| Rules of HTTP, proxy, projects, filter | `cargo test --workspace` | Linux, Windows |
| Anything a server could send | `cargo +nightly fuzz run head`, `body` | CI, Linux |
| Interface | `ctest --preset dev` | Linux, Windows |
| Memory errors in C++ | `ctest --preset asan` | Linux |
| A real browser through the proxy | part of `cargo test`, with every browser that is installed | Linux, Windows |
| Speed | `cargo test --release -p semi-core --test performance -- --nocapture` | by hand |
| Pictures of settings and banners | `PICTURES=<folder> tst_project pictures` | by hand |

Tests only talk to servers on the same computer.

## Measured

On an i7-10700 with 32 GB, in WSL, on 2026-12-30:

| What | Goal | Measured |
|---|---|---|
| Added to a request on an open HTTPS connection | below 5 ms | 0.12 ms |
| 200 connections at once with 10 requests each | nothing lost | 2000 of 2000, in 1.2 s |
| Scrolling through 100,000 rows, for each page | below 50 ms | below 50 ms, also on Windows |
| Opening a body of 10 MB in one line | below 1 s | below 0.2 s |

## Tried by hand

2026-12-30, Windows 10 21H2, Edge: opened a browser with the arguments of SemiProxy and visited <https://example.com>. The page came without a warning about its certificate, and 19 requests were in the history, with those that Edge makes by itself.

2026-12-30, Windows 10 21H2, Edge without a window, through the proxy to real servers:

| What | Result |
|---|---|
| <https://cloudflare.com/cdn-cgi/trace> | The server says `http=http/2` |
| A download of 99 MB | Complete, in 5.3 s |
| An upload of 10 MB | 200, in 2.2 s |
| `wss://echo.websocket.org` | All messages came back, and are in the WebSockets history, also the compressed one |
| A video, played from its middle | Plays; the parts that the browser did not want any more are marked as such |

SemiProxy never used more than 111 MB of memory for this.

2026-12-31, Windows, Claude Code 2 as a client of the AI access: it connects over HTTP, a wrong token is refused, and `semiproxy --mcp` answers through input and output.

2026-12-31, Linux, VS Code 1.151 on a display that nobody sees: with the setup from the settings in `.mcp.json` it finds all tools, over HTTP and with `semiproxy --mcp`, and reads the history. The same text in `.vscode/mcp.json` is ignored without a word.

2026-12-31, Windows: SemiProxy was ended by force in the middle of a download. The next start offered its project, and it opens with what had come until then.

2026-12-31, Windows, Edge: a new profile signs in with the account of Windows by itself. With the arguments of SemiProxy it does not (`account_info` stays empty), and SmartScreen is not told what is visited. A login with a form and a session cookie works through the proxy, on a public site for such tests.

On Linux CI also starts the package with a real window on X11 and on Wayland, each on a display that nobody sees.

The installers are installed, started and removed by CI on both systems.

## Releasing

Set the version in `CMakeLists.txt` and in `Cargo.toml` (a test compares them), write [release-notes.md](release-notes.md), start the workflow by hand once to see that signing works, and push a tag such as `v0.2.0`. CI tests it, packs it and makes the release.

For a tag, and for a run started by hand, CI signs the programs for Windows with the secrets `SIGNING_CERTIFICATE` (the `.p12` in base64) and `SIGNING_PASSWORD`. Without them the package is made without a signature, as in pull requests, and a tag fails.
