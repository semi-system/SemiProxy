"""Collects the application and the Qt it needs in one folder that can be moved, and packs that folder.

Usage: package.py BUILD_FOLDER QT_FOLDER OUTPUT_FOLDER
"""

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

NAME = "SemiProxy"
PROGRAM = "semiproxy"

# Of the ways to show something: the two that desktops have, and one for tests without a display.
LINUX_PLUGINS = ["platforms/libqxcb.so", "platforms/libqwayland.so", "platforms/libqoffscreen.so", "platforminputcontexts/*",
                 "platformthemes/*", "xcbglintegrations/*", "wayland-shell-integration/libxdg-shell.so",
                 "wayland-decoration-client/*", "wayland-graphics-integration-client/libqt-plugin-wayland-egl.so"]
# On every desktop: the C library, drivers for graphics, the display itself, and fonts. The runtime of C++ is among them because the
# drivers need the system's own, which may be newer. Another copy would do harm.
OF_DESKTOP = re.compile(
    r"(ld-linux-x86-64|libc|libm|libdl|libpthread|librt|libresolv|libstdc\+\+|libgcc_s|libGL|libEGL|libgbm|libdrm|libX11|libX11-xcb|"
    r"libxcb|libxcb-glx|libwayland-(client|cursor|egl)|libfontconfig|libfreetype|libz|libglib-2\.0|libgthread-2\.0|libdbus-1)\.so\.\d+")
# Only works where GTK is, and is left alone where it is not.
OPTIONAL = "libqgtk3.so"


def output_of(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def needed(path):
    """The names of the libraries that a file asks for when it is loaded."""
    return re.findall(r"NEEDED\s+(\S+)", output_of("objdump", "-p", path))


def linux(build, qt, folder):
    libraries = folder / "lib"
    libraries.mkdir()
    shutil.copy2(build / PROGRAM, folder)
    for pattern in LINUX_PLUGINS:
        found = list((qt / "plugins").glob(pattern))
        if not found:
            sys.exit(f"Qt has no {pattern}")
        for plugin in found:
            target = folder / "plugins" / plugin.relative_to(qt / "plugins")
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(plugin, target)

    known = dict(re.findall(r"^\s+(\S+) \(libc6,x86-64[^)]*\) => (\S+)$", output_of("/sbin/ldconfig", "-p"), re.MULTILINE))
    waiting = [folder / PROGRAM, *(path for path in (folder / "plugins").rglob("*.so") if path.name != OPTIONAL)]
    while waiting:
        for name in needed(waiting.pop()):
            if OF_DESKTOP.fullmatch(name) or (libraries / name).exists():
                continue
            source = qt / "lib" / name if (qt / "lib" / name).exists() else known.get(name)
            if not source:
                sys.exit(f"This computer lacks {name}, which the package has to take along")
            shutil.copy2(source, libraries / name)
            waiting.append(libraries / name)

    (folder / "qt.conf").write_text("[Paths]\nPrefix = .\nPlugins = plugins\n")
    for path in [folder / PROGRAM, *folder.rglob("*.so*")]:
        path.chmod(0o755)
        subprocess.run(["strip", "--strip-unneeded", path], check=True)
        place = os.path.relpath(libraries, path.parent)
        subprocess.run(["patchelf", "--set-rpath", f"$ORIGIN/{place}", path], check=True)


def windows(build, qt, folder):
    shutil.copy2(build / f"{PROGRAM}.exe", folder)
    subprocess.run([qt / "bin/windeployqt.exe", "--release", "--no-translations", "--no-system-d3d-compiler", "--no-opengl-sw",
                    "--no-compiler-runtime", folder / f"{PROGRAM}.exe"], check=True)
    # Not every Windows has the runtime of the compiler.
    runtime = next(Path(os.environ["VCToolsRedistDir"]).glob("x64/Microsoft.VC*.CRT"))
    for library in runtime.glob("*.dll"):
        shutil.copy2(library, folder)


def main():
    build, qt, output = (Path(argument).resolve() for argument in sys.argv[1:4])
    folder = output / NAME
    folder.mkdir(parents=True)
    on_windows = sys.platform == "win32"
    (windows if on_windows else linux)(build, qt, folder)
    size = sum(path.stat().st_size for path in folder.rglob("*") if path.is_file())
    print(f"{size / 1048576:.0f} MB in {folder}")
    # An archive keeps the permission to run, which a plain folder loses on its way through CI.
    archive = output / f"{NAME}-{'windows' if on_windows else 'linux'}-x64"
    shutil.make_archive(str(archive), "zip" if on_windows else "gztar", output, NAME)
    shutil.rmtree(folder)


if __name__ == "__main__":
    main()
