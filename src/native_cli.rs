use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

use retromount::native::{Discovery, Session, Status};
use serde_json::json;

pub fn run(args: &[OsString]) -> io::Result<()> {
    let usage = "usage: retromount providers <inventory|verify> [--provider-root DIR] [--catalogue-root DIR] [--explicit-roots-only] [--system-prefix DIR] [--include-test] [--disable-provider ID]";
    let mut args = args.iter();
    let verify = match args.next().and_then(|a| a.to_str()) {
        Some("inventory") => false,
        Some("verify") => true,
        _ => return Err(io::Error::other(usage)),
    };
    let mut discovery = Discovery::default();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--explicit-roots-only") => discovery.explicit_only = true,
            Some("--include-test") => discovery.include_test = true,
            Some("--catalogue-root") => discovery.catalogue_roots.push(PathBuf::from(
                args.next().ok_or_else(|| io::Error::other(usage))?,
            )),
            Some("--provider-root") => discovery.extra_roots.push(PathBuf::from(
                args.next().ok_or_else(|| io::Error::other(usage))?,
            )),
            Some("--system-prefix") => {
                discovery.system_prefix = Some(PathBuf::from(
                    args.next().ok_or_else(|| io::Error::other(usage))?,
                ))
            }
            Some("--disable-provider") => {
                discovery.disabled.insert(
                    args.next()
                        .and_then(|s| s.to_str())
                        .ok_or_else(|| io::Error::other(usage))?
                        .to_owned(),
                );
            }
            _ => return Err(io::Error::other(usage)),
        }
    }
    let inventory = discovery.scan()?;
    if !verify {
        println!("{}", serde_json::to_string_pretty(&inventory)?);
        return Ok(());
    }
    let mut failed = inventory.has_errors();
    let mut verified = vec![];
    let mut session = Session::new(&inventory);
    for entry in inventory
        .entries()
        .iter()
        .filter(|e| e.status == Status::Eligible)
    {
        let provider = &entry.descriptor.as_ref().unwrap().provider;
        let result: io::Result<Vec<_>> = provider
            .operations
            .iter()
            .map(|op| session.bind(&provider.id, &op.id, &op.signature))
            .collect();
        session.retire(&provider.id);
        verified.push(match result {
            Ok(bindings) => json!({"id": provider.id, "bindings": bindings}),
            Err(e) => {
                failed = true;
                json!({"id": provider.id, "error": e.to_string()})
            }
        });
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"inventory":inventory, "verified":verified}))?
    );
    if failed {
        return Err(io::Error::other("provider verification failed"));
    }
    Ok(())
}
