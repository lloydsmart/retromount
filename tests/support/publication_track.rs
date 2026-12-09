//! A live set member for the legacy plan-builder's adoption/rollback tests.
use retromount::{
    core::{
        cd::{CdDisc, CdIndex, CdSectorFormat, CdTrack, CdTrackKind},
        reader_handle::ReaderHandle,
        source::SourceRef,
    },
    output::{
        capabilities::{CapabilityRequirements, ContentType, Format},
        plan::*,
    },
};

pub fn live_track(id: ArtifactId, content: ReaderHandle) -> PlanEntry {
    let track = CdTrack {
        number: 1,
        sector_format: CdSectorFormat::Mode1_2048,
        kind: CdTrackKind::Data,
        sector_count: 1,
        source: SourceRef::new("fixture-track"),
        source_offset: 0,
        encoded_content: content,
        logical_content: None,
        subchannel_content: None,
        subchannel_format: None,
        indexes: vec![CdIndex {
            number: 1,
            sector: 0,
        }],
        declared_pregap_sectors: 0,
        file_backed_pregap_sectors: 0,
    };
    PlanEntry::ArtifactSet(PlanArtifactSet::new(
        "Track",
        "Track",
        "cue",
        ArtifactRequest::new(
            id,
            PlannedArtifactKind::ContentBacked(ContentArtifact::CdDisc(CdDisc {
                tracks: vec![track],
                sbi: None,
            })),
            CapabilityRequirements::new(ContentType::Disc).with_format(Format::CueBin),
        ),
    ))
}
