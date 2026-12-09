//! Publish the bound encoded object and optional sidecar through indexed slices.
use retromount_protocol::native::{
    artifact::{serve_renders, Backing, ExtentRole, Member, Render, MAX_RENDER_CONTROL},
    contracts::Product,
    serving::{invalid, Mode, Reply},
    write_frame, Advertisement, Control, Descriptor, Limits, Operation, RuntimeOp,
};
use std::io;

fn render(artifact: Render, operations: &[Operation]) -> io::Result<Reply> {
    let op = operations
        .iter()
        .find(|op| op.id == artifact.operation)
        .ok_or_else(invalid)?;
    let r = artifact.reservation;
    if artifact.view != op.signature.input
        || op.signature.output
            != (Product::Representation {
                contract: r.contract,
                shape: r.shape,
            })
        || artifact.inline_utf8
        || artifact.track_set_utf8
        || !artifact.references.is_empty()
        || !(1..=2).contains(&artifact.extents.len())
    {
        return Err(invalid());
    }
    let mut members = Vec::new();
    let mut primary = false;
    let mut sidecar = false;
    for (index, extent) in artifact.extents.into_iter().enumerate() {
        if extent.offer.mode < Mode::Replay {
            return Err(invalid());
        }
        let (key, role, name) = match extent.role {
            ExtentRole::Content {} if !primary => {
                primary = true;
                ("primary", r.primary_role.as_str(), r.primary.clone())
            }
            ExtentRole::Sbi {} if !sidecar => {
                sidecar = true;
                let (stem, _) = r.primary.rsplit_once('.').ok_or_else(invalid)?;
                ("sbi", "sbi", format!("{stem}.sbi"))
            }
            _ => return Err(invalid()),
        };
        members.push(Member {
            key: key.into(),
            name,
            role: role.into(),
            references: vec![],
            backing: Backing::Slice {
                offer: index as u8,
                offset: 0,
                length: extent.offer.length,
            },
        });
    }
    if !primary {
        return Err(invalid());
    }
    Ok(Reply::Rendered { members })
}

fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        runtime_operations: [RuntimeOp::CompleteSet].into(),
        limits: Limits {
            control_bytes: MAX_RENDER_CONTROL as u32,
            in_flight: 1,
        },
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => serve_renders(
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
            advertisement,
            render,
        ),
        _ => Err(io::Error::other("expected --probe or --serve")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_native_content_and_an_optional_sidecar_can_fill_the_reservation() {
        let operations = Descriptor::parse(include_bytes!("../provider.json"))
            .unwrap()
            .provider
            .operations;
        let extent = |kind, length, mode| json!({"role":{"kind":kind}, "offer":{"length":length,"mode":mode}});
        let chd = extent("content", 1u64 << 36, "random_access");
        let sbi = extent("sbi", 18, "replay");
        let request = json!({
            "operation":"retromount.native-chd/set",
            "reservation":{"contract":{"id":"retromount.native-chd","major":1},"shape":"atomic_set",
                           "primary_role":"disc","primary":"Allocated (2).chd","stem":"Allocated (2)"},
            "references":[], "view":{"kind":"native_chd"}, "extents":[sbi, chd]
        });
        let exercise = |value| render(serde_json::from_value(value).unwrap(), &operations);
        let Reply::Rendered { members } = exercise(request.clone()).unwrap() else {
            panic!()
        };
        assert_eq!(
            serde_json::to_value(members).unwrap(),
            json!([
                {"key":"sbi","role":"sbi","name":"Allocated (2).sbi","references":[],
                 "backing":{"kind":"slice","offer":0,"offset":0,"length":18}},
                {"key":"primary","role":"disc","name":"Allocated (2).chd","references":[],
                 "backing":{"kind":"slice","offer":1,"offset":0,"length":1u64<<36}},
            ])
        );
        for (field, value) in [
            ("/extents", json!([])),
            ("/extents", json!([sbi])),
            ("/extents", json!([chd, chd])),
            ("/extents", json!([chd, sbi, sbi])),
            ("/extents/0/offer/mode", json!("sequential")),
            (
                "/extents/0/role",
                json!({"kind":"subchannel","track":1,"raw":true}),
            ),
            ("/view", json!({"kind":"cd_tracks"})),
            ("/reservation/shape", json!("file")),
            ("/reservation/contract/id", json!("retromount.encoded-chd")),
            ("/operation", json!("retromount.other/set")),
            ("/references", json!(["other"])),
        ] {
            let mut invalid = request.clone();
            *invalid.pointer_mut(field).unwrap() = value;
            assert!(exercise(invalid).is_err(), "{field}");
        }
    }
}
