# Multi-stage Dockerfile for Kiwi Music API (Rust + C++ RE, Zero Python)
FROM rust:1.83-slim-bookworm AS rust-builder
WORKDIR /build
COPY rust-streamer/ ./rust-streamer/
WORKDIR /build/rust-streamer
RUN cargo build --release

FROM debian:bookworm-slim AS cpp-builder
RUN apt-get update && apt-get install -y --no-install-recommends g++ cmake make && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY cpp-re/ ./cpp-re/
RUN cmake -S cpp-re -B cpp-re/build -DCMAKE_BUILD_TYPE=Release && cmake --build cpp-re/build

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*
WORKDIR /app

COPY --from=rust-builder /build/rust-streamer/target/release/rust-streamer /usr/local/bin/rust-streamer
COPY --from=cpp-builder /build/cpp-re/build/libkiwi_re.so /usr/local/lib/libkiwi_re.so
COPY --from=cpp-builder /build/cpp-re/build/kiwi_re_cli /usr/local/bin/kiwi_re_cli
RUN ldconfig

ENV RUST_MEDIA_PORT=8088
EXPOSE 8088

CMD ["rust-streamer", "serve", "--port", "8088"]
