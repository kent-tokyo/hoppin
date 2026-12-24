#!/usr/bin/env bash
set -euo pipefail
image=${1:?image name required}
fixture=${2:?CP932 CSV fixture required}
container=""
token=smoke-test-token-0123456789
tmpdir=$(mktemp -d)
cleanup() {
  if [[ -n "$container" ]]; then docker rm -f "$container" >/dev/null 2>&1 || true; fi
  rm -rf "$tmpdir"
}
trap cleanup EXIT

# Confirm the configured identity and execute real commands without a network.
[[ "$(docker run --rm --entrypoint id "$image" -u)" == 65532 ]]
docker run --rm --network none --read-only --tmpfs /tmp:rw,nosuid,size=64m,mode=1777 "$image" --version | grep -q '^hoppin '
docker run --rm --network none --read-only --tmpfs /tmp:rw,nosuid,size=64m,mode=1777 \
  -v "$(dirname "$fixture"):/data:ro" "$image" inspect --encoding cp932 "/data/$(basename "$fixture")" | grep -qi cp932

# Exercise the actual embedded web UI and health endpoint on loopback only.
container=$(docker run -d --read-only --tmpfs /tmp:rw,nosuid,size=64m,mode=1777 -p 127.0.0.1:14580:4580 \
  -e HOPPIN_SERVE_TOKEN="$token" \
  "$image" serve --host 0.0.0.0 --no-history --no-keychain)
ready=0
for _ in $(seq 1 30); do
  if curl -fsS http://127.0.0.1:14580/api/health > "$tmpdir/health.json"; then ready=1; break; fi
  sleep 1
done
if [[ "$ready" != 1 ]]; then docker logs "$container"; exit 1; fi
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["name"] == "hoppin" and d["ui"] is True, d' "$tmpdir/health.json"
curl -fsS http://127.0.0.1:14580/ | grep -qi '<!doctype html>'
# Listening beyond loopback, the data behind the page asks for the token.
[[ "$(curl -sS -o /dev/null -w '%{http_code}' http://127.0.0.1:14580/metrics)" == 401 ]]
curl -fsS -o /dev/null -H "Authorization: Bearer $token" http://127.0.0.1:14580/metrics
