//! The compiled-in descriptor supplies this executable's own operations. Test
//! scenarios are opt-in files in the synthetic bundle, independent of host code.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
mod artifact;
mod serving;
use std::thread;
use std::time::Duration;

use retromount_protocol::native::{
    read_frame, write_frame, Advertisement, Control, Descriptor, Limits, PROTOCOL,
};

fn pause() -> ! {
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

pub fn run(mode: &str) -> io::Result<()> {
    let mut provider =
        serde_json::from_str::<Descriptor>(include_str!("../provider.json"))?.provider;
    provider.implementation_version = env!("CARGO_PKG_VERSION").into();
    let executable = std::env::current_exe()?;
    let bundle = executable.parent().unwrap();
    let scenario = fs::read_to_string(bundle.join("fixture-case")).ok();
    let mut marker = None;
    if scenario.is_some() {
        let pid = std::process::id();
        let file = File::create(bundle.join(format!("{pid}.live")))?;
        file.lock()?;
        marker = Some(file);
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(bundle.join("launches"))?
            .write_all(format!("{mode} {pid}\n").as_bytes())?;
        // Independent test installations can provide a synthetic encoder contract.
        // The descriptor remains a separate input checked by both handshakes.
        for (filename, suffix) in [
            ("fixture-container-signature", "/source"),
            ("fixture-source-signature", "/source"),
            ("fixture-wrap-signature", "/wrap"),
            ("fixture-set-signature", "/wrap-set"),
        ] {
            let signature = bundle.join(filename);
            if signature.exists() {
                let op = provider
                    .operations
                    .iter_mut()
                    .find(|op| op.id.ends_with(suffix))
                    .unwrap();
                if filename == "fixture-container-signature" {
                    op.role = retromount_protocol::native::Role::Container;
                }
                op.signature = serde_json::from_slice(&fs::read(signature)?)?;
            }
        }
        if bundle.join("fixture-intake-operations").exists() {
            provider.operations =
                serde_json::from_slice(&fs::read(bundle.join("fixture-intake-operations"))?)?;
        }
        if let Ok(id) = fs::read_to_string(bundle.join("fixture-id")) {
            for op in &mut provider.operations {
                op.id = format!("{id}/{}", op.id.split_once('/').unwrap().1);
            }
            provider.id = id;
        }
    }
    let case = scenario.as_deref().unwrap_or("");
    let fault = case
        .strip_prefix(mode.trim_start_matches("--"))
        .and_then(|s| s.strip_prefix('-'))
        .unwrap_or("");
    match fault {
        "hang" => pause(),
        "exit" => return Err(io::Error::other("fixture requested exit")),
        "malformed" => return io::stdout().write_all(&[0, 0, 0, 1, b'{']),
        "oversized" => return io::stdout().write_all(&65537_u32.to_be_bytes()),
        "truncated" => return io::stdout().write_all(&[0, 0, 0, 15, b'{']),
        "stderr" | "stderr-fail" => {
            for _ in 0..256 {
                io::stderr().write_all(&[b'x'; 4096])?;
            }
            if fault == "stderr-fail" {
                return Err(io::Error::other("fixture stderr failure"));
            }
        }
        "identity" => {
            provider.id.push_str(".changed");
            for op in &mut provider.operations {
                op.id = format!("{}/{}", provider.id, op.id.split_once('/').unwrap().1);
            }
        }
        "version" => provider.implementation_version = "0.2.0".into(),
        "operations" => {
            provider.operations.pop();
        }
        "signature" => {
            provider.operations[0].signature.access =
                retromount_protocol::native::serving::Mode::RandomAccess
        }
        _ => (),
    }
    let mut advertisement = Advertisement {
        runtime_operations: [
            retromount_protocol::native::RuntimeOp::BrokeredReads,
            retromount_protocol::native::RuntimeOp::CompleteSet,
            retromount_protocol::native::RuntimeOp::RenderFile,
        ]
        .into(),
        provider,
        limits: Limits {
            control_bytes: 32768,
            in_flight: 4,
        },
    };
    if bundle.join("fixture-intake-operations").exists() && case != "no-intake" {
        advertisement.runtime_operations.extend([
            retromount_protocol::native::RuntimeOp::IdentifyPrefix,
            retromount_protocol::native::RuntimeOp::DecodeOriginal,
            retromount_protocol::native::RuntimeOp::DecodeCookedDisc,
            retromount_protocol::native::RuntimeOp::DecodeScopedCd,
            retromount_protocol::native::RuntimeOp::RawProjection,
            retromount_protocol::native::RuntimeOp::ReadValidatedRaw,
            retromount_protocol::native::RuntimeOp::DecodeChd,
            retromount_protocol::native::RuntimeOp::ChdProjection,
            retromount_protocol::native::RuntimeOp::ChdRawLogical,
        ]);
    }
    if case == "no-read-validated-raw" {
        advertisement
            .runtime_operations
            .remove(&retromount_protocol::native::RuntimeOp::ReadValidatedRaw);
    }
    if case == "single-chd-slot" {
        advertisement.limits.in_flight = 1;
    }
    if case == "no-chd-raw-logical" {
        advertisement
            .runtime_operations
            .remove(&retromount_protocol::native::RuntimeOp::ChdRawLogical);
    }
    if bundle.join("fixture-container-signature").exists() && case != "no-container" {
        advertisement
            .runtime_operations
            .insert(retromount_protocol::native::RuntimeOp::ContainerNamespace);
    }
    if bundle.join("fixture-source-signature").exists() {
        advertisement
            .runtime_operations
            .insert(retromount_protocol::native::RuntimeOp::FilesystemNamespace);
    }
    if matches!(case, "small-track-window" | "missing-track-feature") {
        use retromount_protocol::native::{artifact::MAX_TRACK_SET_CONTROL, RuntimeOp};
        if case == "small-track-window" {
            advertisement
                .runtime_operations
                .insert(RuntimeOp::TrackSetUtf8);
        } else {
            advertisement.limits.control_bytes = MAX_TRACK_SET_CONTROL as u32;
        }
    }
    if case == "serve-oversized-track-text" {
        advertisement
            .runtime_operations
            .insert(retromount_protocol::native::RuntimeOp::TrackSetUtf8);
        advertisement.limits.control_bytes =
            retromount_protocol::native::artifact::MAX_TRACK_SET_CONTROL as u32;
    }
    if case == "no-sets" {
        advertisement
            .runtime_operations
            .remove(&retromount_protocol::native::RuntimeOp::CompleteSet);
    }
    if case == "no-reads" || fault == "no-reads" {
        advertisement.runtime_operations.clear();
    }
    if fault == "limits" {
        advertisement.limits.in_flight += 1;
    }
    if mode == "--probe" {
        write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        )?;
        match fault {
            "linger" => pause(),
            "trailing" => io::stdout().write_all(b"x")?,
            "nonzero" => return Err(io::Error::other("exit after advertisement")),
            _ => (),
        }
    } else {
        let Control::Hello {
            mut generation,
            protocol,
            limits,
        } = read_frame(&mut io::stdin().lock())?
        else {
            return Err(io::Error::other("expected hello"));
        };
        if protocol != PROTOCOL || generation == 0 {
            return Err(io::Error::other("invalid hello"));
        }
        advertisement.provider.operations.reverse(); // Same set as the probe, different wire order.
        let mut limits = limits
            .negotiate(advertisement.limits)
            .map_err(io::Error::other)?;
        if fault == "accepted" {
            limits.in_flight += 1;
        }
        if fault == "generation" {
            generation += 1;
        }
        let protocol = if fault == "protocol" { 9 } else { protocol };
        let operations = advertisement.provider.operations.clone();
        write_frame(
            &mut io::stdout().lock(),
            &Control::Ready {
                generation,
                protocol,
                limits,
                advertisement,
            },
        )?;
        if fault == "idle-stderr" {
            for _ in 0..256 {
                io::stderr().write_all(&[b'z'; 4096])?;
            }
            File::create(bundle.join("drained"))?;
        }
        if fault == "die" {
            let signal = bundle.join("exit-now");
            thread::Builder::new().spawn(move || {
                while !signal.exists() {
                    thread::sleep(Duration::from_millis(5));
                }
                std::process::exit(17);
            })?;
        }
        if fault == "inherit" {
            // This descendant deliberately retains the serving stdout/stderr.
            // Its own watchdog bounds its lifetime if the test is interrupted.
            let _descendant = std::process::Command::new(&executable)
                .arg("--hold-pipes")
                .spawn()?;
        }
        serving::run(bundle, fault, limits, generation, operations)?;
        if fault == "ignore-close" {
            pause();
        }
        if marker.is_some() {
            File::create(bundle.join("closed"))?;
        }
    }
    Ok(())
}

pub fn hold_pipes() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let bundle = exe.parent().unwrap();
    File::create(bundle.join("inherited"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    while !bundle.join("proceed").exists() && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    File::create(bundle.join("descendant-done"))?;
    Ok(())
}
