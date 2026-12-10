//! Independent one-track implementation with stage-local fault injection.
use super::*;
use retromount_protocol::native::optical::Action;
use serde_json::{json, Value};

impl Peer {
    fn consume(&self, id: u64, length: u64) -> io::Result<()> {
        let mut offset = 0;
        let mut child = 0;
        while offset < length {
            child += 1;
            let count = (length - offset).min(MAX_READ as u64) as u32;
            let (send, recv) = mpsc::sync_channel(1);
            self.state
                .lock()
                .unwrap()
                .active
                .get_mut(&id)
                .unwrap()
                .callback = Some((child, count, send));
            self.send(
                Kind::Upstream,
                id,
                child,
                serde_json::to_vec(&Upstream {
                    dependency: u8::from(self.case == "denied-chd-inspection"),
                    offset,
                    count,
                })?,
            )?;
            let frame = recv.recv().map_err(|_| invalid())?;
            if frame.header.kind == Kind::UpstreamFailed && self.case == "denied-chd-inspection" {
                self.mark("rejected-callback-returning-success", id)?;
                return Ok(());
            }
            if frame.header.kind != Kind::UpstreamBytes || frame.body.is_empty() {
                return Err(invalid());
            }
            offset += frame.body.len() as u64;
        }
        Ok(())
    }
    pub(super) fn optical(
        &self,
        id: u64,
        action: Action,
        cancel: &AtomicBool,
    ) -> io::Result<(Kind, Vec<u8>)> {
        let fault = self.bundle.join("optical-fault");
        let fault: Value = if fault.is_file() {
            serde_json::from_slice(&std::fs::read(fault)?)?
        } else {
            Value::Null
        };
        let stage = serde_json::to_value(&action)?["stage"]
            .as_str()
            .ok_or_else(invalid)?
            .to_owned();
        if self.case == format!("exit-{stage}") {
            std::process::exit(17);
        }
        let mut reply = match action {
            Action::InspectChd { original, .. } => {
                self.consume(id, 1)?;
                self.state.lock().unwrap().exports.insert(
                    id,
                    Export {
                        length: original.length,
                        mode: original.mode,
                        upstream: None,
                    },
                );
                self.wait("parsed", id, cancel)?;
                let cd = self.bundle.join("fixture-chd-cd").exists();
                let media = if cd {
                    json!({"kind":"cd","tracks":[{"number":1,"format":"audio2352","sectors":4,"file_pregap":1,"declared_pregap":0,"subchannel":"raw"}]})
                } else {
                    json!({"kind":"dvd"})
                };
                json!({"stage":"chd","disc":id,"original":{"offer":0,"offset":0,"length":original.length,"mode":original.mode},"media":media,"unit":if cd {2448} else {2048},"logical_bytes":if cd {9792} else {4096}})
            }
            Action::Parse { original, .. } => {
                self.consume(id, original.length)?;
                self.state.lock().unwrap().exports.insert(
                    id,
                    Export {
                        length: original.length,
                        mode: original.mode,
                        upstream: None,
                    },
                );
                self.wait("parsed", id, cancel)?;
                json!({"stage":"parsed","disc":id,"original":{"offer":0,"offset":0,"length":original.length,"mode":original.mode},"files":1,"search_siblings":true,"title":"Independent","disc_number":1})
            }
            Action::Reference { disc, file } => {
                json!({"stage":"reference","disc":disc,"file":file,"reference":"track.bin","tracks":1})
            }
            Action::Track {
                disc,
                file,
                ordinal,
                source,
            } => {
                json!({"stage":"track","disc":disc,"track":{"file":file,"ordinal":ordinal,"number":1,"format":"mode1_2352","offset":0,"sectors":source.length/2352,"file_pregap":0,"declared_pregap":0,"indexes":[[1,0]]}})
            }
            Action::Siblings {
                disc,
                offset,
                names,
                ..
            } => {
                let selected = names
                    .iter()
                    .position(|name| {
                        name.decode()
                            .is_ok_and(|path| path == Path::new("Game.sbi"))
                    })
                    .map(|n| offset + n as u32);
                json!({"stage":"siblings","disc":disc,"end":offset+names.len() as u32,"selected":selected})
            }
            Action::VerifyRaw {
                disc,
                file,
                ordinal,
                first,
                sectors,
                ..
            } => {
                if self.case != "skip-raw" {
                    self.consume(id, u64::from(sectors) * 2352)?;
                }
                json!({"stage":"verified_raw","disc":disc,"file":file,"ordinal":ordinal,"end":first+u64::from(sectors),"logical":true})
            }
            Action::VerifySbi {
                disc,
                sibling,
                offset,
                length,
                ..
            } => {
                self.consume(id, u64::from(length))?;
                json!({"stage":"verified_sbi","disc":disc,"sibling":sibling,"end":offset+u64::from(length)})
            }
        };
        if fault["stage"] == stage {
            if let Some((parent, key)) = fault["pointer"].as_str().and_then(|p| p.rsplit_once('/'))
            {
                reply.pointer_mut(parent).ok_or_else(invalid)?[key] = fault["value"].clone();
            }
        }
        Ok((
            Kind::Reply,
            serde_json::to_vec(&json!({"result":"optical","outcome":reply}))?,
        ))
    }
}
