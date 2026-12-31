"""Collects the application and the Qt it needs in one folder that can be moved, and makes of it an archive and something to install.

Usage: package.py BUILD_FOLDER QT_FOLDER OUTPUT_FOLDER
"""

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

from sign import sign

ROOT = Path(__file__).resolve().parent.parent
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
            if source == known.get(name):
                keep_license(Path(source), folder / "licenses")
            waiting.append(libraries / name)

    (folder / "qt.conf").write_text("[Paths]\nPrefix = .\nPlugins = plugins\n")
    for path in [folder / PROGRAM, *folder.rglob("*.so*")]:
        path.chmod(0o755)
        subprocess.run(["strip", "--strip-unneeded", path], check=True)
        place = os.path.relpath(libraries, path.parent)
        subprocess.run(["patchelf", "--set-rpath", f"$ORIGIN/{place}", path], check=True)


def keep_license(library, folder):
    """What the system says about a library of its own that the package takes along."""
    for place in (library, Path(str(library).replace("/lib/", "/usr/lib/", 1)), library.resolve()):
        owner = subprocess.run(["dpkg", "-S", place], capture_output=True, text=True)
        if owner.returncode == 0:
            package = owner.stdout.split(":")[0]
            shutil.copyfile(Path("/usr/share/doc") / package / "copyright", folder / f"{package}.txt")
            return
    sys.exit(f"Nobody knows where {library} comes from")


def deb(folder, output, version):
    """Installs into /opt, as it brings along all that it needs."""
    root = output / "deb"
    shutil.copytree(folder, root / "opt" / PROGRAM, symlinks=True)
    for source, place in [("packaging/semiproxy.desktop", "usr/share/applications"), ("packaging/semiproxy.xml", "usr/share/mime/packages"),
                          ("app/icon/semiproxy.png", "usr/share/icons/hicolor/256x256/apps")]:
        (root / place).mkdir(parents=True)
        shutil.copyfile(ROOT / source, root / place / Path(source).name)
    (root / "usr/bin").mkdir()
    (root / "usr/bin" / PROGRAM).symlink_to(f"/opt/{PROGRAM}/{PROGRAM}")
    size = sum(path.stat().st_size for path in root.rglob("*") if path.is_file()) // 1024
    (root / "DEBIAN").mkdir()
    (root / "DEBIAN/control").write_text(f"""Package: {PROGRAM}
Version: {version}
Architecture: amd64
Maintainer: semi-system <semi-system@users.noreply.github.com>
Installed-Size: {size}
Depends: libc6 (>= 2.35), libstdc++6, libgl1, libegl1, libfontconfig1, libfreetype6, libdbus-1-3, libglib2.0-0 | libglib2.0-0t64, libx11-6, libx11-xcb1, libxcb1, libwayland-client0, libwayland-cursor0, libwayland-egl1
Section: net
Priority: optional
Homepage: https://github.com/semi-system/SemiProxy
Description: Intercept, inspect and replay HTTP traffic
 A native tool to test the security of web applications: a proxy with a
 history, Intercept, Repeater, Intruder, Decoder and Comparer.
""")
    for path in root.rglob("*"):
        if path.is_dir():
            path.chmod(0o755)
    subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", root, output / f"{NAME}-{version}-linux-x64.deb"], check=True)
    shutil.rmtree(root)


def setup(folder, output, version):
    program = shutil.which("makensis") or r"C:\Program Files (x86)\NSIS\makensis.exe"
    target = output / f"{NAME}-{version}-windows-x64-setup.exe"
    # What the uninstaller takes away, and nothing else.
    inside = sorted((path.relative_to(folder) for path in folder.rglob("*")), key=lambda path: len(path.parts), reverse=True)
    lines = [f'  {"RMDir" if (folder / path).is_dir() else "Delete"} "$INSTDIR\\{str(path).replace("/", chr(92))}"' for path in inside]
    remove = output / "remove.nsh"
    remove.write_text("!macro REMOVE_FILES\n" + "\n".join(lines) + "\n!macroend\n", "utf-8")
    subprocess.run([program, "-V2", f"-DVERSION={version}", f"-DFOLDER={folder}", f"-DOUTPUT={target}", f"-DROOT={ROOT}",
                    f"-DREMOVE={remove}",
                    f"-DPYTHON={sys.executable}", f"-DSIGN={ROOT / 'tools/sign.py'}", ROOT / "packaging/windows.nsi"], check=True)
    remove.unlink()
    sign(target)


def windows(build, qt, folder):
    shutil.copy2(build / f"{PROGRAM}.exe", folder)
    subprocess.run([qt / "bin/windeployqt.exe", "--release", "--no-translations", "--no-system-d3d-compiler", "--no-system-dxc-compiler",
                    "--no-opengl-sw",
                    "--no-compiler-runtime", folder / f"{PROGRAM}.exe"], check=True)
    sign(folder / f"{PROGRAM}.exe")
    # Not every Windows has the runtime of the compiler.
    runtime = next(Path(os.environ["VCToolsRedistDir"]).glob("x64/Microsoft.VC*.CRT"))
    for library in runtime.glob("*.dll"):
        shutil.copy2(library, folder)


def main():
    build, qt, output = (Path(argument).resolve() for argument in sys.argv[1:4])
    folder = output / NAME
    folder.mkdir(parents=True)
    on_windows = sys.platform == "win32"
    version = re.search(r"project\(\w+ VERSION ([\d.]+)", (ROOT / "CMakeLists.txt").read_text()).group(1)
    subprocess.run([sys.executable, ROOT / "tools/licenses.py", build, qt.parent.name, folder / "licenses"], check=True)
    (windows if on_windows else linux)(build, qt, folder)
    size = sum(path.stat().st_size for path in folder.rglob("*") if path.is_file())
    print(f"{size / 1048576:.0f} MB in {folder}")
    # An archive keeps the permission to run, which a plain folder loses on its way through CI.
    archive = output / f"{NAME}-{version}-{'windows' if on_windows else 'linux'}-x64"
    shutil.make_archive(str(archive), "zip" if on_windows else "gztar", output, NAME)
    (setup if on_windows else deb)(folder, output, version)
    shutil.rmtree(folder)


if __name__ == "__main__":
    main()
