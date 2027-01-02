#!/bin/bash
# Make the release signing key: the private half goes to GitHub's secrets, the public half into the app.
set -euo pipefail
cd "$(dirname "$0")/.."
key=$PWD/miniagent-signing.pem
[[ ! -e $key ]] || { echo "$key already exists." >&2; exit 1; }
[[ ! -s assets/update.pub ]] || { echo "A key is already set in assets/update.pub." >&2; exit 1; }
umask 077
openssl genpkey -algorithm ed25519 -out "$key"
gh secret set UPDATE_SIGNING_KEY --repo asidius/MiniAgent <"$key"
openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n' >assets/update.pub
echo "Done. Commit assets/update.pub. Back up $key offline, then delete it."
