#!/bin/sh
# Builds the video helper where Tauri bundles it (Contents/MacOS/fono-video).
set -e
cd "$(dirname "$0")"
mkdir -p ../src-tauri/binaries
swiftc -O -swift-version 5 -target arm64-apple-macos14.2 main.swift -o ../src-tauri/binaries/fono-video-aarch64-apple-darwin
