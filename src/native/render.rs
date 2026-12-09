//! Execution authority is constructed by the resolver and never deserialized.
use super::{
    admission, bound_view::Authority, catalogue::Representation, BoundOperation, ExportSpec,
};
use crate::core::{
    content_broker::{Access, OwnedAccount, Publication},
    reader_handle::ReaderHandle,
    vfs::VfsNode,
};
use crate::output::{
    encode::{MaterializedArtifact, MaterializedNamedArtifact},
    materialize::{namespace::portable_component, validate_set},
};
use retromount_protocol::native::{
    artifact::*,
    contracts::{Guarantee, Product, RuntimeOp, Shape},
    serving::{Offer, Reply, Request},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub(crate) struct Execution {
    pub(super) operation: BoundOperation,
    pub(super) authority: std::sync::Arc<Authority>,
}

/// Inspect the actual provisional grant before exposing its backing as a VFS file.
fn live_backing(
    name: &str,
    handle: ReaderHandle,
    minimum: Access,
) -> io::Result<MaterializedArtifact> {
    let grant = handle
        .grant()
        .ok_or_else(|| io::Error::other("live output lacks a broker grant"))?
        .describe_dependency()?;
    if grant.length != 0 && grant.policy.access < minimum {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            if minimum == Access::RandomAccess {
                format!("live file {name:?} requires efficient random access")
            } else {
                format!("live file {name:?} requires offset reads, but its backing is sequential")
            },
        ));
    }
    Ok(MaterializedArtifact::ReaderBacked {
        handle,
        size: grant.length,
    })
}

impl Execution {
    pub fn check_provider(&self) -> io::Result<()> {
        self.operation.instance.process.check()
    }

