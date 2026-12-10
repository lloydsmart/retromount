//! Exercise the host against an independently built native executable on Unix and Windows.
#[path = "support/basic_v1.rs"]
mod basic_v1;
#[path = "support/cd_chd.rs"]
mod cd_chd;
#[path = "support/logical_iso.rs"]
mod iso_reads;
#[path = "support/legacy_compile.rs"]
mod legacy_compile;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Barrier, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use retromount::native::{Binding, Discovery, Inventory, Session, Status};
use retromount_protocol::native::{Descriptor, Target};
use serde_json::{json, Value};
use tempfile::TempDir;

// Serialize serving sessions when tests inspect the process-wide native resource counts.
static PROCESS_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

const ID: &str = "fixture.retromount.inline-bytes";

fn assert_clear(usage: retromount::native::Usage) {
    assert_eq!(
        (
            usage.slots,
            usage.bytes,
            usage.management_slots,
            usage.exports,
            usage.leases
        ),
        (0, 0, 0, 0, 0),
        "{usage:?}"
    );
}

fn binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "build",
                "--locked",
                "-p",
                "retromount-fixture-provider",
                "--message-format=json-render-diagnostics",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|msg| msg["executable"].as_str().map(PathBuf::from))
            .unwrap()
    })
}

fn install(root: &Path, name: &str, id: &str, case: &str) -> PathBuf {
    let bundle = root.join(name);
    fs::create_dir_all(&bundle).unwrap();
    let mut d: Descriptor =
        serde_json::from_str(include_str!("../crates/fixture-provider/provider.json")).unwrap();
    d.target = Target::current();
    d.executable.push_str(std::env::consts::EXE_SUFFIX);
    for op in &mut d.provider.operations {
        op.id = op.id.replace(ID, id);
    }
    d.provider.id = id.into();
    let exe = bundle.join(&d.executable);
    if fs::hard_link(binary(), &exe).is_err() {
        fs::copy(binary(), exe).unwrap();
    }
    fs::write(
        bundle.join("provider.json"),
        serde_json::to_vec(&d).unwrap(),
    )
    .unwrap();
    fs::write(bundle.join("fixture-case"), case).unwrap();
    fs::write(bundle.join("fixture-id"), id).unwrap();
    bundle
}

// Add only the production filesystem operation to an otherwise isolated install.
fn install_filesystem(root: &Path) {
    install_production_bundle(root, "filesystem");
}

fn install_production_bundle(root: &Path, name: &str) {
    let source = PathBuf::from(std::env::var_os("RETROMOUNT_PROVIDER_ROOT").unwrap()).join(name);
    let bundle = root.join(name);
    fs::create_dir_all(&bundle).unwrap();
    for file in fs::read_dir(source).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), bundle.join(file.file_name())).unwrap();
    }
}

fn discovery(root: &Path) -> Discovery {
    Discovery {
        extra_roots: vec![root.to_owned()],
        catalogue_roots: vec![
            Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/fixture-provider/catalog")
        ],
        explicit_only: true,
        include_test: true,
        ..Default::default()
    }
}

fn edit(bundle: &Path, mutate: impl FnOnce(&mut Value)) {
    let path = bundle.join("provider.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    mutate(&mut doc);
    fs::write(path, serde_json::to_vec(&doc).unwrap()).unwrap();
}

fn bind(
    session: &Session,
    inventory: &Inventory,
    id: &str,
    index: usize,
) -> std::io::Result<Binding> {
    let op = &inventory
        .entries()
        .iter()
        .filter_map(|e| e.descriptor.as_ref())
        .find(|d| d.provider.id == id)
        .unwrap()
        .provider
        .operations[index];
    session.bind(id, &op.id, &op.signature)
}

fn launches(bundle: &Path) -> Vec<(String, u32)> {
    fs::read_to_string(bundle.join("launches"))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let (mode, pid) = line.split_once(' ').unwrap();
            (mode.to_owned(), pid.parse().unwrap())
        })
        .collect()
}

