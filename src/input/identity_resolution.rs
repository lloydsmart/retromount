//! Resolve what an input is before choosing who will decode it.
use retromount_protocol::native::contracts::{Contract, InputFormatId};
use serde::Serialize;
use std::collections::BTreeSet;

use retromount_protocol::native::intake::BasicKind;
pub use retromount_protocol::native::intake::Strength;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Evidence {
    pub identity: Contract<InputFormatId>,
    pub strength: Strength,
    pub source: String,
    pub observation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<BasicKind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Identified {
    pub identity: Contract<InputFormatId>,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub enum IdentificationError {
    Nonmatch,
    Ambiguous(Vec<Evidence>),
    ConflictingContext {
        context: Contract<InputFormatId>,
        evidence: Vec<Evidence>,
    },
}

/// Context names a locally selected input format. It supplies a hint and can
/// disambiguate agreeing observations at the strongest tier.
pub fn recognize(
    evidence: impl IntoIterator<Item = Evidence>,
    context: Option<&Contract<InputFormatId>>,
) -> Result<Identified, IdentificationError> {
    let mut evidence: Vec<_> = evidence.into_iter().collect();
    let tier = evidence.iter().map(|e| e.strength).max();
    if let Some(identity) = context {
        if let Some(strongest) = tier.filter(|s| *s > Strength::Generic) {
            if !evidence
                .iter()
                .any(|e| e.strength == strongest && &e.identity == identity)
            {
                evidence.sort();
                return Err(IdentificationError::ConflictingContext {
                    context: identity.clone(),
                    evidence,
                });
            }
        }
        evidence.push(Evidence {
            identity: identity.clone(),
            strength: Strength::Hint,
            source: "local context".into(),
            product: None,
            observation: "explicit input format".into(),
        });
    }
    let strongest = evidence
        .iter()
        .map(|e| e.strength)
        .max()
        .ok_or(IdentificationError::Nonmatch)?;

    evidence.sort();
    evidence.dedup();
    let identities: BTreeSet<_> = evidence
        .iter()
        .filter(|e| e.strength == strongest)
        .map(|e| &e.identity)
        .collect();
    let identity = match context {
        Some(id) if identities.contains(id) => id.clone(),
        Some(id) => {
            return Err(IdentificationError::ConflictingContext {
                context: id.clone(),
                evidence,
            })
        }
        None if identities.len() == 1 => (*identities.first().unwrap()).clone(),
        None => {
            return Err(IdentificationError::Ambiguous(
                evidence
                    .into_iter()
                    .filter(|e| e.strength == strongest)
                    .collect(),
            ))
        }
    };
    Ok(Identified { identity, evidence })
}

#[derive(Debug, thiserror::Error)]
#[error("decoder {operation} failed for {identity:?}: {source}")]
pub struct DecodingError {
    pub identity: Contract<InputFormatId>,
    pub operation: String,
    pub source: std::io::Error,
}

impl Identified {
    /// Invoke the selected decoder once, preserving identity on failure.
    pub fn decode_with<T>(
        &self,
        operation: &str,
        decode: impl FnOnce(&Contract<InputFormatId>) -> std::io::Result<T>,
    ) -> Result<T, DecodingError> {
        decode(&self.identity).map_err(|source| DecodingError {
            identity: self.identity.clone(),
            operation: operation.into(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(id: &str, strength: Strength, observation: &str) -> Evidence {
        Evidence {
            identity: Contract {
                id: id.parse().unwrap(),
                major: 1.try_into().unwrap(),
            },
            strength,
            source: "fixture.recognizer/check".into(),
            product: None,
            observation: observation.into(),
        }
    }

    #[test]
    fn strongest_evidence_wins_and_only_matching_context_settles_a_tie() {
        let generic = observed("example.bytes", Strength::Generic, "readable");
        let hint = observed("example.iso", Strength::Hint, "filename");
        let a = observed("example.disc", Strength::Structural, "header");
        let b = observed("example.image", Strength::Structural, "table");
        assert_eq!(recognize([], None), Err(IdentificationError::Nonmatch));
        assert_eq!(
            recognize([generic.clone()], None).unwrap().identity,
            generic.identity
        );
        assert_eq!(
            recognize([generic.clone(), hint.clone()], None)
                .unwrap()
                .identity,
            hint.identity
        );
        assert_eq!(
            recognize([generic.clone()], Some(&hint.identity))
                .unwrap()
                .identity,
            hint.identity
        );
        let observations = [generic, hint.clone(), a.clone()];
        let selected = recognize(observations, None).unwrap();
        assert_eq!(selected.identity, a.identity);
        let err = selected
            .decode_with::<()>("fixture.decoder/decode", |_| {
                Err(std::io::Error::other("truncated block"))
            })
            .unwrap_err();
        assert_eq!(err.identity, a.identity);
        assert!(err.to_string().contains("truncated block"));
        let tied = [b.clone(), a.clone(), hint.clone()];
        let reversed = tied.clone().into_iter().rev();
        assert_eq!(
            recognize(reversed, None),
            Err(IdentificationError::Ambiguous(vec![a.clone(), b.clone()]))
        );
        assert_eq!(
            recognize(tied.clone(), Some(&b.identity)).unwrap().identity,
            b.identity
        );
        assert!(matches!(
            recognize(tied, Some(&hint.identity)),
            Err(IdentificationError::ConflictingContext { .. })
        ));
    }
}
