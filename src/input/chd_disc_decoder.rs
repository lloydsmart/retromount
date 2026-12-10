//! Standalone entry point using the same native recognition and decoder contract as preparation.
use crate::{
    core::{
        content::DecodedContent, source::SourceObject, source_resolver::namespace::Preparation,
    },
    engine::components::{key, Composer},
    input::{decode::InputDecoder, identify::InputIdentity},
};
use std::{io, sync::Arc};

#[derive(Debug, Default)]
pub struct ChdDiscDecoder;
impl ChdDiscDecoder {
    pub fn new() -> Self {
        Self
    }
}
impl InputDecoder for ChdDiscDecoder {
    fn supports(&self, identity: &InputIdentity) -> bool {
        matches!(identity, InputIdentity::ChdDisc)
    }
    fn decode(
        &self,
        object: &SourceObject,
        identity: &InputIdentity,
    ) -> io::Result<Vec<DecodedContent>> {
        if !self.supports(identity) {
            return Ok(vec![]);
        }
        let composer = Composer::default();
        let inventory = composer.inventory()?;
        let mut session = composer.session(&inventory, None)?;
        let mut input = object.clone();
        let preparation = Preparation::new()?;
        let needs_admission = input.content.handle.grant().is_none();
        if needs_admission {
            preparation.admit(&mut input)?;
        } else {
            input.namespace.scope_companions(&preparation)?;
        }
        session.use_input_runtime(&input.content)?;
        let recognition = session.identify(&input, Some(&key("chd")?))?;
        let (binding, mut disc) = session.chd_decode(&input, &recognition.identified)?;
        let mut publication = preparation.account.publication();
        if let Some(cd) = &mut disc.cd_disc {
            for t in &mut cd.tracks {
                t.encoded_content =
                    publication.adopt(&t.encoded_content, t.encoded_len().unwrap())?;
                if let Some(sub) = &mut t.subchannel_content {
                    *sub = publication.adopt(sub, t.sector_count * 96)?;
                }
            }
            if let Some(sbi) = &mut cd.sbi {
                sbi.content = publication.adopt(&sbi.content, sbi.size)?;
            }
        }
        if let Some(dvd) = &mut disc.logical_disc {
            dvd.content = publication.adopt(&dvd.content, dvd.byte_len().unwrap())?;
        }
        if needs_admission {
            let binding = disc.native_chd.as_ref().unwrap().adopt(&mut publication)?;
            disc.original = Some(binding.content().clone());
            disc.native_chd = Some(Arc::new(binding));
        }
        publication.check_providers()?;
        preparation.check_sources()?;
        for required in recognition.bindings.iter().chain([&binding]) {
            session.check_binding(required)?;
        }
        Ok(vec![DecodedContent::Disc(disc)])
    }
}
