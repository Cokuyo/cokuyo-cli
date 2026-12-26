#!/bin/sh
# Writes the formula of Homebrew for the archives of a folder: homebrew.sh <folder>
set -eu
releases="https://github.com/Cokuyo/cokuyo-cli/releases/download/v$VERSION"
archive() {
  file="cokuyo-cli-$VERSION-$1.tar.gz"
  printf '      url "%s"\n      sha256 "%s"\n' "$releases/$file" \
    "$(shasum -a 256 "$2/$file" | cut -d ' ' -f 1)"
}
cat <<EOF
class Cokuyo < Formula
  desc "Command of the Cokuyo SCADA platform"
  homepage "https://github.com/Cokuyo/cokuyo-cli"
  version "$VERSION"
  license "MIT"

  on_macos do
    on_arm do
$(archive macos-arm64 "$1")
    end
    on_intel do
$(archive macos-amd64 "$1")
    end
  end
  on_linux do
    on_arm do
$(archive linux-arm64 "$1")
    end
    on_intel do
$(archive linux-amd64 "$1")
    end
  end

  def install
    bin.install "cokuyo"
    doc.install "README.md", "third-party-licenses.txt"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/cokuyo --version")
  end
end
EOF
