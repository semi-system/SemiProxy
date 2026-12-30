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
