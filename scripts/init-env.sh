#!/usr/bin/env bash
# Fills OPS_TOKEN (and OPS_ADMIN_TOKEN when you pass --admin) in .env with random values. Existing values are kept.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f .env ] || cp .env.example .env
admin=0; [ "${1:-}" = "--admin" ] && admin=1
fill() {
  local key="$1" current
  current="$(sed -n "s/^${key}=//p" .env | tail -n 1)"
  if [ -n "$current" ]; then echo "$key already set, kept."; return; fi
  local value; value="$(LC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 40)"
  if grep -q "^${key}=" .env; then sed -i.bak "s|^${key}=.*|${key}=${value}|" .env && rm -f .env.bak; else echo "${key}=${value}" >> .env; fi
  echo "$key written to .env."
}
fill OPS_TOKEN
[ "$admin" = 1 ] && fill OPS_ADMIN_TOKEN
chmod 600 .env
echo "Open .env in your editor to read the tokens; they are not printed here."
