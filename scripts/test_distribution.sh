#!/usr/bin/env bash
# Run inside a fresh Ubuntu 24.04 container with /dist and the Python gate mounted read-only.
set -euo pipefail

cd /dist
sha256sum -c SHA256SUMS
# The minimal OCI image suppresses /usr/share/doc by default. Request this package's
# full documentation as on an ordinary installation, leaving other exclusions intact.
echo 'path-include=/usr/share/doc/retromount/*' >/etc/dpkg/dpkg.cfg.d/zz-retromount-doc
apt-get update -qq
apt-get install -qy --no-install-recommends python3 binutils xz-utils
work=$(mktemp -d)
chmod 755 "$work"
cd "$work"
mkdir unpack
tar -xJf /dist/*.tar.xz -C unpack
mv unpack/retromount-* 'moved prefix'
rmdir unpack
source_archives=(/dist/retromount-*-source.tar.gz)
args=(--source-archive "${source_archives[0]}")
if [[ -n ${GITHUB_SHA:-} ]]; then
    args+=(--expected-commit "$GITHUB_SHA")
fi
runuser -u nobody -- python3 -I /verify_distribution.py "$work/moved prefix" "${args[@]}"

apt-get install -qy --no-install-recommends /dist/*.deb
dpkg-query -W -f='Installed ${Package} ${Version} ${Architecture}\n' retromount
dpkg --verify retromount | tee dpkg-verify.txt
test ! -s dpkg-verify.txt
runuser -u nobody -- python3 -I /verify_distribution.py /usr "${args[@]}"
