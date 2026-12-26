# The tools that build the packages for Linux.
FROM goreleaser/nfpm:v2.49.2 AS nfpm

FROM rust:1.100.1-slim-trixie
RUN apt-get update \
  && apt-get install -y --no-install-recommends cmake make python3-pip \
  && rm -rf /var/lib/apt/lists/*
# Zig is the linker: one computer builds for all of them, and for an old enough glibc.
RUN pip install --break-system-packages --no-cache-dir ziglang==0.17.1 \
  && cargo install --locked cargo-zigbuild@0.25.1 \
  && cargo install --locked cargo-about@0.9.3 --features cli \
  && rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu \
  && rm -rf /usr/local/cargo/registry
COPY --from=nfpm /usr/bin/nfpm /usr/bin/nfpm
