SemiProxy is a native desktop tool to intercept, inspect and replay HTTP traffic.

New in 0.2.1:

- Ids that an AI gets belong to one project. After another one was opened, no connected program can read the wrong request with an old id.
- Private keys and the keys of AWS, GitHub, GitLab, Stripe, Slack, Google and AI services are hidden from an AI by their shape, also without a name beside them.
- A hidden value no longer follows a redirect to another port, or from HTTPS to HTTP.
- The window says so when an AI sees all secrets.
- Deleting the results of an attack makes the file of a new project smaller, and does not stop the window.
- The settings say where the setup for VS Code and Cursor has to be saved.

| System | To install | Without installing |
|---|---|---|
| Windows 10 21H2 or later, 64-bit | `SemiProxy-…-windows-x64-setup.exe` | `SemiProxy-…-windows-x64.zip` |
| Linux with glibc 2.35 or later, 64-bit | `SemiProxy-…-linux-x64.deb` | `SemiProxy-…-linux-x64.tar.gz` |

The programs for Windows are signed by *Semi System Org* with a certificate of its own, so Windows still asks whether you trust an unknown publisher (SHA-256 of the certificate: `EDB4514FE009C0594C1250B901E9BABD09DA36ADBBEDEAAF9D510BD5DD03A7A8`). `SHA256SUMS.txt` tells whether a file came as it was made.

What it can do: [README](https://github.com/semi-system/SemiProxy#readme).
