# The Shards hub. Build from the repository root:
#   docker build -f crates/shards-server/Dockerfile -t shards-server .
FROM rust:1.94.1@sha256:652612f07bfbbdfa3af34761c1e435094c00dde4a98036132fca28c7bb2b165c AS build
# The image already has this toolchain; the toolchain file would also fetch rustfmt and clippy.
ENV RUSTUP_TOOLCHAIN=${RUST_VERSION}
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p shards-server

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /src/target/release/shards-server /usr/local/bin/
# A new named volume takes this folder's owner.
RUN install -d -o 10001 -g 10001 /data
USER 10001:10001
EXPOSE 8080
# `/health` waits for the call that holds the vault, and `health` gives up after 5 s. Five failures
# in a row, two and a half minutes, so that one long call does not mark the hub unhealthy.
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --start-interval=2s --retries=5 \
  CMD ["shards-server", "health"]
ENTRYPOINT ["shards-server"]
CMD ["serve"]
