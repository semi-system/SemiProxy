"""Collects the licences of everything that goes into the application.

Usage: licenses.py BUILD_FOLDER QT_VERSION OUTPUT_FOLDER
"""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEXTS = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.IGNORECASE)

ABOUT = """SemiProxy is made available under the Apache License 2.0, see LICENSE.txt. It contains or comes with the work of others:

Qt {qt}, https://www.qt.io
    Under the GNU Lesser General Public License 3, see LGPL-3.0.txt and GPL-3.0.txt. It is used through its shared libraries, which you
    can replace by your own build of the same version. Its source is at https://download.qt.io/archive/qt/, and the parts of others in it
    are listed at https://doc.qt.io/qt-6/licenses-used-in-qt.html.
Scintilla, https://www.scintilla.org
    See Scintilla.txt.
OpenSSL, https://www.openssl.org
    Under the Apache License 2.0, see OpenSSL.txt.
ICU, https://icu.unicode.org, only on Linux
    Under the Unicode License 3, see Unicode.txt.
The runtime of Microsoft Visual C++, only on Windows
    Under the terms of Visual Studio, which allow to pass it on with a program.
SQLite, https://www.sqlite.org
    In the public domain.
SQLCipher, https://www.zetetic.net/sqlcipher
    Under a BSD license, see SQLCipher.txt.
Inter and JetBrains Mono
    Under the SIL Open Font License 1.1, see OFL-Inter.txt and OFL-JetBrainsMono.txt.

The libraries in Rust are listed in Rust.txt, each with its licence.
"""


def crates(target):
    """All that is part of the program, and not only used to build or to test it."""
    command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
    data = json.loads(subprocess.run(command, check=True, capture_output=True, cwd=ROOT, encoding="utf-8").stdout)
    packages = {package["id"]: package for package in data["packages"]}
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    waiting = [identifier for identifier, package in packages.items() if package["name"] == "semi-bridge"]
    found = set()
    while waiting:
        identifier = waiting.pop()
        if identifier in found:
            continue
        found.add(identifier)
        for dependency in nodes[identifier]["deps"]:
            # The sources of OpenSSL and SQLCipher are only there to be built, but end up inside.
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]) or dependency["name"] in ("openssl_src", "sqlcipher_src"):
                waiting.append(dependency["pkg"])
    return sorted((packages[identifier] for identifier in found if packages[identifier]["source"]), key=lambda package: package["name"])


def texts_of(package):
    folder = Path(package["manifest_path"]).parent
    return [path.read_text("utf-8", "replace").strip() for path in sorted(folder.iterdir()) if path.is_file() and TEXTS.match(path.name)]


def main():
    build, qt, output = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
    output.mkdir(parents=True, exist_ok=True)
    target = "x86_64-pc-windows-msvc" if sys.platform == "win32" else "x86_64-unknown-linux-gnu"
    parts, same = [], {}
    by_place = {}
    everything = crates(target)
    for package in everything:
        texts = texts_of(package)
        if texts:
            by_place.setdefault(package["repository"], texts)
    for package in everything:
        folder = Path(package["manifest_path"]).parent
        texts = texts_of(package)
        title = f"{package['name']} {package['version']}, {package['license'] or 'see below'}, {package['repository'] or ''}"
        if package["name"] == "openssl-src":
            shutil.copy2(folder / "openssl/LICENSE.txt", output / "OpenSSL.txt")
        if package["name"] == "sqlcipher-src":
            shutil.copy2(folder / "sqlcipher/LICENSE-sqlcipher", output / "SQLCipher.txt")
        if not texts:
            # Some leave it to another package from the same place.
            texts = by_place.get(package["repository"], [])
        if not texts and not package["license"]:
            sys.exit(f"Nobody knows the licence of {package['name']}")
        text = "\n\n".join(texts) or f"Its package has no text of {package['license']}."
        # Many have exactly the same one.
        same.setdefault(text, []).append(title)
    for text, titles in same.items():
        parts.append("\n".join(titles) + "\n\n" + text)
    (output / "Rust.txt").write_text(("\n\n" + "=" * 100 + "\n\n").join(parts) + "\n", "utf-8")
    (output / "README.txt").write_text(ABOUT.format(qt=qt), "utf-8")
    shutil.copy2(ROOT / "LICENSE", output / "LICENSE.txt")
    for path in [*(ROOT / "third_party/licenses").glob("*.txt"), *(ROOT / "app/fonts").glob("OFL-*.txt")]:
        shutil.copy2(path, output)
    shutil.copy2(build / "_deps/scintilla-src/License.txt", output / "Scintilla.txt")
    print(f"Licences of {sum(map(len, same.values()))} libraries in {output}")


if __name__ == "__main__":
    main()
