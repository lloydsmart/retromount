#!/usr/bin/env bash
# Called from the checked-out protected policy with the complete set in dist/.
set -euo pipefail
version=${1:?release version}
commit=${2:?authorised commit}
python3 -B scripts/release_integrity.py validate dist "$version" "$commit" --authenticated
cd dist
repo=lloydsmart/retromount
workflow="$repo/.github/workflows/release.yml"
ref="refs/tags/v$version"
issuer=https://token.actions.githubusercontent.com
identity="https://github.com/$workflow@$ref"
cosign verify-blob --bundle SHA256SUMS.sigstore.json --certificate-identity "$identity" \
    --certificate-oidc-issuer "$issuer" SHA256SUMS
policy=(--repo "$repo" --source-ref "$ref" --source-digest "$commit"
    --cert-identity "$identity" --cert-oidc-issuer "$issuer" --deny-self-hosted-runners)
mapfile -t names < <(jq -r '.artifacts_sha256 | keys[]' build-evidence.json)
for name in "${names[@]}" build-evidence.json; do
    gh attestation verify "$name" "${policy[@]}" --bundle provenance.sigstore.json --predicate-type https://slsa.dev/provenance/v1
done
for name in ./*.deb ./*.tar.xz; do
    gh attestation verify "$name" "${policy[@]}" --bundle sbom-attestation.sigstore.json \
        --predicate-type https://cyclonedx.org/bom --format json |
        jq -e --slurpfile bom "./retromount-$version-sbom.cdx.json" \
            'any(.[]; .verificationResult.statement.predicate == $bom[0])'
done
