#!/usr/bin/env bash
# Builds the native release: the web view's pages (vite build → dist/, embedded in the exe),
# fluentcal.exe, and the GitHub installer FluentCal_<version>_x64-setup.exe next to the exe.
# Needs the native toolchain on PATH (native/.cargo/config.toml) and NSIS (makensis; Tauri's
# copy in %LOCALAPPDATA%\tauri\NSIS works).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
if [[ $# -gt 1 || ( $# -eq 1 && "$1" != --ics-only ) ]]; then
  echo "Usage: scripts/build-native.sh [--ics-only]" >&2
  exit 1
fi
source "$root/scripts/microsoft-client.sh"
calendar_args=()
suffix=""
if [[ ${1:-} == --ics-only || ${FLUENTCAL_MICROSOFT_ICS_ONLY:-} == 1 ]]; then
  unset FLUENTCAL_MICROSOFT_CLIENT_ID
  calendar_args+=('-DMICROSOFT_ICS_ONLY')
  suffix="-outlook-ics-only"
else
  load_microsoft_client required
  calendar_args+=("-DMICROSOFT_CLIENT_ID=${FLUENTCAL_MICROSOFT_CLIENT_ID}")
fi
if [[ ${1:-} == --ics-only ]]; then
  calendar_args+=('-DGOOGLE_ICS_ONLY')
  suffix="-ics-only"
else
  google_config="${FLUENTCAL_GOOGLE_DESKTOP_FILE:-$LOCALAPPDATA/FluentCal-Build/google-desktop.json}"
  if [[ ! -f "$google_config" ]]; then
    echo "Missing FluentCal Google desktop configuration. Set FLUENTCAL_GOOGLE_DESKTOP_FILE or explicitly build --ics-only." >&2
    exit 1
  fi
  calendar_args+=("-DGOOGLE_DESKTOP=$(cygpath -aw "$google_config")")
fi
npx vite build --logLevel warn
llvm_mingw_bin="$HOME/tools/llvm-mingw/bin"
if [[ -d "$llvm_mingw_bin" ]]; then
  PATH="$PATH:$llvm_mingw_bin"
  export PATH
fi
cd native
exe="$(cargo build --locked --release -q -p fluentcal-native --bin fluentcal --message-format=json \
  | grep -o '"executable":"[^"]*fluentcal\.exe"' | tail -1 \
  | sed -e 's/^"executable":"//' -e 's/"$//' -e 's#\\\\#/#g')"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
makensis="$(command -v makensis || echo "$LOCALAPPDATA/tauri/NSIS/makensis.exe")"
out="$(dirname "$exe")/FluentCal_${version}_x64${suffix}-setup.exe"
"$makensis" -V2 "-DVERSION=$version" "-DEXE=$(cygpath -w "$exe")" "-DOUT=$(cygpath -w "$out")" "${calendar_args[@]}" "$(cygpath -w app/installer/fluentcal.nsi)"
ls -la "$exe" "$out"
