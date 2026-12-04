#!/usr/bin/env bash
# Installs the system packages needed to build and run PremiereAI on
# Debian / Ubuntu (GPUI: X11 + Wayland + Vulkan; engine: FFmpeg).
set -euo pipefail
SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo"
$SUDO apt-get update
DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y \
  build-essential pkg-config clang \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev libx11-xcb-dev \
  libvulkan-dev mesa-vulkan-drivers libfontconfig-dev libasound2-dev libssl-dev libzstd-dev \
  ffmpeg xvfb imagemagick xdotool
