"""Project Cargo's per-binary resolution, compiler events and final link evidence into CycloneDX."""
import json
import os
import re
import subprocess
import tomllib
import uuid
from collections import defaultdict
from pathlib import Path
from urllib.parse import quote

from stage_dev import ROOT
from verify_distribution import digest, require, workspace_digest


def sbom_serial(bom):
    content = {key: value for key, value in bom.items() if key != "serialNumber"}
    canonical = json.dumps(content, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False)
    return uuid.uuid5(uuid.NAMESPACE_URL, "https://github.com/lloydsmart/retromount/sbom\n" + canonical).urn


def tree(binary, triple, edges):
    lines = subprocess.check_output(
        ["cargo", "tree", "--locked", "--target", triple, "-p", binary, "-e", edges,
         "--prefix", "depth", "--format", "|{p}|{f}"], cwd=ROOT, text=True)
    stack = []
    graph = defaultdict(set)
    for line in lines.splitlines():
        depth, label, features = line.removesuffix(" (*)").split("|")
        name, version, *_ = label.split()
        node = (name, version.removeprefix("v"), tuple(sorted(filter(None, features.split(",")))))
        depth = int(depth)
        del stack[depth:]
        if stack:
            graph[stack[-1]].add(node)
        stack.append(node)
        graph.setdefault(node, set())
    return graph


def properties(**fields):
    return [{"name": "retromount:" + key, "value": str(value)} for key, value in sorted(fields.items())]


def hashes(sha):
    return [{"alg": "SHA-256", "content": sha}]


def purl(name, version):
    return f"pkg:cargo/{quote(name, safe='')}@{quote(version, safe='')}"


def source_tree(directory):
    return workspace_digest({p.relative_to(directory).as_posix():
                             ("100755" if p.stat().st_mode & 0o100 else "100644", digest(p))
                             for p in directory.rglob("*") if p.is_file()})


ZIP_UPSTREAM = "07db37dec4a7c468df4723fba4cadb4822d1d0f10dbea367100b6a6881b2a9c9"


def crate_identity(pkg, locked, manifest):
    name, version = pkg["name"], pkg["version"]
    require(pkg["source"] == locked.get("source"), f"Lockfile origin: {name}")
    root = Path(pkg["manifest_path"]).parent
    license = pkg["license"]
    require(license, f"Missing declared Cargo license: {name}")
    identity = {"licenses": [{"expression": license.replace("/", " OR ")}]}
    fields = {"cargo_license": license}
    if pkg["source"]:
        checksum = json.loads((root / ".cargo-checksum.json").read_bytes())
        require(checksum["package"] == locked["checksum"] and
                root.parent == ROOT.parent / "vendor", f"Vendor identity: {name}")
        identity.update(purl=purl(name, version), hashes=hashes(locked["checksum"]))
        fields["hash_subject"] = "registry .crate archive"
    else:
        fields["source_directory"] = root.relative_to(ROOT).as_posix()
        fields["workspace_sha256"] = manifest["source"]["workspace_sha256"]
        if name == "zip":
            require(fields["source_directory"] == "crates/zip-provider/vendor/zip-9.9.0", "ZIP origin")
            identity.update(modified=True, hashes=hashes(source_tree(root)),
                            pedigree={"ancestors": [{"type": "library", "name": name, "version": version,
                                                     "purl": purl(name, version), "hashes": hashes(ZIP_UPSTREAM)}]})
            fields["hash_subject"] = "modified source tree (workspace_digest)"
    return identity, fields


def sysroot_sources(library):
    lock = tomllib.loads((library / "Cargo.lock").read_text())
    sources = {}
    candidates = [*library.glob("*/Cargo.toml"), *library.glob("vendor/*/Cargo.toml"),
                  library / "compiler-builtins/compiler-builtins/Cargo.toml"]
    for path in candidates:
        pkg = tomllib.loads(path.read_text()).get("package")
        if pkg and any(p["name"] == pkg["name"] and p["version"] == pkg["version"] for p in lock["package"]):
            key = pkg["name"].replace("-", "_")
            sources.setdefault(key, []).append((path.parent, pkg))
    return sources


