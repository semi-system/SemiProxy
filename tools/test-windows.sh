#!/usr/bin/env bash
# Builds for Windows in WSL and runs all tests on Windows itself, without waiting for CI. The first time it fetches Qt for MinGW.
# Usage: test-windows.sh [rust|interface]
set -euo pipefail
cd "$(dirname "$0")/.."
command -v cmd.exe >/dev/null || { echo "This needs WSL"; exit 1; }

version=$(qmake6 -query QT_VERSION)
tools="$HOME/build/semiproxy/tools"
export QT_WINDOWS="${QT_WINDOWS:-$tools/qt-windows/$version/mingw_64}"
if [[ ! -f $QT_WINDOWS/bin/Qt6Widgets.dll ]]; then
  [[ -x $tools/venv/bin/aqt ]] || { python3 -m venv --clear "$tools/venv" && "$tools/venv/bin/pip" install -q aqtinstall==3.3.0; }
  "$tools/venv/bin/aqt" install-qt windows desktop "$version" win64_mingw -O "$tools/qt-windows" --archives qtbase MinGW
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/build/semiproxy/cargo}" CARGO_INCREMENTAL=0
# For trying, not for giving away.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

rust() {
  # Windows itself runs what comes out.
  cargo test --workspace --locked --no-fail-fast --target x86_64-pc-windows-gnu
}

interface() {
  cmake --preset windows
  cmake --build --preset windows
  local built="$HOME/build/semiproxy/cmake/windows" folder=out/windows
  mkdir -p "$folder/platforms"
  cp -u "$QT_WINDOWS"/bin/Qt6{Core,Gui,Widgets,Network,Test}.dll "$folder/"
  for runtime in libgcc_s_seh-1.dll libstdc++-6.dll libwinpthread-1.dll; do
    cp -u "$(x86_64-w64-mingw32-g++-posix -print-file-name=$runtime)" "$folder/"
  done
  cp -u "$QT_WINDOWS"/plugins/platforms/{qoffscreen,qwindows}.dll "$folder/platforms/"
  cp "$built"/{semiproxy,tst_*}.exe "$folder/"
  export QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 WSLENV="QT_QPA_PLATFORM:QT_FORCE_STDERR_LOGGING"
  cd "$folder"
  local failed=0
  for test in tst_*.exe; do
    if "./$test" >"$test.txt" 2>&1; then
      echo "$test: $(grep '^Totals' "$test.txt")"
    else
      echo "FAILED $test"
      grep -v '^PASS' "$test.txt"
      failed=1
    fi
  done
  return $failed
}

if [[ $# -gt 0 ]]; then "$1"; else rust && interface; fi
