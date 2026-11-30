FROM rust:1.85-bookworm AS builder
WORKDIR /app
COPY Cargo.toml ./
COPY backend/rust-axum ./backend/rust-axum
COPY backend/rust-axum-api ./backend/rust-axum-api
RUN cargo build --release -p qoin-flow-engine

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/qoin-flow-engine /usr/local/bin/qoin-flow-engine
ENV QOIN_AXUM_ADDR=0.0.0.0:8081
EXPOSE 8081
CMD ["qoin-flow-engine"]
