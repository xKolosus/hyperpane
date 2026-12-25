#!/usr/bin/env bash
# The six demo apps of examples/phone, for a phone (aarch64, the default) or an emulator (x86_64).
exec bash "$(dirname "$0")/build.sh" "${1:-aarch64}" phone_demos \
    "tasks:Tasks demo:2F7D5B" "chat:Chat demo:2F5BD3" "weather:Weather demo:B4631A" \
    "calculator:Calculator demo:5A4FB5" "contacts:Contacts demo:9A3B5E" "settings:Settings demo:4E5865"
