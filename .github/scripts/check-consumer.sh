#!/usr/bin/env bash
# A new application has its own resolver and no lockfile. Compile the README
# as a user would, including a second build with the optional media stack.
set -eu
root=$(pwd)
app=$(mktemp -d)
trap 'rm -r "$app"' EXIT
cargo init --quiet --bin --name counter --vcs none "$app"
printf 'stipple = { path = "%s" }\n' "$root" >> "$app/Cargo.toml"
awk '/^```rust$/ { code = 1; next } code && /^```$/ { exit } code' README.md > "$app/src/main.rs"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
cargo check --manifest-path "$app/Cargo.toml"
cargo check --manifest-path "$app/Cargo.toml" --features stipple/audio,stipple/video,stipple/ass,stipple/h264,stipple/hevc,stipple/av1,stipple/vp9
