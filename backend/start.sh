#!/usr/bin/env bash
set -euo pipefail

PORT="${RUST_MEDIA_PORT:-8088}"
echo "Starting Kiwi Music API (Rust + C++ RE) on port ${PORT}..."
exec rust-streamer serve --port "${PORT}"
