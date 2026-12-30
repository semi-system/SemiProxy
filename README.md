# SemiProxy

A native desktop tool to intercept, inspect and replay HTTP traffic, for Windows and Linux. Work in progress.

- What it will be: [design](docs/superpowers/specs/2026-12-30-semiproxy-design.md)
- What is being built now: [plan](docs/superpowers/plans/2026-12-30-foundation-and-proxy.md)

## Building

On Ubuntu 26.04, or WSL:

```bash
bash tools/setup-wsl.sh
cmake --preset dev && cmake --build --preset dev && ctest --preset dev
bash tools/check.sh   # every check, as in CI
```

Ready builds for both systems are attached to every run of the `build` workflow.
