#!/bin/sh
set -eux

cargo fmt --check
npx biome ci --error-on-warnings .
cargo clippy --all-targets -- -D warnings
npm run typecheck
cargo test
npm test
npm run build
cargo build --release
npx playwright test
