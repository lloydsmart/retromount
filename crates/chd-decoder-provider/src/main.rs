mod disc;
mod image;
mod reader;
mod source;
use retromount_optical_sidecar::{self as sbi, raw};
use retromount_protocol::native::{
    intake::OriginalSlice,
    optical::{Action, ChdProjection, Result as Outcome},
    serving::{
        brokered::{serve, Call},
        invalid, Kind, Mode, Reply, Request, MAX_READ,
    },
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};
const OP: &str = "retromount.chd-decoder/disc";
struct Sheet {
    leaf: PathBuf,
    siblings: Mutex<sbi::Siblings>,
}
struct Lease {
    source_length: u64,
    geometry: ChdProjection,
    reader: Option<reader::ChdReader>,
}
impl Lease {
    fn read(&mut self, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        let length = self.geometry.length().ok_or_else(invalid)?;
        if count == 0
            || count as usize > MAX_READ
            || offset
                .checked_add(count.into())
                .is_none_or(|end| end > length)
        {
            return Err(invalid());
        }
        if self.reader.is_none() {
            self.reader = Some(reader::ChdReader::open(self.source_length, self.geometry)?);
        }
        let reader = self.reader.as_mut().unwrap();
        let (first, _, stride, start, width) = self.geometry.layout();
        let mut result = vec![0; count as usize];
        let mut done = 0;
        while done < result.len() {
            source::check()?;
            let pos = offset + done as u64;
            let within = pos % width;
            let at = (first + pos / width) * stride + start + within;
            let mut n = result.len() - done;
            if width != stride {
                n = n.min((width - within) as usize);
            }
            if let ChdProjection::RawLogical { mode, .. } = self.geometry {
                let mut sector = [0; 2352];
                if reader.read_at(at - within, &mut sector)? != sector.len() {
                    return Err(invalid());
                }
                let payload = raw::user_offset(&sector, pos / width, mode as u8)?;
                let begin = payload + within as usize;
                result[done..done + n].copy_from_slice(&sector[begin..begin + n]);
            } else if reader.read_at(at, &mut result[done..done + n])? != n {
                return Err(invalid());
            }
            done += n;
        }
        Ok(result)
    }
}
fn window(call: &Call, offset: u64, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        bytes.extend(call.fetch(
            offset.checked_add(bytes.len() as u64).ok_or_else(invalid)?,
            (length - bytes.len()).min(MAX_READ),
        )?);
    }
    Ok(bytes)
}
#[derive(Default)]
struct State {
    discs: Mutex<HashMap<u64, Arc<Sheet>>>,
    leases: Mutex<HashMap<u64, Arc<Mutex<Lease>>>>,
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
            Action::InspectChd {
                operation,
                identity,
                original,
                leaf,
            } => {
                if operation != OP
                    || identity.id.to_string() != "retromount.chd"
                    || identity.major.get() != 1
                    || original.mode != Mode::RandomAccess
                {
                    return Err(invalid());
                }
                let (unit, logical_bytes, media) = disc::inspect(original.length)?;
                let sheet = Arc::new(Sheet {
                    leaf: leaf.member()?,
                    siblings: Mutex::default(),
                });
                let mut discs = self.discs.lock().unwrap();
                if discs.len() >= 16 {
                    return Err(invalid());
                }
                discs.insert(call.request, sheet);
                Ok(Outcome::Chd {
                    disc: call.request,
                    original: OriginalSlice {
                        offer: 0,
                        offset: 0,
                        length: original.length,
                        mode: original.mode,
                    },
                    unit,
                    logical_bytes,
                    media,
                })
            }
            Action::Siblings {
                disc,
                offset,
                names,
                last,
            } => {
                let sheet = self.sheet(disc)?;
                let (end, selected) = sheet.siblings.lock().unwrap().page(
                    &sheet.leaf,
                    offset,
                    names.iter().map(|n| n.member()),
                    last,
                )?;
                Ok(Outcome::Siblings {
                    disc,
                    end,
                    selected,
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
                let selected = sheet.siblings.lock().unwrap().selected(sibling);
                let end = offset
                    .checked_add(length.into())
                    .filter(|e| *e <= source.length)
                    .ok_or_else(invalid)?;
                if !selected || length as usize > MAX_READ {
                    return Err(invalid());
                }
                sbi::validate(source.length, offset, &window(call, 0, length as usize)?)?;
                Ok(Outcome::VerifiedSbi { disc, sibling, end })
            }
            _ => Err(invalid()),
        }
    }
    fn dispatch(&self, call: &Arc<Call>, request: Request) -> io::Result<(Kind, Vec<u8>)> {
        let reply = match request {
            Request::Optical { action } => Reply::Optical {
                outcome: self
                    .optical(call, action)
                    .unwrap_or_else(|e| Outcome::Rejected {
                        unsupported: e.kind() == io::ErrorKind::Unsupported,
                        message: e.to_string(),
                    }),
            },
            Request::OpenChdProjection {
                operation,
                projection,
                source,
            } => {
                if operation != OP || source.mode != Mode::RandomAccess {
                    return Err(invalid());
                }
                let length = projection.length().ok_or_else(invalid)?;
                let mut leases = self.leases.lock().unwrap();
                if leases.len() >= 256 {
                    return Err(invalid());
                }
                leases.insert(
                    call.request,
                    Arc::new(Mutex::new(Lease {
                        source_length: source.length,
                        geometry: projection,
                        reader: None,
                    })),
                );
                Reply::ChdProjectionOpened {
                    projection,
                    dependency: 0,
                    length,
                }
            }
            Request::Read {
                lease,
                offset,
                count,
            } => {
                let reader = self
                    .leases
                    .lock()
                    .unwrap()
                    .get(&lease)
                    .cloned()
                    .ok_or_else(invalid)?;
                let result = reader.lock().unwrap().read(offset, count);
                match result {
                    Ok(bytes) => return Ok((Kind::Bytes, bytes)),
                    Err(error) => {
                        let Some(sector) = error.get_ref().and_then(|e| {
                            e.downcast_ref::<retromount_optical_sidecar::raw::SectorError>()
                        }) else {
                            return Err(error);
                        };
                        Reply::RawSectorError {
                            sector: sector.sector,
                            reason: sector.reason.into(),
                        }
                    }
                }
            }
            Request::ReleaseExport { export } => {
                self.discs
                    .lock()
                    .unwrap()
                    .remove(&export)
                    .ok_or_else(invalid)?;
                Reply::Released
            }
            Request::ReleaseLease { lease } => {
                self.leases
                    .lock()
                    .unwrap()
                    .remove(&lease)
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
            RuntimeOp::ReadValidatedRaw,
            RuntimeOp::DecodeChd,
            RuntimeOp::ChdProjection,
            RuntimeOp::ChdRawLogical,
            RuntimeOp::BrokeredReads,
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
                source::during(call, || state.dispatch(call, request))
            })
        }
        _ => Err(invalid()),
    }
}
