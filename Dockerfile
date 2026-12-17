# Stage 1: Static Next.js Explorer UI (output: 'export')
FROM node:20-bookworm-slim AS web-builder
WORKDIR /app/web

COPY web/package.json web/package-lock.json ./
RUN npm ci

COPY web/ ./
ENV NEXT_PUBLIC_API_BASE=""
RUN npm run build

# Stage 2: Rust release binary (Debian 12 glibc matching distroless cc-debian12 and protoc-bin-vendored)
FROM rust:1-bookworm AS rust-builder
WORKDIR /app

ENV CARGO_BUILD_JOBS=2
ENV CARGO_INCREMENTAL=0

COPY Cargo.toml Cargo.lock build.rs ./
COPY proto ./proto
COPY migrations ./migrations
COPY fixtures ./fixtures
COPY benches ./benches
COPY src ./src

RUN cargo build --release --locked --bin veriledger

# Stage 3: Minimal non-root distroless runtime
FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /app

COPY --from=rust-builder /app/target/release/veriledger /app/veriledger
COPY --from=rust-builder /app/migrations /app/migrations
COPY --from=rust-builder /app/fixtures /app/fixtures
COPY --from=web-builder /app/web/out /app/static

USER nonroot

ENV STATIC_DIR=/app/static
ENV HTTP_ADDR=0.0.0.0:8081
ENV GRPC_ADDR=0.0.0.0:50051
ENV RUST_LOG=info

EXPOSE 8081 50051

ENTRYPOINT ["/app/veriledger"]