def sysroot_identity(name, archive, sources, library, rust_version):
    (root, pkg), = sources[name]
    version = pkg["version"]
    fields = {"rlib": archive.name, "rlib_sha256": digest(archive), "rust_distribution": rust_version,
              "source_directory": root.relative_to(library).as_posix()}
    identity = {"version": version, "licenses": [{"expression": pkg["license"].replace("/", " OR ")}]}
    if root.parent == library / "vendor":
        # Cross-check source against the actual compiler metadata and rust-src lockfile.
        require(root.name.encode() + b"/" in archive.with_suffix(".rmeta").read_bytes(), root.name)
        checksum = json.loads((root / ".cargo-checksum.json").read_bytes())["package"]
        lock = tomllib.loads((library / "Cargo.lock").read_text())["package"]
        require(any(p["name"] == pkg["name"] and p["version"] == version and
                    p.get("checksum") == checksum for p in lock), root.name)
        identity.update(purl=purl(pkg["name"], version), hashes=hashes(checksum))
        fields["hash_subject"] = "registry .crate archive"
    else:
        identity["hashes"] = hashes(source_tree(root))
        fields["hash_subject"] = "rust-src component tree (workspace_digest)"
    return identity, fields


def sysroot_graph():
    # The pinned compiler identifies the target's precompiled standard-library dependencies
    # and their archive disambiguators. A std-only input avoids application crate name collisions.
    libdir = Path(subprocess.check_output([os.environ["RUSTC"], "--print", "target-libdir"], text=True).strip())
    target = Path(os.environ["CARGO_TARGET_DIR"])
    probe = subprocess.run([os.environ["RUSTC"], "--crate-name", "std_probe", "--emit=metadata",
                            "-", "-o", target / "std-probe.rmeta"], input="fn main() {}", text=True,
                           capture_output=True, check=True, env={**os.environ, "RUSTC_LOG": "rustc_metadata::creader=info"})
    archives = {}
    graph = defaultdict(set)
    for parent, child, suffix in re.findall(
            r"resolving dep `([^\x60]+)`->`([^\x60]+)` hash: `[^\x60]+` extra filename: `([^\x60]+)`", probe.stderr):
        archive = libdir / f"lib{child}{suffix}.rlib"
        require(archive.is_file() and archives.setdefault(child, archive) == archive, f"Sysroot crate: {child}")
        graph[parent].add(child)
    archives["std"], = libdir.glob("libstd-*.rlib")
    require({"std", "alloc", "core", "panic_unwind", "compiler_builtins"} <= archives.keys()
            and graph.keys() <= archives.keys(), "Unrecognized rustc standard-library resolution")
    return archives, graph


def check_bom(bom, expected, edges):
    components = bom["components"] + [bom["metadata"]["component"]]
    by_ref = {c["bom-ref"]: c for c in components}
    require(len(by_ref) == len(components) and by_ref.keys() == expected.keys(), "Component coverage")
    for ref, component in by_ref.items():
        require(component == expected[ref], f"Component identity: {ref}")
    actual = {}
    for row in bom["dependencies"]:
        ref = row["ref"]
        deps = row["dependsOn"]
        require(ref in by_ref and ref not in actual and len(deps) == len(set(deps))
                and set(deps) <= by_ref.keys(), f"Unresolved or duplicate relationship: {ref}")
        actual[ref] = set(deps)
    require(actual == {ref: set(edges[ref]) for ref in by_ref}, "Per-component relationships")


