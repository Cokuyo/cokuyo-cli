"""Writes the settings of cargo-about with the licenses that deny.toml accepts."""

import json
import tomllib

with open("deny.toml", "rb") as file:
    licenses = tomllib.load(file)["licenses"]

lines = [
    f"accepted = {json.dumps(licenses['allow'])}",
    'targets = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu",'
    ' "x86_64-apple-darwin", "aarch64-apple-darwin"]',
    "ignore-build-dependencies = true",
    "ignore-dev-dependencies = true",
]
for exception in licenses.get("exceptions", []):
    lines += [f"[{exception['crate']}]", f"accepted = {json.dumps(exception['allow'])}"]
print("\n".join(lines))
