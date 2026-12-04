# Build the Future API from the repository workspace root.
FROM rust:1-bookworm AS builder
WORKDIR /app
COPY . .
RUN cargo build --release --manifest-path backend/axum/Cargo.toml --bin future-api

# Runtime image: Rustls handles outbound HTTPS; CA certificates are needed for Google JWKS.
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/target/release/future-api /usr/local/bin/future-api
COPY --from=builder /app/backend/axum/config/providers.json /app/config/providers.json
ENV FUTURE_HOST=0.0.0.0
EXPOSE 10000
CMD ["future-api"]
