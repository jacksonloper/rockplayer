#!/bin/bash

# Build script for Rock Player (cross-compile for ARM64)

set -e

TARGET="aarch64-unknown-linux-gnu"
BINARY_NAME="rockplayer"

echo "=== Building Rock Player ==="

# Ensure the Rust target is installed
rustup target add $TARGET 2>/dev/null || true

# Check for native cross-compiler
if command -v aarch64-linux-gnu-gcc &> /dev/null; then
    echo "Using native aarch64 cross-compiler"
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    cargo build --release --target $TARGET
elif command -v cross &> /dev/null; then
    echo "Using 'cross' tool"
    cross build --release --target $TARGET
else
    echo "No cross-compilation toolchain found!"
    echo ""
    echo "Install native cross-compiler (macOS):"
    echo "  brew tap messense/macos-cross-toolchains"
    echo "  brew install aarch64-unknown-linux-gnu"
    echo ""
    echo "Or install 'cross' (requires Docker):"
    echo "  cargo install cross --git https://github.com/cross-rs/cross"
    exit 1
fi

echo ""
echo "Build complete!"
ls -lh "target/$TARGET/release/$BINARY_NAME"
