# Stage 1: Static Next.js Explorer UI (output: 'export')
FROM node:20-bookworm-slim AS web-builder
WORKDIR /app/web

COPY web/package.json web/package-lock.json ./
RUN npm ci

COPY web/ ./
ENV NEXT_PUBLIC_API_BASE=""
RUN npm run build

# Stage 2: Static musl Rust release binary (Debian 12 glibc host runs protoc-bin-vendored natively)
FROM rust:1-bookworm AS rust-builder
WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends musl-tools \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-unknown-linux-musl

ENV CARGO_BUILD_JOBS=2
ENV CARGO_INCREMENTAL=0

COPY Cargo.toml Cargo.lock build.rs ./
COPY crates ./crates
COPY proto ./proto
COPY migrations ./migrations
COPY fixtures ./fixtures
COPY benches ./benches
COPY src ./src

RUN CC_x86_64_unknown_linux_musl=musl-gcc \
    cargo build --release --locked --target x86_64-unknown-linux-musl --bin veriledger \
    && strip /app/target/x86_64-unknown-linux-musl/release/veriledger

# Stage 3: Minimal non-root static distroless runtime (zero libc6 / zero shell / <25 MB)
# Binary is installed at /veriledger so downstream consolidated builds can cleanly:
#   COPY --from=ghcr.io/jpili/veriledger:latest /veriledger /veriledger
FROM gcr.io/distroless/static:nonroot
WORKDIR /app

COPY --from=rust-builder /app/target/x86_64-unknown-linux-musl/release/veriledger /veriledger
COPY --from=web-builder /app/web/out /app/static

USER nonroot

ENV STATIC_DIR=/app/static
ENV HTTP_ADDR=0.0.0.0:8081
ENV GRPC_ADDR=0.0.0.0:50051
ENV RUST_LOG=info

EXPOSE 8081 50051

ENTRYPOINT ["/veriledger"]
