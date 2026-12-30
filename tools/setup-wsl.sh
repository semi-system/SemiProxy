#!/usr/bin/env bash
# Installs the Linux build dependencies on Ubuntu 26.04. Safe to run repeatedly.
set -euo pipefail

packages=(
  build-essential cmake ninja-build pkg-config patchelf perl python3
  qt6-base-dev qt6-wayland fcitx5-frontend-qt6 fonts-noto-core
)

missing=()
for package in "${packages[@]}"; do
  dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -q "install ok installed" || missing+=("$package")
done
if ((${#missing[@]})); then
  echo "Installing: ${missing[*]}"
  sudo apt-get update -qq
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${missing[@]}"
fi
command -v cargo >/dev/null || { echo "Rust is missing: see https://rustup.rs"; exit 1; }

cmake --version | head -n 1
qmake6 -query QT_VERSION
df -h --output=avail "$HOME" | tail -n 1
