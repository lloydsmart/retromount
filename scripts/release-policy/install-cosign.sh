#!/usr/bin/env bash
set -euo pipefail
bin="$RUNNER_TEMP/retromount-tools"
mkdir -p "$bin"
curl -fsSL --retry 3 https://github.com/sigstore/cosign/releases/download/v3.1.6/cosign-linux-amd64 -o "$bin/cosign"
echo "318a99ade4156a0c4113aa983b46c0a0830fa7896a096c63121ee47b610a94c6  $bin/cosign" | sha256sum -c
chmod +x "$bin/cosign"
echo "$bin" >>"$GITHUB_PATH"
