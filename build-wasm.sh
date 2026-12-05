#!/usr/bin/env bash
# Build the browser module into web/pkg.
#
# `ring` (TLS crypto used by iroh) compiles C for wasm32, which needs a clang
# with the WebAssembly target. Apple's clang lacks it; Homebrew's LLVM has it
# (`brew install llvm`). On Linux, a distro clang usually works as-is.
set -euo pipefail
cd "$(dirname "$0")"

if [[ -z "${CC_wasm32_unknown_unknown:-}" ]] && command -v brew >/dev/null; then
  LLVM="$(brew --prefix llvm 2>/dev/null || true)"
  if [[ -x "$LLVM/bin/clang" ]]; then
    export CC_wasm32_unknown_unknown="$LLVM/bin/clang"
    export AR_wasm32_unknown_unknown="$LLVM/bin/llvm-ar"
  fi
fi

wasm-pack build crates/jam-wasm --target web --out-dir ../../web/pkg --no-typescript "${@:---release}"
