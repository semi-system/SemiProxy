# Contributing to SemiProxy

Reports, fixes and trying things on real computers are all welcome. Please read the [code of conduct](CODE_OF_CONDUCT.md) first. Security problems do **not** go into an issue: see [SECURITY.md](SECURITY.md).

## Something does not work

Use the [form for it](https://github.com/semi-system/SemiProxy/issues/new/choose). What helps most is the version, the system, and the smallest request that shows it. **Everybody can read an issue:** leave out cookies, tokens and the names of sites that you test for others, and never attach a project file.

## An idea

Tell what you wanted to do and what stood in the way, before how it could be solved. SemiProxy has no artificial limits and collects nothing about anybody, and that stays so.

## Building

On Ubuntu 26.04, or WSL:

```bash
bash tools/setup-wsl.sh            # tools and Qt
cmake --preset dev && cmake --build --preset dev && ctest --preset dev
bash tools/check.sh                # every check, as in CI
```

`semiproxy --demo 1000 --data <folder>` starts with made-up requests, apart from your own data.

## Finding your way

| Where | What |
|---|---|
| `crates/semi-http` | The rules of HTTP: heads, bodies, compression. Knows nothing of the network |
| `crates/semi-core` | Proxy, projects, Intercept, Repeater, Intruder. Knows nothing of the interface |
| `crates/semi-mcp` | Access for AI programs |
| `crates/semi-bridge` | The only door between Rust and C++, without any logic |
| `app` | The interface in C++ and Qt Widgets |
| `docs` | [How it is tested](docs/testing.md), and the design |

## What is easy to miss

- **What was sent stays as it was sent.** Strange requests are strange on purpose. Nothing is repaired without being asked.
- **Everything from a server is hostile:** it has limits in size and in time, and is shown as plain text.
- **The thread of the interface never waits** for the network or for a large file.
- **Tests only talk to servers on the same computer**, see `crates/semi-testserver`.
- **An older project always opens.** Add a step to `MIGRATIONS`, and never change one that was released.
- **A new library** has to be free to use beside Apache-2.0, and worth its size. Ask first.
- **Comments** tell why, not what, in English.

## Pull requests

1. One thing at a time, from a branch of `main`.
2. A test that fails without the change, wherever there can be one.
3. `bash tools/check.sh` passes.
4. The description says what changes for whoever uses SemiProxy, and what was tried on which system.

What you contribute is under the [Apache License 2.0](LICENSE), like the rest.
