#!/bin/sh
# From the repository root: check the example with a made-up token. Nothing is sent to Sentry.
set -eu
umask 077
work=$(mktemp -d /tmp/sentry.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
work=$(cd "$work" && pwd -P)
cp sentry-provider.wasm "$work/"
for file in broker.yaml secret-map.yaml policies.cedar; do
    sed "s|/run/dekopon|$work|g" "examples/triage/$file" >"$work/$file"
done
mkdir "$work/credentials"
openssl rand -hex 32 >"$work/credentials/sentry-token"
dekopon-brokerd check --materialized "$work/broker.yaml"