    pub fn materialize(
        &self,
        account: &OwnedAccount,
        publication: &mut Publication<'_>,
        reservation: &Reservation,
        definition: &Representation,
        set_directory: &str,
    ) -> io::Result<VfsNode> {
        let op = &self.operation.operation;
        if op.signature.output
            != (Product::Representation {
                contract: reservation.contract.clone(),
                shape: reservation.shape,
            })
            || reservation.primary_role != definition.primary_role
        {
            return Err(io::Error::other(
                "reservation differs from selected contract",
            ));
        }
        for (_, input) in &self.authority.extents {
            publication.check_input(input, Some(input.size))?;
        }
        if reservation.shape == Shape::File
            && !op.signature.requires.contains(&RuntimeOp::RenderFile)
        {
            let [(_, input)] = self.authority.extents.as_slice() else {
                return Err(io::Error::other(
                    "reader export requires one content extent",
                ));
            };
            let (caller, grant) = input
                .handle
                .grant()
                .ok_or_else(|| io::Error::other("missing input grant"))?
                .credentials();
            let result = self.operation.export(
                caller,
                ExportSpec {
                    maximum: input.size,
                    access: input.mode(),
                    dependencies: vec![(grant, input.mode())],
                },
            )?;
            let mode = result.mode();
            let bound = account.register(result.handle, result.size, mode)?;
            let backing = live_backing(
                &reservation.primary,
                bound.handle,
                definition.minimum_backing_access(),
            )?;
            return Ok(VfsNode::File(backing.to_vfs_file(&reservation.primary)));
        }
        let instance = self.operation.instance.clone();
        let authority = self.authority.clone();
        let reserved = reservation.clone();
        let operation = op.id.clone();
        let inline_utf8 = op.signature.requires.contains(&RuntimeOp::InlineUtf8);
        let track_set_utf8 = op.signature.requires.contains(&RuntimeOp::TrackSetUtf8);
        let (members, _buffers) = admission::run_with_render_buffers(
            &instance.runtime.clone(),
            &[(instance.generation, instance.limits.in_flight)],
            false,
            track_set_utf8,
            move |ctx| {
                let render = Render {
                    operation,
                    inline_utf8,
                    track_set_utf8,
                    reservation: reserved,
                    view: authority.facts.view.clone(),
                    references: authority.references.clone(),
                    extents: authority
                        .extents
                        .iter()
                        .map(|(role, input)| Extent {
                            role: role.clone(),
                            offer: Offer {
                                length: input.size,
                                mode: input.mode().into(),
                            },
                        })
                        .collect(),
                };
                let (_, frame) = instance.process.call(
                    ctx,
                    Request::Render {
                        artifact: Box::new(render),
                    },
                    |_| Err(io::Error::other("unexpected render callback")),
                )?;
                match serde_json::from_slice(&frame.body)? {
                    Reply::Rendered { members } => Ok(members),
                    _ => Err(io::Error::other("expected rendered members")),
                }
            },
        )?;
        // The aggregate inline budget applies to a native render reply.
        for member in &members {
            if let Backing::InlineUtf8 { text } = &member.backing {
                let allowed = (inline_utf8 && members.len() == 1 && text.len() <= MAX_INLINE_TEXT)
                    || (track_set_utf8
                        && member.role == reservation.primary_role
                        && text.len() <= MAX_TRACK_SET_TEXT);
                if !allowed {
                    return Err(io::Error::other("invalid or oversized inline UTF-8 file"));
                }
            }
        }
        let inline_bytes: usize = members
            .iter()
            .map(|m| match &m.backing {
                Backing::Inline { bytes } => bytes.len(),
                Backing::Slice { .. } | Backing::InlineUtf8 { .. } => 0,
            })
            .sum();
        if inline_bytes > MAX_INLINE {
            return Err(io::Error::other("native render exceeds inline byte budget"));
        }
        validate_structure(
            &self.authority,
            &op.signature.guarantees,
            reservation,
            definition,
            &members,
        )?;
        let files = members
            .into_iter()
            .map(|member| {
                let artifact = match member.backing {
                    Backing::InlineUtf8 { text } => MaterializedArtifact::Inline(text.into_bytes()),
                    Backing::Inline { bytes } => MaterializedArtifact::Inline(bytes),
                    Backing::Slice {
                        offer,
                        offset,
                        length,
                    } => {
                        let (_, input) = self
                            .authority
                            .extents
                            .get(usize::from(offer))
                            .ok_or_else(|| {
                                io::Error::other("member refers to unoffered dependency")
                            })?;
                        live_backing(
                            &member.name,
                            input.handle.slice(offset, length)?,
                            definition.minimum_backing_access(),
                        )?
                    }
                };
                Ok(MaterializedNamedArtifact::new(member.name, artifact))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut set = validate_set(set_directory, &reservation.primary, files)?;
        Ok(match reservation.shape {
            Shape::AtomicSet => VfsNode::Directory(set),
            Shape::File => set.children.pop().expect("one validated primary"),
        })
    }
}

fn validate_structure(
    authority: &Authority,
    guarantees: &BTreeSet<Guarantee>,
    res: &Reservation,
    def: &Representation,
    members: &[Member],
) -> io::Result<()> {
    if members.is_empty()
        || members.len() > MAX_MEMBERS
        || (res.shape == Shape::File && members.len() != 1)
    {
        return Err(io::Error::other("invalid rendered member count"));
    }
    let mut by_key = BTreeSet::new();
    let mut primary = None;
    let mut counts = BTreeMap::new();
    let mut required_refs = BTreeSet::new();
    let mut preserved = BTreeSet::new();
    for m in members {
        if !portable_component(&m.key) || !by_key.insert(&m.key) || !portable_component(&m.name) {
            return Err(io::Error::other(
                "invalid member name or duplicate member key",
            ));
        }
        if m.role == res.primary_role {
            if m.name != res.primary || primary.replace(m).is_some() {
                return Err(io::Error::other("unexpected or duplicate primary"));
            }
        } else {
            let rule = def
                .member_roles
                .get(&m.role)
                .ok_or_else(|| io::Error::other(format!("undeclared member role {:?}", m.role)))?;
            if let Some(suffix) = &rule.suffix {
                if !m.name.rsplit_once('.').is_some_and(|(stem, ext)| {
                    ext == suffix
                        && (!rule.same_stem
                            || Some(stem) == res.primary.rsplit_once('.').map(|(base, _)| base))
                }) {
                    return Err(io::Error::other("invalid secondary member suffix or stem"));
                }
            }
            if !m.references.is_empty() {
                return Err(io::Error::other("only the primary may reference siblings"));
            }
            if rule.referenced_by_primary {
                required_refs.insert(&m.key);
            }
            *counts.entry(&m.role).or_insert(0usize) += 1;
        }
        match &m.backing {
            Backing::Inline { .. } | Backing::InlineUtf8 { .. } => {}
            Backing::Slice {
                offer,
                offset,
                length,
            } => {
                let (_, input) = authority
                    .extents
                    .get(usize::from(*offer))
                    .ok_or_else(|| io::Error::other("unoffered dependency"))?;
                if offset
                    .checked_add(*length)
                    .is_none_or(|end| end > input.size)
                {
                    return Err(io::Error::other("member slice outside offered extent"));
                }
                if *offset == 0 && *length == input.size {
                    preserved.insert(usize::from(*offer));
                }
            }
        }
    }
    let primary = primary.ok_or_else(|| io::Error::other("missing reserved primary"))?;
    if def.primary_is_input || def.complete_extent_set() {
        let mut published = vec![None; authority.extents.len()];
        for member in members {
            let is_primary = member.role == res.primary_role;
            if is_primary && !def.primary_is_input {
                match &member.backing {
                    Backing::Inline { bytes } if !bytes.is_empty() => continue,
                    Backing::InlineUtf8 { text } if !text.is_empty() => continue,
                    _ => return Err(io::Error::other("expected generated set primary")),
                }
            }
            let mismatch = if is_primary {
                "primary must retain the complete offered content extent"
            } else {
                "incorrect or duplicate complete extent binding"
            };
            let Backing::Slice {
                offer,
                offset,
                length,
            } = member.backing
            else {
                return Err(io::Error::other(mismatch));
            };
            let index = usize::from(offer); // Bounds checked above.
            let (role, input) = &authority.extents[index];
            let expected_role = if is_primary {
                matches!(role, ExtentRole::Content {})
            } else {
                def.member_roles[&member.role]
                    .complete_extent
                    .is_some_and(|source| source.matches(role))
            };
            if !expected_role
                || offset != 0
                || length != input.size
                || published[index].replace(member).is_some()
            {
                return Err(io::Error::other(mismatch));
            }
        }
        if published.iter().any(Option::is_none) {
            return Err(io::Error::other("missing complete extent member"));
        }
        let references = published
            .iter()
            .flatten()
            .filter(|m| {
                def.member_roles
                    .get(&m.role)
                    .is_some_and(|r| r.referenced_by_primary)
            })
            .map(|m| &m.key);
        if !references.eq(primary.references.iter()) {
            return Err(io::Error::other("invalid ordered extent relationships"));
        }
    }
    if primary.references.len() != required_refs.len()
        || primary.references.iter().collect::<BTreeSet<_>>() != required_refs
    {
        return Err(io::Error::other("invalid primary relationships"));
    }
    for (role, rule) in &def.member_roles {
        let count = counts.get(role).copied().unwrap_or(0);
        if res.shape == Shape::AtomicSet
            && !(usize::from(rule.min)..=usize::from(rule.max)).contains(&count)
        {
            return Err(io::Error::other(format!(
                "invalid cardinality {count} for role {role}"
            )));
        }
    }
    // For a partition contract the primary's structural reference order must
    // concatenate the complete offered stream exactly once, including the tail.
    if def.member_roles.values().any(|r| r.partitions_input) && res.shape == Shape::AtomicSet {
        let mut cursor = 0;
        let by_key: BTreeMap<_, _> = members.iter().map(|m| (&m.key, m)).collect();
        for key in &primary.references {
            let m = by_key[key];
            if def.member_roles[&m.role].partitions_input {
                let Backing::Slice {
                    offer: 0,
                    offset,
                    length,
                } = m.backing
                else {
                    return Err(io::Error::other(
                        "input partition must be a slice of offer zero",
                    ));
                };
                if offset != cursor {
                    return Err(io::Error::other(
                        "input partition gap, overlap or ordering error",
                    ));
                }
                cursor = offset + length; // Checked against the grant above.
            }
        }
        if cursor != authority.facts.length {
            return Err(io::Error::other("input partition omits tail"));
        }
    }
    for (i, (role, _)) in authority.extents.iter().enumerate() {
        let guarantee = match role {
            ExtentRole::Sbi {} => Guarantee::PreserveSbi,
            ExtentRole::Subchannel { .. } => Guarantee::PreserveSubchannel,
            _ => continue,
        };
        if guarantees.contains(&guarantee) && !preserved.contains(&i) {
            return Err(io::Error::other(format!(
                "missing retained {guarantee:?} extent"
            )));
        }
    }
    Ok(())
}
