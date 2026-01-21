#!/bin/bash
# ROCKNIX launcher script for Rock Player

# Load USB audio driver for microphone support
modprobe snd-usb-audio 2>/dev/null

SCRIPT_DIR="$(dirname "$(realpath "$0")")"
cd "$SCRIPT_DIR/rockplayer"

# Log USB and audio device info for debugging
echo "=== $(date) ===" >> logs.txt
echo "--- USB Devices ---" >> logs.txt
lsusb >> logs.txt 2>&1
echo "--- ALSA Capture Devices ---" >> logs.txt
arecord -l >> logs.txt 2>&1
echo "--- ALSA Playback Devices ---" >> logs.txt
aplay -l >> logs.txt 2>&1
echo "==================" >> logs.txt

./rockplayer >> logs.txt 2>&1

exit 0
