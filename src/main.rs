mod native_cli;
use log::{debug, info};
use retromount::{
    core::content::{ContentMeta, GamePart, NormalizedContent},
    engine::{
        components::{key, Composer},
        inspect::inspect,
        mount::{mount_session, prepare_mount},
        plugins::load_plugin_registry,
        preview::{preview, write_vfs_tree},
    },
    RetromountError, ViewConfig,
};
use retromount_protocol::native::contracts::{Contract, PlatformId};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn invalid(msg: impl Into<String>) -> RetromountError {
    RetromountError::LoadError(msg.into())
}
fn main() -> Result<(), RetromountError> {
    env_logger::init();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("retromount {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [] => run_configured_views(Path::new("retromount.yaml"), false),
        [flag, file] if flag == "--config" => run_configured_views(Path::new(file), true),
        [cmd, rest @ ..] if cmd == "providers" => Ok(native_cli::run(rest)?),
        [cmd, input, rest @ ..]
            if cmd == "inspect" || cmd == "phase3-preview" || cmd == "mount" =>
        {
            run_command(cmd, Path::new(input), rest)
        }
        _ => Err(invalid(concat!(
            "usage: retromount [--config FILE] | --version | providers <inventory|verify> | ",
            "inspect INPUT | phase3-preview INPUT | mount INPUT MOUNTPOINT ",
            "[--presentation NAME|FILE] [--catalogue-root DIR]"
        ))),
    }
}

fn platform(value: &str) -> std::io::Result<Contract<PlatformId>> {
    let lower = value.to_ascii_lowercase();
    key(match lower.as_str() {
        "playstation" => "ps1",
        "playstation2" => "ps2",
        "supernintendo" | "super_nintendo" => "snes",
        "genesis" | "mega_drive" => "megadrive",
        // The legacy view configuration accepted these spellings as unknown.
        "dreamcast" | "dc" | "gamecube" | "gc" | "wii" | "pc" => "unknown",
        _ => &lower,
    })
}
fn run_command(command: &OsString, input: &Path, args: &[OsString]) -> Result<(), RetromountError> {
    let mut args = args.iter();
    let mut composer = Composer::default();
    let mount = if command == "mount" {
        Some(Path::new(
            args.next()
                .ok_or_else(|| invalid("mount requires a mountpoint"))?,
        ))
    } else {
        None
    };
    let mut reference = None;
    let mut plugin_dir = None;
    let mut json = false;
    while let Some(flag) = args.next() {
        let flag = flag.to_str().ok_or_else(|| invalid("invalid option"))?;
        let mut value = || {
            args.next()
                .ok_or_else(|| invalid(format!("missing value for {flag}")))
        };
        let string = |s: &OsString| {
            s.clone()
                .into_string()
                .map_err(|_| invalid("option requires a Unicode value"))
        };
        match flag {
            "--presentation" | "--view" if reference.is_none() => {
                reference = Some(string(value()?)?)
            }
            "--presentation" | "--view" => {
                return Err(invalid("specify only one of --presentation and --view"))
            }
            "--json" if command == "inspect" => json = true,
            "--plugin-dir" => plugin_dir = Some(PathBuf::from(value()?)),
            "--catalogue-root" => composer.discovery.catalogue_roots.push(value()?.into()),
            "--provider-root" => composer.discovery.extra_roots.push(value()?.into()),
            "--explicit-roots-only" => composer.discovery.explicit_only = true,
            "--platform" => composer.context.platform = Some(platform(&string(value()?)?)?),
            "--input-format" => composer.context.input_format = Some(key(&string(value()?)?)?),
            "--media" => {
                composer.context.media = Some(match string(value()?)?.as_str() {
                    "cd" => retromount::core::content::DiscMedia::Cd,
                    "dvd" => retromount::core::content::DiscMedia::Dvd,
                    _ => return Err(invalid("expected --media cd or dvd")),
                })
            }
            "--enable-provider" | "--disable-provider" => {
                composer
                    .providers
                    .enabled
                    .insert(string(value()?)?, flag == "--enable-provider");
            }
            "--prefer-container" => {
                composer.providers.preferred_container = Some(string(value()?)?)
            }
            "--pin-container" => composer.providers.container_pin = Some(string(value()?)?),
            "--prefer-source" => composer.providers.preferred_source = Some(string(value()?)?),
            "--pin-source" => composer.providers.source_pin = Some(string(value()?)?),
            "--prefer-decoder" | "--pin-decoder" => {
                let value = string(value()?)?;
                let (format, target) = value
                    .split_once('=')
                    .ok_or_else(|| invalid("expected input-format=decoder"))?;
                let map = if flag == "--pin-decoder" {
                    &mut composer.providers.decoder_pins
                } else {
                    &mut composer.providers.preferred_decoders
                };
                map.insert(format.into(), target.into());
            }
            "--prefer-provider" | "--pin-operation" => {
                let v = string(value()?)?;
                let (id, op) = v.split_once('=').ok_or_else(|| {
                    invalid("expected representation=provider or representation=operation")
                })?;
                let map = if flag == "--prefer-provider" {
                    &mut composer.providers.preferred
                } else {
                    &mut composer.providers.pins
                };
                map.insert(id.into(), op.into());
            }
            _ => return Err(invalid(format!("unknown option {flag}"))),
        }
    }
    let reference = reference.as_deref().unwrap_or("grouped");
    let plugins = plugin_dir
        .as_deref()
        .map(load_plugin_registry)
        .transpose()?;
    if let Some(mount) = mount {
        let result = prepare_mount(input, reference, &composer, plugins.as_ref())
            .and_then(|session| mount_session(session, mount));
        // Drain even on failure, preserving the original command error.
        let cleanup = finish_mount();
        result?;
        let usage = cleanup?;
        debug!(
            target: "retromount::engine::mount",
            "unmounted native resources leases={} exports={} slots={} bytes={} generations={}",
            usage.leases, usage.exports, usage.slots, usage.bytes, usage.management_slots
        );
        Ok(())
    } else if command == "inspect" {
        inspect(input, json, reference, &composer, plugins.as_ref())
    } else {
        preview(input, reference, &composer, plugins.as_ref())
    }
}

