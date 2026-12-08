#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p admin-bff --features dev-login,test-resolver
bin="target/release/admin-bff"
if strings "$bin" | grep -F "UA1_DEV_LOGIN_SENTINEL_9f3a"; then
  echo "UA-N08 release binary contains the dev-login sentinel" >&2
  exit 1
fi
if strings "$bin" | grep -F "UA1_TEST_RESOLVER_SENTINEL_9f3a"; then
  echo "UA-N11 release binary contains the test-resolver sentinel" >&2
  exit 1
fi
if strings "$bin" | grep -F "demo-owner"; then
  echo "UA-N08 release binary contains a demo actor id" >&2
  exit 1
fi
if strings "$bin" | grep -F "/api/dev/login"; then
  echo "release binary contains the /api/dev/login route" >&2
  exit 1
fi
# Behaviour, not just symbols: a release router answers 404 on the dev login routes.
cargo test --release -p admin-bff --features dev-login,test-resolver --test release_routes
set +e
UA_PROFILE=production "$bin"
code=$?
set -e
if [[ "$code" -eq 0 ]]; then
  echo "UA-N08 production profile started" >&2
  exit 1
fi
echo "release symbol gate ok (exit $code)"
cargo build --release -p admin-media-sanitizer --no-default-features --bin admin-media-sanitizer
sanitizer="target/release/admin-media-sanitizer"
if strings "$sanitizer" | grep -F "UA2_PROBE_SENTINEL_9f3a"; then
  echo "UA2-N05 release sanitizer contains the probe sentinel" >&2
  exit 1
fi
if cargo tree -p admin-media-sanitizer --no-default-features | grep -E 'hyper|sqlx|tokio|reqwest'; then
  echo "UA2 sanitizer release tree contains a network or database crate" >&2
  exit 1
fi
echo "sanitizer release gate ok"
