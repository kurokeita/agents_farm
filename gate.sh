#!/bin/sh
set -eux

cargo fmt --check
pnpm exec biome ci --error-on-warnings .
cargo clippy --all-targets -- -D warnings
pnpm typecheck
cargo test
pnpm test
pnpm build
cargo build --release
pnpm exec playwright test