// FUSE can finish after returning EIO but before the cancelled worker has
// released its reservation and the dispatcher has reaped its child. Only the
// standalone CLI owns the whole process. A library mount may have live peers.
fn finish_mount() -> Result<retromount::native::Usage, RetromountError> {
    // Match the final settlement allowance in Session::shutdown. Dispatchers
    // enforce their own cancellation grace and remain responsible for reaping.
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        let usage = retromount::native::host_usage();
        if usage.slots == 0
            && usage.management_slots == 0
            && usage.bytes == 0
            && usage.leases == 0
            && usage.exports == 0
        {
            return Ok(usage);
        }
        if Instant::now() >= deadline {
            return Err(invalid(format!(
                "native mount cleanup timed out: {usage:?}"
            )));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run_configured_views(config_path: &Path, explicit: bool) -> Result<(), RetromountError> {
    debug!("Loading config from: {:?}", config_path);
    let base = config_path.parent().unwrap_or(Path::new("."));
    let config: Vec<ViewConfig> = serde_yaml::from_reader(std::fs::File::open(config_path)?)?;
    info!("Loaded {} view(s) from config", config.len());
    for view in config {
        let reference = presentation_reference_for_view(&view)?.to_owned();
        if let Some(old) = &view.encoder {
            eprintln!("view '{}': legacy encoder setting '{old}' is ignored; use provider_policy for local selection",view.name);
        }
        if !explicit && (!view.provider_roots.is_empty() || view.runtime_limits.is_some()) {
            return Err(invalid(
                "provider_roots and runtime_limits require an explicitly selected --config file",
            ));
        }
        let mut composer = Composer {
            document_base: base.to_path_buf(),
            providers: view.provider_policy,
            budget: view.runtime_limits.unwrap_or_default(),
            ..Default::default()
        };
        composer.discovery.extra_roots = view.provider_roots.iter().map(|p| base.join(p)).collect();
        composer.discovery.catalogue_roots =
            view.catalogue_roots.iter().map(|p| base.join(p)).collect();
        composer.discovery.explicit_only = view.explicit_roots_only;
        composer.context.media = view.media;
        composer.context.platform = view.platform.as_deref().map(platform).transpose()?;
        composer.context.input_format = view.input_format.as_deref().map(key).transpose()?;
        let source = base.join(&view.source);
        info!("View: {}", view.name);
        info!("  Source: {}", source.display());
        info!("  Mount: {}", base.join(view.mount).display());
        info!("  Presentation: {}", reference);
        let (_, trace) = composer.prepare_path(&source, &reference, None)?;
        info!("  Objects: {}", trace.objects.len());
        info!("  Normalized content: {}", trace.normalized.len());
        for content in &trace.normalized {
            log_content_summary(content);
        }
        let mut rendered = Vec::new();
        write_vfs_tree(&mut rendered, &trace.output_vfs)?;
        for line in String::from_utf8_lossy(&rendered).lines() {
            info!("  VFS {}", line);
        }
    }
    Ok(())
}

fn presentation_reference_for_view(view: &ViewConfig) -> Result<&str, RetromountError> {
    match (&view.presentation, &view.presenter) {
        (Some(_), Some(_)) => Err(RetromountError::LoadError(format!(
            "view '{}' defines both 'presentation' and legacy 'presenter'; use only 'presentation'",
            view.name
        ))),
        (Some(presentation), None) => Ok(presentation),
        (None, Some(presenter)) => Ok(presenter),
        (None, None) => Ok("grouped"),
    }
}

fn log_content_summary(content: &NormalizedContent) {
    match content {
        NormalizedContent::Game(game) => {
            info!("  Game:");
            info!("    ID: {}", game.id);
            info!("    Title: {}", game.title);
            info!("    Platform: {}", game.platform);
            info!("    Parts: {}", game.parts.len());

            for part in &game.parts {
                match part {
                    GamePart::Rom(rom) => {
                        info!("    Rom: {} ({} bytes)", rom.source.file_name(), rom.size);
                    }
                    GamePart::Disc(disc) => {
                        info!("    Disc {}: {}", disc.disc_number, disc.source);
                    }
                }
            }
        }
        other => {
            info!("  Content: {:?}", other.kind());
            info!("    ID: {}", other.id());
            info!("    Source: {}", other.source());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view_config(presentation: Option<&str>, presenter: Option<&str>) -> ViewConfig {
        serde_yaml::from_str(&format!(
            r#"
name: test
source: /roms
mount: /mnt/roms
platform: ps2
media: dvd
{}{}
"#,
            presentation
                .map(|value| format!("presentation: {value}\n"))
                .unwrap_or_default(),
            presenter
                .map(|value| format!("presenter: {value}\n"))
                .unwrap_or_default(),
        ))
        .unwrap()
    }

    #[test]
    fn configured_view_prefers_the_presentation_field() {
        let view = view_config(Some("custom.yaml"), None);

        assert_eq!(
            presentation_reference_for_view(&view).unwrap(),
            "custom.yaml"
        );
    }

    #[test]
    fn configured_view_supports_legacy_presenter_and_rejects_both_fields() {
        let legacy = view_config(None, Some("flat"));
        assert_eq!(presentation_reference_for_view(&legacy).unwrap(), "flat");

        let conflicting = view_config(Some("grouped"), Some("flat"));
        assert!(presentation_reference_for_view(&conflicting)
            .unwrap_err()
            .to_string()
            .contains("defines both"));
    }
}
