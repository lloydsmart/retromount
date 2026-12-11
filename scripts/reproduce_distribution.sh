#!/usr/bin/env bash
# Run from the checkout. Extra arguments are explicit source snapshot options.
set -euo pipefail
work=$(realpath -m "${1:?specify a fresh results directory}")
shift
mkdir -p "$(dirname "$work")"
mkdir "$work"
RUSTUP_TOOLCHAIN=$(cat scripts/release-builder/rust-version)
export RUSTUP_TOOLCHAIN
sysroot=$(rustup run "$RUSTUP_TOOLCHAIN" rustc --print sysroot)
export RUSTC="$sysroot/bin/rustc"
test "$("$RUSTC" -vV | awk '/^release:/ {print $2}')" = "$RUSTUP_TOOLCHAIN"
test -f "$sysroot/lib/rustlib/src/rust/library/Cargo.lock"
test -f "$sysroot/share/doc/rust/COPYRIGHT-library.html"
test "$("$sysroot/bin/rustc" -vV | awk '/^commit-hash:/ {print $2}')" = 20ddd01716a87c0fcf06ae4752d85a4abc15bcdf
packages=$(realpath -m "${RETROMOUNT_UBUNTU_PACKAGES:-$work/ubuntu-packages}")
python3 -B scripts/release-builder/inputs.py "$packages"
# The containerd image store can give BuildKit's iidfile a different ID
# from docker image inspect. Resolve the runnable image after assembly.
build_tag="retromount-release-builder:$(printf '%s' "$work" | sha256sum | cut -c1-32)"
docker build --no-cache --provenance=false --build-context "ubuntu-packages=$packages" \
    --tag "$build_tag" scripts/release-builder
image=$(docker image inspect --format '{{.Id}}' "$build_tag")
printf '%s\n' "$image" >"$work/builder.id"
docker run --rm --network none "$image" dpkg-query -W >"$work/packages.tsv"
echo "Local Ubuntu builder $image"
docker run --rm --network none --mount "type=bind,src=$sysroot,dst=/toolchain,readonly" "$image" bash -ec '
    /toolchain/bin/rustc -vV
    /toolchain/bin/cargo -Vv
    /toolchain/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld -flavor gnu --version
    gcc --version
    ar --version
    python3 --version
    dpkg-deb --version
    sha256sum /usr/local/share/retromount/packages.tsv
'
for run in first second-independent; do
    python3 -B scripts/package_linux.py "$work/$run/source" --source-only --archive-builder "$image" "$@"
    if [[ $run != first ]]; then
        diff -qr "$work/first/source" "$work/$run/source"
    fi
    docker run --rm --network none --user "$(id -u):$(id -g)" \
        --env RETROMOUNT_BUILD_RECORD=/results/build-record.json --env GITHUB_SHA --env GITHUB_ACTIONS --env "TMPDIR=/tmp/$run" \
        --mount "type=bind,src=$sysroot,dst=/toolchain,readonly" \
        --mount "type=bind,src=$work/$run,dst=/results" \
        "$image" bash -ec '
            export PATH=/toolchain/bin:/usr/bin:/bin HOME="$TMPDIR"
            mkdir -p "$TMPDIR/driver"
            archive=(/results/source/*.tar.gz)
            tar -xzf "${archive[0]}" -C "$TMPDIR/driver"
            cd "$TMPDIR"/driver/*/workspace
            python3 -B scripts/package_linux.py /results/dist --rebuild "${archive[0]}"
            cd /results/dist
            sha256sum -c SHA256SUMS
        '
done
python3 -B scripts/compare_distributions.py "$work/first/dist" "$work/second-independent/dist" |
    tee "$work/comparison.json"
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
python3 -B scripts/release_integrity.py record "$work" "$version" "$sysroot" "$image" "$work/packages.tsv"
