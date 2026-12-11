#!/bin/sh
# Cargo fingerprints stay independent of the physical extraction directory.
set -eu
rustc=$1
shift
name=
kind=
prev=
for arg; do
    case "$prev" in
    --crate-name) name=$arg ;;
    --crate-type) kind=$arg ;;
    esac
    prev=$arg
done
set -- "$@" "--remap-path-prefix=$HOME=/build/retromount" \
    "--remap-path-prefix=${rustc%/bin/rustc}=/rust-toolchain"
if [ "$kind" = bin ] && [ "$name" != build_script_build ]; then
    log=$CARGO_TARGET_DIR/$name.rustc-log
    status=0
    RUSTC_LOG=rustc_metadata::creader=info "$rustc" "$@" "-Clink-arg=-Wl,-Map,$CARGO_TARGET_DIR/$name.map" 2>"$log" || status=$?
    sed '/^ INFO rustc_metadata::creader /d' "$log" >&2
    exit "$status"
fi
exec "$rustc" "$@"
