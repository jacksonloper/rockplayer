#!/bin/bash

# Build and deploy script for Rock Player
# Target: Powkiddy RK3326 (ARM handheld) running ROCKNIX

set -e

# Configuration
REMOTE_HOST="10.1.1.2"
REMOTE_USER="root"
REMOTE_PASS="rocknix"
REMOTE_DIR="/storage/roms/ports/rockplayer"
TARGET="aarch64-unknown-linux-gnu"
BINARY_NAME="rockplayer"

echo "=== Rock Player Build & Deploy ==="
echo ""

# Check if we should only build
BUILD_ONLY=false
if [ "$1" == "--build-only" ]; then
    BUILD_ONLY=true
fi

# Ensure the Rust target is installed
echo "Checking Rust target..."
rustup target add $TARGET 2>/dev/null || true

# Determine build method
BUILD_METHOD=""

# Check for native cross-compiler
if command -v aarch64-linux-gnu-gcc &> /dev/null; then
    echo "Found native aarch64 cross-compiler"
    BUILD_METHOD="native"
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
elif command -v cross &> /dev/null; then
    echo "Found 'cross' tool"
    BUILD_METHOD="cross"
else
    echo "No cross-compilation toolchain found!"
    echo ""
    echo "Options:"
    echo "1. Install native cross-compiler (macOS):"
    echo "   brew tap messense/macos-cross-toolchains"
    echo "   brew install aarch64-unknown-linux-gnu"
    echo ""
    echo "2. Install 'cross' (requires Docker):"
    echo "   cargo install cross --git https://github.com/cross-rs/cross"
    echo ""
    exit 1
fi

# Build
echo ""
echo "Building for $TARGET..."
if [ "$BUILD_METHOD" == "native" ]; then
    cargo build --release --target $TARGET
else
    cross build --release --target $TARGET
fi

BINARY_PATH="target/$TARGET/release/$BINARY_NAME"

if [ ! -f "$BINARY_PATH" ]; then
    echo "Build failed - binary not found at $BINARY_PATH"
    exit 1
fi

echo "Build successful!"
ls -lh "$BINARY_PATH"

if [ "$BUILD_ONLY" == true ]; then
    echo ""
    echo "Build-only mode - skipping deployment"
    exit 0
fi

# Deploy
echo ""
echo "=== Deploying to $REMOTE_HOST ==="

# Function to run SSH/SCP commands
run_ssh() {
    if command -v sshpass &> /dev/null; then
        sshpass -p "$REMOTE_PASS" ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$REMOTE_USER@$REMOTE_HOST" "$@"
    else
        ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$REMOTE_USER@$REMOTE_HOST" "$@"
    fi
}

run_scp() {
    if command -v sshpass &> /dev/null; then
        sshpass -p "$REMOTE_PASS" scp -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$@"
    else
        scp -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$@"
    fi
}

run_rsync() {
    if command -v sshpass &> /dev/null; then
        sshpass -p "$REMOTE_PASS" rsync -avz -e "ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null" "$@"
    else
        rsync -avz -e "ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null" "$@"
    fi
}

# Create remote directory
echo "Creating remote directory..."
run_ssh "mkdir -p $REMOTE_DIR/recordings"

# Copy binary
echo "Copying binary..."
run_scp "$BINARY_PATH" "$REMOTE_USER@$REMOTE_HOST:$REMOTE_DIR/$BINARY_NAME"

# Copy launcher script
echo "Copying launcher script..."
run_scp "RockPlayer.sh" "$REMOTE_USER@$REMOTE_HOST:/storage/roms/ports/RockPlayer.sh"

# Set permissions
echo "Setting permissions..."
run_ssh "chmod +x $REMOTE_DIR/$BINARY_NAME /storage/roms/ports/RockPlayer.sh"

echo ""
echo "=== Deployment Complete ==="
echo "Location: $REMOTE_DIR"
echo "Launcher: /storage/roms/ports/RockPlayer.sh"
echo "Logs: $REMOTE_DIR/logs.txt"
echo ""
echo "Controls:"
echo "  A      - Start/Stop Recording"
echo "  B      - Play Recording"
echo "  X      - Stop/Cancel"
echo "  L/R    - Change Slot"
echo "  START  - Quit"
