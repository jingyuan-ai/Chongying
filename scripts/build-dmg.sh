#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "DMG 只能在 macOS 上打包。请在 Mac 15.6.1（或同为 macOS 15 的电脑）上运行："
  echo "  npm run build:dmg"
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-15.0}"
npm run build:dmg
echo
echo "安装包在 src-tauri/target/release/bundle/dmg/"
