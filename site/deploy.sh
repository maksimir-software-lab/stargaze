#!/bin/sh
set -eu

version=$(cargo xtask verify-download)
filename="Stargaze-$version.dmg"
VITE_RELEASE_VERSION="$version" pnpm run build
wrangler r2 object put "stargaze-downloads/$filename" --remote --file "../target/release/$filename" "$@"
wrangler deploy "$@"
