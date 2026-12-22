FROM rust:1.85-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --release -p killa-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/killa-server /usr/local/bin/killa-server
VOLUME ["/data"]
EXPOSE 7777/udp
ENTRYPOINT ["killa-server", "--bind", "0.0.0.0:7777", "--data-dir", "/data"]
