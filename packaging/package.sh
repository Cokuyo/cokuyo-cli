#!/bin/sh
# Builds everything that a version delivers, on a Mac with Docker:
#
#   packaging/package.sh <folder> [<key of the rpm packages, for GnuPG>]
#
# It uploads nothing. The folder ends with the packages for Linux, an archive for each
# computer and the formula of Homebrew.
set -eu
[ $# -ge 1 ] || { sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
key=${2:+$(cd "$(dirname "$2")" && pwd)/$(basename "$2")}
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
MTIME=$(git show --no-patch --format=%cI HEAD)
export VERSION
target=${CARGO_TARGET_DIR:-target}
work=$(pwd)/target/packages
rm -rf "$work"
mkdir -p "$work"

image=cokuyo-cli-tools
docker buildx build --load --quiet --tag "$image" packaging
# Until `cokuyo` is on crates.io, it is in the folder next to this one.
sdk=$(cd ../cokuyo-rust 2>/dev/null && pwd || true)
docker run --rm --workdir /source \
  --volume "$PWD:/source:ro" --volume "$work:/work" --volume "$out:/out" \
  ${sdk:+--volume "$sdk:/cokuyo-rust:ro"} \
  ${key:+--volume "$key:/signing-key:ro" --env SIGNING_KEY=/signing-key} \
  --volume cokuyo-packages-cli-target:/target \
  --volume cokuyo-packages-cargo:/usr/local/cargo/registry \
  --env VERSION --env MTIME="$MTIME" \
  "$image" sh packaging/linux.sh

# The program would have the folders of whoever makes the package, with their name.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home"
for computer in amd64:x86_64 arm64:aarch64; do
  mkdir -p "$work/macos-${computer%:*}"
  rustup target add "${computer#*:}-apple-darwin"
  MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --release --locked --target "${computer#*:}-apple-darwin"
  cp "$target/${computer#*:}-apple-darwin/release/cokuyo" "$work/macos-${computer%:*}/"
done

for computer in linux-amd64 linux-arm64 macos-amd64 macos-arm64; do
  cp LICENSE README.md "$work/third-party-licenses.txt" "$work/$computer/"
  # A Mac adds its own files, and that name again.
  COPYFILE_DISABLE=1 tar --no-xattrs --uid 0 --gid 0 --uname root --gname root \
    -czf "$out/cokuyo-cli-$VERSION-$computer.tar.gz" -C "$work/$computer" .
done
sh packaging/homebrew.sh "$out" > "$out/cokuyo.rb"
echo "The version $VERSION is in $out"