def release_bom(prefix, manifest, metadata, events):
    packages = {p["id"]: p for p in metadata["packages"]}
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    locked = {(p["name"], p["version"]): p for p in lock["package"]}
    require(len(locked) == len(lock["package"]), "Ambiguous locked package identity")
    triple = manifest["target_triple"]
    version = manifest["version"]
    source = manifest["source"]
    release = "distribution"
    nodes = {}
    edges = defaultdict(set)
    def add(ref, name, role, *, kind="library", **kwargs):
        props = kwargs.pop("properties", []) + properties(role=role)
        item = {"type": kind, "bom-ref": ref, "name": name, "properties": props, **kwargs}
        require(nodes.setdefault(ref, item) == item, f"Conflicting identities: {ref}")
        return ref

    add(release, "Retromount Linux distribution", "distribution", kind="application", version=version,
        properties=properties(target=triple, profile="release", glibc_baseline=manifest["glibc_baseline"], **source))
    archives, std_graph = sysroot_graph()
    rust_version = manifest["rustc"].split()[1]
    library = Path(os.environ["RUSTC"]).parents[1] / "lib/rustlib/src/rust/library"
    sources = sysroot_sources(library)
    for name, archive in archives.items():
        identity, fields = sysroot_identity(name, archive, sources, library, rust_version)
        add("sysroot/" + name, "rust-std/" + name, "standard-library input", properties=properties(**fields), **identity)
        edges["sysroot/" + name].update("sysroot/" + child for child in std_graph[name])
    backtrace = library / "backtrace"
    require('../../backtrace/src/lib.rs' in (library / "std/src/lib.rs").read_text(), "std/backtrace inclusion")
    pkg = tomllib.loads((backtrace / "Cargo.toml").read_text())["package"]
    edges["sysroot/std"].add(add("rust-src/backtrace", pkg["name"], "included Rust source",
        version=pkg["version"], licenses=[{"expression": pkg["license"]}], hashes=hashes(source_tree(backtrace)),
        properties=properties(hash_subject="rust-src component tree (workspace_digest)")))
    audit = {"target": triple, "environment": {key: os.environ[key] for key in
             ("RUSTC", "RUSTC_WRAPPER", "CARGO_TARGET_DIR", "CARGO_HOME", "CFLAGS", "SOURCE_DATE_EPOCH")},
             "executables": {}}
    observed = set()
    identities = {}
    for executable in manifest["components"]:
        binary = executable["name"]
        stream = events[binary]
        units = {(packages[e["package_id"]]["name"], packages[e["package_id"]]["version"],
                  tuple(sorted(e["features"]))) for e in stream if e["reason"] == "compiler-artifact"}
        full = tree(binary, triple, "normal,build")
        normal = tree(binary, triple, "normal,no-proc-macro")
        require(units == full.keys(), f"Compiler/tree mismatch for {binary}: {units ^ full.keys()}")
        require(normal.keys() <= full.keys(), f"Runtime features outside full graph: {binary}")
        cargo_packages = {(packages[e["package_id"]]["name"], packages[e["package_id"]]["version"]):
                          packages[e["package_id"]] for e in stream if e["reason"] == "compiler-artifact"}
        observed.update((name, v, p["license"]) for (name, v), p in cargo_packages.items())
        root = "elf/" + binary
        sha = digest(prefix / executable["path"])
        require(sha == manifest["files"][executable["path"]]["sha256"], f"Installed ELF identity: {binary}")
        add(root, binary, "executable", kind="application", version=executable["version"],
            hashes=hashes(sha), licenses=[{"expression": cargo_packages[binary, executable["version"]]["license"]}],
            properties=properties(installed_path=executable["path"],
                                  symbol_versions=",".join(executable["elf"]["symbol_versions"])))
        edges[release].add(root)
        refs = {unit: f"{binary}/cargo/{unit[0]}@{unit[1]}[{','.join(unit[2])}]" for unit in full}
        for unit, children in full.items():
            name, v, features = unit
            key = name, v
            if key not in identities:
                identities[key] = crate_identity(cargo_packages[key], locked[key], manifest)
            identity, fields = identities[key]
            add(refs[unit], name, "normal" if unit in normal else "build-only", version=v,
                scope="required" if unit in normal else "excluded",
                properties=properties(**fields, features=",".join(features),
                    normal_dependencies=json.dumps(sorted(refs[c] for c in normal.get(unit, ())))), **identity)
            edges[refs[unit]].update(refs[child] for child in children)
            if name == binary:
                edges[root].add(refs[unit])
        link_map = (Path(os.environ["CARGO_TARGET_DIR"]) / (binary.replace("-", "_") + ".map")).read_text()
        require("std::rt::lang_start" in link_map, f"Missing std entry point: {binary}")
        log = (Path(os.environ["CARGO_TARGET_DIR"]) / (binary.replace("-", "_") + ".rustc-log")).read_text()
        for children in std_graph.values():
            for child in children:
                require(archives[child].stem.split("-", 1)[1] in log, f"{binary}: unresolved sysroot {child}")
        edges[root].add("sysroot/std")
        for name in [*executable["elf"]["needed"], "/lib64/ld-linux-x86-64.so.2"]:
            ref = add("system/" + name, name, "system-provided", properties=properties(evidence="ELF"))
            edges[root].add(ref)
        if binary == "retromount":
            for name in ("fuse3 | fuse", "kernel FUSE interface"):
                edges[root].add(add("runtime/" + name, name, "system-provided", properties=properties(use="mount")))
        # Startup objects with live sections, from the actual final linker map.
        for filename in sorted(set(re.findall(r" (/[^\n ]+\.o):\(", link_map))):
            path = Path(filename).resolve()
            if path.is_relative_to("/usr/lib"):
                owner = subprocess.check_output(["dpkg-query", "-S", path], text=True).split(": ")[0]
                version = subprocess.check_output(["dpkg-query", "-W", "-f=${Version}", owner], text=True)
                ref = add("crt/" + path.name, path.name, "native startup object",
                          hashes=hashes(digest(path)), properties=properties(hash_subject="system linker input", package=owner), version=version)
                edges[root].add(ref)
        native_inputs(stream, full, refs, packages, link_map, add, edges)
        if "RETROMOUNT_BUILD_RECORD" in os.environ:
            audit["executables"][binary] = build_record(stream, full, normal, refs)
    if "RETROMOUNT_BUILD_RECORD" in os.environ:
        Path(os.environ["RETROMOUNT_BUILD_RECORD"]).write_text(json.dumps(audit, indent=2, sort_keys=True) + "\n")
    require(observed == {(p["name"], p["version"], p["license"]) for p in manifest["dependencies"]},
            "Notice inventory differs from per-binary compilation")
    bom = {"bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
           "metadata": {"component": nodes[release]},
           "components": [nodes[r] for r in sorted(nodes) if r != release],
           "dependencies": [{"ref": r, "dependsOn": sorted(edges[r])} for r in sorted(nodes)]}
    bom["serialNumber"] = sbom_serial(bom)
    # Validate the serialized representation against the independently collected expected identities/edges.
    projected = json.loads(json.dumps(bom))
    check_bom(projected, nodes, edges)
    negative_checks(projected, nodes, edges)
    return bom


