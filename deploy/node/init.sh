#!/bin/sh
# Run once as root on the Docker host. Never replace an existing configuration or its secrets.
set -eu
command -v openssl >/dev/null || { echo "Install OpenSSL first." >&2; exit 1; }
umask 077
dir=${1:-/etc/fronde/node}
mkdir -p -- "$(dirname -- "$dir")"
mkdir -- "$dir"
mkdir -- "$dir/config" "$dir/secrets" "$dir/keys"
cp -- "$(dirname -- "$0")/fronde.example.toml" "$dir/config/fronde.toml"
openssl rand -hex 32 > "$dir/secrets/fronde_token"
openssl rand -hex 24 > "$dir/secrets/fronde_password"
chown -R 65532:65532 -- "$dir/config" "$dir/secrets" "$dir/keys"