fn reaped(bundle: &Path) {
    let started = launches(bundle);
    assert!(!started.is_empty());
    for (_, pid) in started {
        // The fixture holds this lock for its lifetime, even while hung.
        File::open(bundle.join(format!("{pid}.live")))
            .unwrap()
            .try_lock()
            .unwrap();
        #[cfg(target_os = "linux")]
        {
            assert!(
                !Path::new("/proc").join(pid.to_string()).exists(),
                "unreaped {pid}"
            );
            let monitor = format!("provider-{pid}");
            // Linux can still list a task briefly after pthread_join returns.
            let deadline = Instant::now() + Duration::from_secs(1);
            while fs::read_dir("/proc/self/task").unwrap().flatten().any(|e| {
                fs::read_to_string(e.path().join("comm")).is_ok_and(|s| s.trim() == monitor)
            }) {
                assert!(
                    Instant::now() < deadline,
                    "monitor still present: {monitor}"
                );
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

#[test]
fn inventory_is_stable_metadata_and_checks_compatibility_before_launch() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let z = install(root, "z", ID, "");
    let a = install(root, "a", "fixture.second", "");
    fs::copy(binary(), root.join("undeclared")).unwrap();
    let config = discovery(root);
    let inv = config.scan().unwrap();
    assert!(!inv.has_errors());
    let entries = inv.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].origin, a.canonicalize().unwrap());
    assert_eq!(entries[1].origin, z.canonicalize().unwrap());
    assert!(entries.iter().all(|e| e.status == Status::Eligible));
    assert_eq!(
        serde_json::to_value(&inv).unwrap(),
        serde_json::to_value(config.scan().unwrap()).unwrap()
    );
    let inv = Discovery {
        include_test: false,
        ..discovery(root)
    }
    .scan()
    .unwrap();
    assert!(inv.entries().iter().all(|e| e.status == Status::Disabled));
    assert!(Session::new(&inv).probe(ID).is_err());
    let mut config = discovery(root);
    config.disabled.insert(ID.into());
    assert!(Session::new(&config.scan().unwrap()).probe(ID).is_err());

    let dup = install(root, "duplicate", ID, "");
    let inv = discovery(root).scan().unwrap();
    for entry in inv.entries().iter().skip(1) {
        assert_eq!(entry.status, Status::Rejected);
        let why = entry.reason.as_deref().unwrap();
        assert!(why.contains(&z.canonicalize().unwrap().display().to_string()));
        assert!(why.contains(&dup.canonicalize().unwrap().display().to_string()));
    }
    edit(&dup, |d| {
        d["provider"]["protocol"] = json!({"min":3,"max":6})
    });
    let inv = discovery(root).scan().unwrap();
    assert_eq!(inv.entries()[1].status, Status::Incompatible);
    assert_eq!(inv.entries()[2].status, Status::Eligible);
    for key in ["os", "arch", "abi"] {
        edit(&dup, |d| {
            d["target"] = json!(Target::current());
            d["target"][key] = json!("different");
            d["provider"]["protocol"]["min"] = 2.into();
        });
        assert_eq!(
            discovery(root).scan().unwrap().entries()[1].status,
            Status::Incompatible
        );
    }
    for bundle in [a, z, dup] {
        assert!(launches(&bundle).is_empty());
    }
}

#[test]
fn root_resolution_isolation_and_diagnostics_through_cli() {
    let temp = TempDir::new().unwrap();
    let base = temp.path();
    let system = base.join("lib/retromount/providers");
    let user = base.join("xdg/retromount/providers");
    let extra = base.join("extra");
    for (root, id) in [
        (&system, "fixture.system"),
        (&user, "fixture.user"),
        (&extra, "fixture.extra"),
    ] {
        install(root, "bundle", id, "");
    }
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_retromount"))
            .current_dir(base)
            .args(["providers", "inventory", "--system-prefix"])
            .arg(base)
            .args(["--provider-root", "extra", "--include-test"])
            .args(args)
            .env("XDG_DATA_HOME", base.join("xdg"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(run(&[])["entries"].as_array().unwrap().len(), 3);
    assert_eq!(
        run(&["--explicit-roots-only"])["roots"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fs::remove_dir_all(user).unwrap();
    fs::write(base.join("file"), b"").unwrap();
    let result = run(&["--provider-root", "missing", "--provider-root", "file"]);
    let roots = result["roots"].as_array().unwrap();
    assert_eq!(roots.iter().filter(|r| r["status"] == "error").count(), 2);
    assert!(roots
        .iter()
        .any(|r| r["explicit"] == false && r["status"] == "missing"));
    assert_eq!(result["entries"].as_array().unwrap().len(), 2);
}

#[test]
fn descriptor_and_executable_rejections() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let b = install(root, "bundle", ID, "");
    let path = b.join("provider.json");
    let original = fs::read(&path).unwrap();
    let reject = || {
        let inv = discovery(root).scan().unwrap();
        assert_eq!(inv.entries()[0].status, Status::Rejected, "{inv:?}");
        assert!(Session::new(&inv).probe(ID).is_err());
    };
    for (pointer, value) in [
        ("/schema_version", json!(42)),
        ("/schema_version", json!(1)),
        ("/provider/id", json!("unqualified")),
        ("/provider/implementation_version", json!("latest")),
        ("/provider/protocol/min", json!(4)),
        ("/provider/operations/0/id", json!("foreign.name/example")),
        ("/provider/operations/0/role", json!("other")),
        (
            "/provider/operations/2/signature/output/contract/major",
            json!(0),
        ),
        (
            "/provider/operations/2/signature/output/contract/id",
            json!("?"),
        ),
        ("/executable", json!("../outside")),
        ("/executable", json!("/absolute")),
        ("/executable", json!("C:\\other.exe")),
        ("/executable", json!("missing")),
        ("/executable", json!("directory")),
    ] {
        fs::write(&path, &original).unwrap();
        fs::create_dir_all(b.join("directory")).unwrap();
        edit(&b, |d| *d.pointer_mut(pointer).unwrap() = value);
        reject();
    }
    fs::write(&path, &original).unwrap();
    edit(&b, |d| {
        d["provider"]["operations"][1] = d["provider"]["operations"][0].clone()
    });
    reject();
    fs::write(&path, &original).unwrap();
    edit(&b, |d| {
        d.as_object_mut().unwrap().remove("test_only");
    });
    reject();
    fs::write(&path, b"{").unwrap();
    reject();
    fs::remove_file(path).unwrap();
    reject();
    assert!(launches(&b).is_empty());
}

#[cfg(unix)]
#[test]
fn permissions_symlink_escape_and_unreadable_roots() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = TempDir::new().unwrap();
    let b = install(temp.path(), "bundle", ID, "");
    symlink(binary(), b.join("escape")).unwrap();
    edit(&b, |d| d["executable"] = "escape".into());
    assert_eq!(
        discovery(temp.path()).scan().unwrap().entries()[0].status,
        Status::Rejected
    );
    fs::write(b.join("plain"), b"text").unwrap();
    edit(&b, |d| d["executable"] = "plain".into());
    assert!(discovery(temp.path()).scan().unwrap().entries()[0]
        .reason
        .as_ref()
        .unwrap()
        .contains("permission"));
    // An execute bit in the "other" class does not confer access on the owner.
    fs::set_permissions(b.join("plain"), fs::Permissions::from_mode(0o601)).unwrap();
    // SAFETY: geteuid has no preconditions. Root can use any execute bit.
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(
            discovery(temp.path()).scan().unwrap().entries()[0].status,
            Status::Rejected
        );
    }
    fs::set_permissions(&b, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&b).is_err() {
        assert!(discovery(&b).scan().unwrap().has_errors());
    }
    fs::set_permissions(&b, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn two_roles_and_concurrent_selection_share_only_within_one_session() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let bundle = install(temp.path(), "one", ID, "");
    let other = install(temp.path(), "two", "fixture.other", "");
    let inv = discovery(temp.path()).scan().unwrap();
    let mut session = Session::new(&inv);
    let gate = Barrier::new(8);
    let bindings = thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let (session, inv, gate) = (&session, &inv, &gate);
                scope.spawn(move || {
                    gate.wait();
                    bind(session, inv, ID, i % 2).unwrap()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(bindings
        .iter()
        .all(|b| (b.pid, b.generation) == (bindings[0].pid, bindings[0].generation)));
    assert_ne!(bindings[0].operation.role, bindings[1].operation.role);
    session.probe(ID).unwrap();
    assert_eq!(launches(&bundle).len(), 2);
    assert!(launches(&other).is_empty());
    let second = bind(&session, &inv, "fixture.other", 0).unwrap();
    assert_ne!(second.pid, bindings[0].pid);
    let independent = Session::new(&inv);
    let third = bind(&independent, &inv, ID, 0).unwrap();
    assert_ne!(third.pid, bindings[0].pid);
    assert_ne!(third.generation, bindings[0].generation);
    independent.shutdown();
    assert_eq!(bind(&session, &inv, ID, 0).unwrap(), bindings[0]);
    session.retire(ID);
    assert!(bind(&session, &inv, ID, 0).is_err());
    assert_eq!(second, bind(&session, &inv, "fixture.other", 0).unwrap());
    session.shutdown();
    assert!(bundle.join("closed").is_file());
    reaped(&bundle);
    reaped(&other);
}

#[test]
fn cached_probe_and_prelaunch_revalidation() {
    let _serial = PROCESS_TEST.lock().unwrap();
    let temp = TempDir::new().unwrap();
    let b = install(temp.path(), "one", ID, "");
    let inv = discovery(temp.path()).scan().unwrap();
    let session = Session::new(&inv);
    let op = &inv.entries()[0]
        .descriptor
        .as_ref()
        .unwrap()
        .provider
        .operations[0];
    let mut mismatch = op.signature.clone();
    mismatch.access = retromount_protocol::native::serving::Mode::RandomAccess;
    assert!(session.bind(ID, &op.id, &mismatch).is_err());
    assert!(launches(&b).is_empty());
    session.probe(ID).unwrap();
    session.probe(ID).unwrap();
    assert_eq!(launches(&b).len(), 1);
    let path = b.join(&inv.entries()[0].descriptor.as_ref().unwrap().executable);
    fs::rename(&path, b.join("old")).unwrap();
    fs::copy(binary(), &path).unwrap();
    assert!(bind(&session, &inv, ID, 0)
        .unwrap_err()
        .to_string()
        .contains("changed since inventory"));
    assert_eq!(launches(&b).len(), 1);
    reaped(&b);
}

#[test]
fn failed_probes_and_partial_handshakes_reap_direct_children() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "probe-identity",
        "probe-version",
        "probe-signature",
        "probe-malformed",
        "probe-oversized",
        "probe-truncated",
        "probe-trailing",
        "probe-nonzero",
        "serve-identity",
        "serve-version",
        "serve-operations",
        "serve-signature",
        "serve-limits",
        "serve-accepted",
        "serve-generation",
        "serve-protocol",
        "serve-no-reads",
        "serve-exit",
        "serve-malformed",
        "serve-oversized",
        "serve-truncated",
        "probe-stderr-fail",
        "probe-hang",
        "probe-linger",
        "serve-hang",
    ] {
        let temp = TempDir::new().unwrap();
        let bundle = install(temp.path(), "bundle", ID, case);
        let inv = discovery(temp.path()).scan().unwrap();
        let session = Session::new(&inv);
        let start = Instant::now();
        assert_clear(session.accounting().total);
        let error = bind(&session, &inv, ID, 0).expect_err(case).to_string();
        assert!(start.elapsed() < Duration::from_secs(6), "{case}: {error}");
        if case.ends_with("hang") || case.ends_with("linger") {
            assert!(error.contains("deadline"), "{case}: {error}");
        }
        if case == "probe-stderr-fail" {
            assert!(error.contains("xxxxx") && error.len() < 4500, "{error}");
        }
        assert!(bind(&session, &inv, ID, 1).is_err());
        assert_eq!(
            launches(&bundle).len(),
            if case.starts_with("probe") { 1 } else { 2 },
            "{case}: {error}"
        );
        assert_clear(session.accounting().total);
        reaped(&bundle);
    }
}

#[test]
fn dead_serving_binding_stays_retired_and_shutdown_is_bounded() {
    let _serial = PROCESS_TEST.lock().unwrap();
    for case in [
        "serve-die",
        "serve-ignore-close",
        "serve-idle-stderr",
        "probe-stderr",
        "serve-stderr",
    ] {
        let temp = TempDir::new().unwrap();
        let b = install(temp.path(), "bundle", ID, case);
        let inv = discovery(temp.path()).scan().unwrap();
        let s = Session::new(&inv);
        bind(&s, &inv, ID, 0).unwrap();
        if case == "serve-idle-stderr" {
            let until = Instant::now() + Duration::from_secs(3);
            while !b.join("drained").is_file() {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(5));
            }
        }
        if case == "serve-die" {
            fs::write(b.join("exit-now"), b"").unwrap();
            let until = Instant::now() + Duration::from_secs(3);
            while bind(&s, &inv, ID, 1).is_ok() {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(5));
            }
            assert!(bind(&s, &inv, ID, 0).is_err());
        }
        let start = Instant::now();
        s.shutdown();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(launches(&b).len(), 2);
        assert_eq!(b.join("closed").exists(), case.ends_with("stderr"));
        reaped(&b);
    }
}

#[path = "native_providers/brokered.rs"]
mod brokered;

#[path = "native_providers/typed.rs"]
mod typed;

#[test]
fn configured_composer_selects_enabled_native_provider_and_enforces_a_pin() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let providers = root.join("providers");
    install_filesystem(&providers);
    install_production_bundle(&providers, "intake");
    let a = install(&providers, "first", "example.alpha", "serve-log");
    let b = install(&providers, "second", "example.beta", "serve-log");
    let cat = Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/fixture-provider/catalog");
    fs::write(root.join("source.dat"), b"123456789").unwrap();
    fs::write(
        root.join("external.yaml"),
        fs::read(fixture.join("example-v2.yaml")).unwrap(),
    )
    .unwrap();
    let mut config = json!([{"name":"native","source":"source.dat","mount":"mnt","presentation":"external.yaml",
        "explicit_roots_only":true,"catalogue_roots":[cat,fixture],"provider_roots":["providers"],
        "provider_policy":{"enabled":{"example.alpha":true,"example.beta":true},
        "preferred":{"fixture.split-set":"example.beta","fixture.primary-list":"example.beta"}}}]);
    let run = |cfg: &Value| {
        fs::write(root.join("view.yml"), cfg.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_retromount"))
            .args(["--config", "view.yml"])
            .current_dir(root)
            .env("RUST_LOG", "info")
            .output()
            .unwrap()
    };
    let output = run(&config);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(launches(&a).iter().all(|(mode, _)| mode != "--serve"));
    assert!(launches(&b).iter().any(|(mode, _)| mode == "--serve"));
    config[0]["provider_policy"]["pins"] = json!({"fixture.split-set@1":"example.alpha/wrap-set"});
    assert!(run(&config).status.success());
    assert!(launches(&a).iter().any(|(mode, _)| mode == "--serve"));
    config[0]["provider_policy"]["enabled"]["example.alpha"] = json!(false);
    let output = run(&config);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("UnsatisfiedPin"));
}

#[path = "native_providers/container.rs"]
mod container;
#[path = "native_providers/filesystem.rs"]
mod filesystem;
#[path = "native_providers/intake.rs"]
mod intake;
