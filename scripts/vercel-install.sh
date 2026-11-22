#!/usr/bin/env bash
# Vercel install script — runs before the Rust build.
# Installs system deps (cmake, clang) and clones the cfsolve backend.
set -euo pipefail

echo "=== Installing system dependencies ==="
# Amazon Linux 2023 (Vercel's build image)
if command -v dnf &>/dev/null; then
  dnf install -y cmake clang clang-devel llvm-devel 2>/dev/null || true
fi

echo "=== Setting LIBCLANG_PATH ==="
export LIBCLANG_PATH="$(llvm-config --libdir 2>/dev/null || echo /usr/lib64)"
echo "LIBCLANG_PATH=$LIBCLANG_PATH"

echo "=== Cloning cfsolve backend ==="
if [ ! -d ../cfsolve ]; then
  git clone --depth 1 https://github.com/chris124567/cfsolve.git ../cfsolve
  # Apply patches
  cd ../cfsolve
  git apply $VERCEL_BUILD_WORKSPACE/patches/cfsolve-deobfuscate-export.patch || true
  cd $VERCEL_BUILD_WORKSPACE
fi

echo "=== Install complete ==="
