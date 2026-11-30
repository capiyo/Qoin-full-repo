FROM rust:1.85-bookworm AS builder
WORKDIR /app
COPY Cargo.toml ./
COPY backend/rust-axum ./backend/rust-axum
COPY backend/rust-axum-api ./backend/rust-axum-api
RUN cargo build --release -p qoin-axum-api

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/qoin-axum-api /usr/local/bin/qoin-axum-api
ENV PORT=10000
EXPOSE 10000
CMD ["qoin-axum-api"]
