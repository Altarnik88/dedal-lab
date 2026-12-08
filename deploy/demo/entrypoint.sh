#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Starts the demo storefront adapter, the admin BFF and nginx in one network namespace.
set -euo pipefail
: "${DATABASE_URL:?DATABASE_URL is required}"
cd /app
run_dir=/tmp/ua-demo
mkdir -p "$run_dir"

wait_line() { # file prefix pid
  for _ in $(seq 1 300); do
    if line=$(grep -m1 "$2" "$1" 2>/dev/null); then echo "${line#*"$2"}"; return 0; fi
    if ! kill -0 "$3" 2>/dev/null; then echo "process exited before $2:" >&2; cat "$1" >&2; return 1; fi
    sleep 0.2
  done
  echo "timed out waiting for $2 in $1" >&2; cat "$1" >&2; return 1
}

if [ ! -f "$run_dir/cert.pem" ]; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=localhost" \
    -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
    -keyout "$run_dir/key.pem" -out "$run_dir/cert.pem" 2>/dev/null
fi

FIXTURE_IMAGES_DIR="${FIXTURE_IMAGES_DIR:-/app/fixtures/images}" FIXTURE_FONTS_DIR=/app/fonts FIXTURE_PROTOCOL="${FIXTURE_PROTOCOL:-1.7.0}" ./bin/site-fixture > "$run_dir/site.log" 2>&1 &
site_addr=$(wait_line "$run_dir/site.log" "ua-fixture-listen " $!)
echo "demo storefront on $site_addr"

UA_PROFILE=development UA_DEV_LOGIN=1 UA_DEV_ECHO_CODE="${UA_DEV_ECHO_CODE:-1}" \
UA_DATABASE_URL="${UA_DATABASE_URL:-$DATABASE_URL}" \
UA_SHELL_ORIGIN="${UA_SHELL_ORIGIN:-https://localhost:${UA_HTTPS_PORT:-8443}}" \
UA_OTP_SINK="$run_dir/otp.txt" \
UA_FIXTURE_SOCKET="$site_addr" UA_FIXTURE_AUTHORITY="http://$site_addr" \
UA_SIGNING_KEY_ID=k UA_SIGNING_KEY="$(printf '11%.0s' $(seq 1 32))" \
UA_BIND=127.0.0.1:0 ./bin/admin-bff > "$run_dir/bff.log" 2>&1 &
bff_addr=$(wait_line "$run_dir/bff.log" "ua-bff-listen " $!)
echo "admin BFF on $bff_addr"

sed -e "s|__BFF__|$bff_addr|" -e "s|__SITE__|$site_addr|" -e "s|__HTTPS_PORT__|${UA_HTTPS_PORT:-8443}|" nginx.conf.template > "$run_dir/nginx.conf"
nginx -c "$run_dir/nginx.conf" -g 'daemon off;' &
echo "ua-demo-ready admin=https://localhost:${UA_HTTPS_PORT:-8443} storefront=http://localhost:${UA_STOREFRONT_PORT:-8081} login=demo-owner"
tail -F "$run_dir/site.log" "$run_dir/bff.log" &
wait -n
