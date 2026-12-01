#!/usr/bin/env bash
set -euo pipefail

PORT="${PORT:-${RUST_MEDIA_PORT:-8088}}"
echo "Starting Kiwi Music API (Rust + C++ RE) on 0.0.0.0:${PORT}..."
exec rust-streamer serve --port "${PORT}"
