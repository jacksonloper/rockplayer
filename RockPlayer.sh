#!/bin/bash
# ROCKNIX launcher script for Rock Player

SCRIPT_DIR="$(dirname "$(realpath "$0")")"
cd "$SCRIPT_DIR/rockplayer"

./rockplayer >> logs.txt 2>&1

exit 0
