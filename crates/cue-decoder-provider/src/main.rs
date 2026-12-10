mod cue;
mod disc;
mod disc_name;
mod raw;
mod sbi;

use retromount_protocol::native::{
    intake::{OriginalSlice, MAX_NAME},
    optical::{Action, Projection, Result as Outcome, MAX_TEXT, VALIDATION_SECTORS},
    serving::{
        brokered::{serve, Call},
        invalid, Kind, Mode, Reply, Request, MAX_READ,
    },
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const OP: &str = "retromount.cue-decoder/cd";
struct Sheet {
    files: Vec<cue::CueFileEntry>,
    leaf: PathBuf,
    siblings: Mutex<(u32, Option<u32>, bool)>,
}
#[derive(Default)]
struct State {
    discs: Mutex<HashMap<u64, Arc<Sheet>>>,
    leases: Mutex<HashMap<u64, Projection>>,
}
impl State {
    fn sheet(&self, id: u64) -> io::Result<Arc<Sheet>> {
        self.discs
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(invalid)
    }
    fn optical(&self, call: &Call, action: Action) -> io::Result<Outcome> {
        match action {
            Action::Parse {
                operation,
                identity,
                name,
                original,
                leaf,
                require_logical: _,
            } => {
                if operation != OP
                    || identity.id.to_string() != "retromount.cue"
                    || identity.major.get() != 1
                    || name.len() > MAX_NAME
                {
                    return Err(invalid());
                }
                if original.length > MAX_TEXT as u64 {
                    return Err(disc::data("CUE text exceeds metadata limit"));
                }
                let bytes = raw::fetch(call, 0, original.length as usize)?;
                let files = cue::parse_cue(
                    std::str::from_utf8(&bytes)
                        .map_err(|_| disc::data("stream did not contain valid UTF-8"))?,
                )?;
                disc::check(&files)?;
                let count = files.len() as u8;
                let (title, disc_number) = disc_name::parse_disc_info_from_name(
                    Path::new(&name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&name),
                );
                let leaf = leaf.member()?;
                let search_siblings = leaf.file_stem().and_then(|s| s.to_str()).is_some();
                let sheet = Arc::new(Sheet {
                    files,
                    leaf,
                    siblings: Mutex::default(),
                });
                let mut discs = self.discs.lock().unwrap();
                if discs.len() >= 16 {
                    return Err(disc::data("CUE parse capacity exhausted"));
                }
                discs.insert(call.request, sheet);
                Ok(Outcome::Parsed {
                    disc: call.request,
                    original: OriginalSlice {
                        offer: 0,
                        offset: 0,
                        length: original.length,
                        mode: original.mode,
                    },
                    files: count,
                    search_siblings,
                    title,
                    disc_number,
                })
            }
            Action::Reference { disc, file } => {
                let sheet = self.sheet(disc)?;
                let f = sheet.files.get(file as usize).ok_or_else(invalid)?;
                Ok(Outcome::Reference {
                    disc,
                    file,
                    reference: f.path.to_str().ok_or_else(invalid)?.into(),
                    tracks: f.tracks.len() as u8,
                })
            }
            Action::Track {
                disc,
                file,
                ordinal,
                source,
            } => {
                if source.mode != Mode::RandomAccess {
                    return Err(invalid());
                }
                Ok(Outcome::Track {
                    disc,
                    track: disc::track(&self.sheet(disc)?.files, file, ordinal, source.length)?,
                })
            }
            Action::Siblings {
                disc,
                offset,
                names,
                last,
            } => {
                let sheet = self.sheet(disc)?;
                let mut progress = sheet.siblings.lock().unwrap();
                if progress.0 != offset || progress.2 {
                    return Err(invalid());
                }
                for name in names {
                    let index = progress.0;
                    if sbi::matches(&sheet.leaf, &name.member()?)
                        && progress.1.replace(index).is_some()
                    {
                        return Err(disc::data("disc has multiple matching SBI sidecars"));
                    }
                    progress.0 = progress.0.checked_add(1).ok_or_else(invalid)?;
                }
                progress.2 = last;
                Ok(Outcome::Siblings {
                    disc,
                    end: progress.0,
                    selected: if last { progress.1 } else { None },
                })
            }
            Action::VerifySbi {
                disc,
                sibling,
                source,
                offset,
                length,
            } => {
                let sheet = self.sheet(disc)?;
                let (_, selected, complete) = *sheet.siblings.lock().unwrap();
                let end = offset
                    .checked_add(length.into())
                    .filter(|e| *e <= source.length)
                    .ok_or_else(invalid)?;
                if !complete || selected != Some(sibling) || length as usize > MAX_READ {
                    return Err(invalid());
                }
                sbi::validate(
                    source.length,
                    offset,
                    &raw::fetch(call, 0, length as usize)?,
                )?;
                Ok(Outcome::VerifiedSbi { disc, sibling, end })
            }
            Action::VerifyRaw {
                disc,
                file,
                ordinal,
                projection,
                first,
                sectors,
            } => {
                let sheet = self.sheet(disc)?;
                if sheet
                    .files
                    .get(file as usize)
                    .and_then(|f| f.tracks.get(ordinal as usize))
                    .is_none()
                {
                    return Err(invalid());
                }
                let end = first
                    .checked_add(sectors.into())
                    .filter(|e| *e <= projection.playable)
                    .ok_or_else(invalid)?;
                if sectors == 0 || u64::from(sectors) > VALIDATION_SECTORS {
                    return Err(invalid());
                }
                Ok(Outcome::VerifiedRaw {
                    disc,
                    file,
                    ordinal,
                    end,
                    logical: raw::validate(call, projection.mode, first, sectors)?,
                })
            }
        }
    }
    fn dispatch(&self, call: &Call, request: Request) -> io::Result<(Kind, Vec<u8>)> {
        let reply = match request {
            Request::Optical { action } => Reply::Optical {
                outcome: self
                    .optical(call, action)
                    .unwrap_or_else(|e| Outcome::Rejected {
                        unsupported: e.kind() == io::ErrorKind::Unsupported,
                        message: e.to_string(),
                    }),
            },
            Request::OpenProjection {
                operation,
                projection,
                source,
            } => {
                if operation != OP
                    || source.mode != Mode::RandomAccess
                    || projection.playable == 0
                    || projection
                        .pregap
                        .checked_add(projection.playable)
                        .and_then(|n| n.checked_mul(2352))
                        != Some(source.length)
                {
                    return Err(invalid());
                }
                let mut leases = self.leases.lock().unwrap();
                if leases.len() >= 256 {
                    return Err(invalid());
                }
                leases.insert(call.request, projection);
                Reply::ProjectionOpened {
                    projection,
                    dependency: 0,
                    length: projection.playable * 2048,
                }
            }
            Request::Read {
                lease,
                offset,
                count,
            } => {
                let projection = *self
                    .leases
                    .lock()
                    .unwrap()
                    .get(&lease)
                    .ok_or_else(invalid)?;
                return Ok((Kind::Bytes, raw::read(call, projection, offset, count)?));
            }
            Request::ReleaseLease { lease } => {
                self.leases
                    .lock()
                    .unwrap()
                    .remove(&lease)
                    .ok_or_else(invalid)?;
                Reply::Released
            }
            Request::ReleaseExport { export } => {
                self.discs
                    .lock()
                    .unwrap()
                    .remove(&export)
                    .ok_or_else(invalid)?;
                Reply::Released
            }
            _ => return Err(invalid()),
        };
        Ok((Kind::Reply, serde_json::to_vec(&reply)?))
    }
}
fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        limits: Limits::HOST,
        runtime_operations: [
            RuntimeOp::DecodeScopedCd,
            RuntimeOp::BrokeredReads,
            RuntimeOp::RawProjection,
        ]
        .into(),
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => {
            let state = State::default();
            serve(advertisement, move |call, request, _| {
                state.dispatch(call, request)
            })
        }
        _ => Err(invalid()),
    }
}