def build_record(stream, full, normal, refs):
    scripts = {}
    for e in stream:
        if e["reason"] == "build-script-executed":
            out = Path(e["out_dir"])
            scripts[e["package_id"]] = {"linked_libs": e["linked_libs"], "linked_paths": e["linked_paths"],
                "cfgs": e["cfgs"], "env": e["env"], "out_dir": str(out),
                "generated": {p.relative_to(out).as_posix(): digest(p) for p in out.rglob("*") if p.is_file()}}
    return {"compiler_units": sorted({(e["package_id"], tuple(sorted(e["features"]))) for e in stream
                                     if e["reason"] == "compiler-artifact"}),
            "normal": {refs[n]: sorted(refs[c] for c in children) for n, children in normal.items()},
            "normal_and_build": {refs[n]: sorted(refs[c] for c in children) for n, children in full.items()},
            "build_scripts": scripts}


def native_inputs(stream, full, refs, packages, link_map, add, edges):
    for event in stream:
        if event["reason"] != "build-script-executed" or not event["linked_libs"]:
            continue
        pkg = packages[event["package_id"]]
        require(pkg["name"] == "zstd-sys" and event["linked_libs"] == ["static=zstd"],
                f"Review native link inputs: {pkg['name']} {event['linked_libs']}")
        lib = Path(event["out_dir"]) / "libzstd.a"
        members = subprocess.check_output(["ar", "t", lib], text=True).splitlines()
        root = Path(pkg["manifest_path"]).parent / "zstd"
        header = (root / "lib/zstd.h").read_text()
        version = ".".join(re.search(r"#define ZSTD_VERSION_" + field + r"\s+(\d+)", header)[1]
                           for field in ["MAJOR", "MINOR", "RELEASE"])
        used = sorted(m for m in members if f"({m}):(" in link_map)
        require(used, "No retained zstd archive member in final linker map")
        ref = add("native/zstd/" + refs[next(u for u in full if u[0] == "zstd-sys")].split("/")[0],
                  "Zstandard", "embedded native", version=version,
                  licenses=[{"expression": "BSD-3-Clause OR GPL-2.0-only"}],
                  properties=properties(source_tree_sha256=source_tree(root),
                                        compiled_archive_sha256=digest(lib), retained_members=",".join(used)))
        for unit in full:
            if unit[0] == "zstd-sys":
                edges[refs[unit]].add(ref)
        if any("divsufsort" in m for m in members):
            live = any("divsufsort" in m for m in used)
            child = add(ref + "/divsufsort", "libdivsufsort", "embedded native" if live else "build-only",
                        scope="required" if live else "excluded", licenses=[{"expression": "MIT"}],
                        hashes=hashes(digest(root / "lib/dictBuilder/divsufsort.c")),
                        properties=properties(hash_subject="bundled divsufsort.c source"))
            edges[ref].add(child)


def negative_checks(bom, expected, edges):
    from copy import deepcopy
    component = next(c for c in bom["components"] if c["name"] == "serde" and c["scope"] == "required")
    for fault in ("missing production dependency", "unresolved dependency", "incorrect identity"):
        copy = deepcopy(bom)
        index = copy["components"].index(component)
        if fault == "missing production dependency":
            copy["components"].pop(index)
        elif fault == "unresolved dependency":
            copy["dependencies"][0]["dependsOn"].append("missing")
        else:
            copy["components"][index]["version"] = "0.0.0-incorrect"
        try:
            check_bom(copy, expected, edges)
        except ValueError:
            print(f"SBOM negative control rejected {fault}")
        else:
            raise ValueError("Accepted " + fault)
