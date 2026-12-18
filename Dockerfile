# Root Dockerfile for Kiwi Music API (Rust + C++ RE, Zero Python)
FROM rust:bookworm AS rust-builder
WORKDIR /usr/src/rust-streamer
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY backend/rust-streamer/Cargo.toml backend/rust-streamer/Cargo.lock ./
COPY backend/rust-streamer/src ./src
# Keep the MongoDB driver build within the deployment builder's memory budget.
RUN cargo build --config 'profile.release.package.mongodb.opt-level=1' --release --locked -j 2 --bin rust-streamer

FROM debian:bookworm-slim AS cpp-builder
RUN apt-get update && apt-get install -y --no-install-recommends g++ cmake make && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY backend/cpp-re/ ./cpp-re/
RUN cmake -S cpp-re -B cpp-re/build -DCMAKE_BUILD_TYPE=Release && cmake --build cpp-re/build

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ffmpeg ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*
WORKDIR /app

COPY --from=rust-builder /usr/src/rust-streamer/target/release/rust-streamer /usr/local/bin/rust-streamer
COPY --from=cpp-builder /build/cpp-re/build/libkiwi_re.so /usr/local/lib/libkiwi_re.so
COPY --from=cpp-builder /build/cpp-re/build/kiwi_re_cli /usr/local/bin/kiwi_re_cli
RUN chmod +x /usr/local/bin/rust-streamer && ldconfig

COPY backend/start.sh ./start.sh
RUN chmod +x start.sh

ENV RUST_MEDIA_PORT=8088
EXPOSE 8088

CMD ["./start.sh"]
