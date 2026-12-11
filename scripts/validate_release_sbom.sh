#!/usr/bin/env bash
set -euo pipefail
tool=$(mktemp -d)
trap 'rm -rf "$tool"' EXIT
curl --fail --location --silent --show-error \
    https://github.com/CycloneDX/cyclonedx-cli/releases/download/v0.33.1/cyclonedx-linux-x64 -o "$tool/cyclonedx"
echo "bfc8b2538da86fe239bc53658bbb63c1c8c510a293c1e6891aa5bea5d3c58746  $tool/cyclonedx" | sha256sum -c -
chmod +x "$tool/cyclonedx"
"$tool/cyclonedx" validate --input-version v1_6 --input-format json --input-file "$1" --fail-on-errors
# A schema-valid expression is still a string until checked against the SPDX vocabulary.
wheel=$tool/packaging.whl
curl --fail --location --silent --show-error \
    https://files.pythonhosted.org/packages/20/12/38679034af332785aac8774540895e234f4d07f7545804097de4b666afd8/packaging-25.0-py3-none-any.whl -o "$wheel"
echo "29572ef2b1f17581046b3a2227d5c611fb25ec70ca1ba8554b24b0e69331a484  $wheel" | sha256sum -c -
python3 -I - "$wheel" "$1" <<'PY'
import json
import sys
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from packaging.licenses import canonicalize_license_expression

bom = json.loads(Path(sys.argv[2]).read_bytes())
expressions = {item["expression"] for component in [bom["metadata"]["component"], *bom["components"]]
               for item in component.get("licenses", [])}
for expression in sorted(expressions):
    canonicalize_license_expression(expression)
print(f"Validated {len(expressions)} distinct SPDX license expressions")
PY
