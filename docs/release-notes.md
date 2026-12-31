SemiProxy is a native desktop tool to intercept, inspect and replay HTTP traffic.

New in 0.3.0:

- Projects are saved as `.spx`, a format of SemiProxy itself that other programs cannot read. It is encrypted, but with a key that is part of the program and the same for all: whoever has SemiProxy can open every project. It does not protect the cookies and tokens in it.
- Projects from before, `.semi`, can still be opened. **Save as** makes an `.spx` of them.
- As before everything is written into the file at once, and SemiProxy asks when it is closed if a project was never saved.

| System | To install | Without installing |
|---|---|---|
| Windows 10 21H2 or later, 64-bit | `SemiProxy-…-windows-x64-setup.exe` | `SemiProxy-…-windows-x64.zip` |
| Linux with glibc 2.35 or later, 64-bit | `SemiProxy-…-linux-x64.deb` | `SemiProxy-…-linux-x64.tar.gz` |

The programs for Windows are signed by *Semi System Org* with a certificate of its own, so Windows still asks whether you trust an unknown publisher (SHA-256 of the certificate: `EDB4514FE009C0594C1250B901E9BABD09DA36ADBBEDEAAF9D510BD5DD03A7A8`). `SHA256SUMS.txt` tells whether a file came as it was made.

What it can do: [README](https://github.com/semi-system/SemiProxy#readme).
