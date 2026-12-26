#!/bin/sh
# Inside the image of the tools: builds for Linux and leaves the packages in /out, with
# VERSION, MTIME and SIGNING_KEY.
set -eu
export CARGO_TARGET_DIR=/target
RUSTUP_TOOLCHAIN=$(rustup default | cut -d ' ' -f 1)
SOURCE_DATE_EPOCH=$(date --date "$MTIME" +%s)
export RUSTUP_TOOLCHAIN SOURCE_DATE_EPOCH

python3 packaging/about.py > /tmp/about.toml
cargo about generate --locked --fail --config /tmp/about.toml \
  --output-file /work/third-party-licenses.txt packaging/notices.hbs

for computer in amd64:x86_64 arm64:aarch64; do
  ARCH=${computer%:*}
  target=${computer#*:}-unknown-linux-gnu
  cargo zigbuild --release --locked --target "$target.2.28"
  cp "/target/$target/release/cokuyo" /tmp/cokuyo
  export ARCH
  for format in deb rpm; do
    nfpm package --config packaging/nfpm.yaml --packager "$format" --target /out/
  done
  mkdir -p "/work/linux-$ARCH"
  cp /tmp/cokuyo "/work/linux-$ARCH/"
done
