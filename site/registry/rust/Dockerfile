FROM rust:1-slim AS build
ARG BIN=server
WORKDIR /src
COPY . .
RUN cargo build --release --bin "$BIN" && cp "target/release/$BIN" /server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /server /app/server
EXPOSE 8080
ENTRYPOINT ["/app/server"]
