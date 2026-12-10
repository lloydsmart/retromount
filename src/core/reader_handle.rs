use std::fmt;
use std::io;
use std::sync::Arc;

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use crate::core::content_broker::GrantBinding;
use crate::core::reader::Reader;
use crate::readers::range_reader::RangeReader;

type ReaderOpener = dyn Fn() -> io::Result<Box<dyn Reader>> + Send + Sync;

#[derive(Clone)]
enum Opener {
    Local(Arc<ReaderOpener>),
    Grant(Arc<GrantBinding>),
    Remote(Arc<crate::native::RemoteExport>),
}

/// A clonable, opaque handle that can open a live random-access reader.
///
/// Runtime behavior stays in process while debug/inspection output exposes
/// only the stable identifier.
#[derive(Clone)]
pub struct ReaderHandle {
    id: Arc<str>,
    open: Opener,
}

impl ReaderHandle {
    pub fn new(
        id: impl Into<Arc<str>>,
        open: impl Fn() -> io::Result<Box<dyn Reader>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            open: Opener::Local(Arc::new(open)),
        }
    }

    pub(crate) fn from_grant(id: impl Into<Arc<str>>, binding: GrantBinding) -> Self {
        Self {
            id: id.into(),
            open: Opener::Grant(Arc::new(binding)),
        }
    }

    pub(crate) fn from_remote(export: Arc<crate::native::RemoteExport>) -> Self {
        Self {
            id: "native-reader".into(),
            open: Opener::Remote(export),
        }
    }

    pub(crate) fn remote(&self) -> Option<&Arc<crate::native::RemoteExport>> {
        match &self.open {
            Opener::Remote(export) => Some(export),
            _ => None,
        }
    }

    pub(crate) fn grant(&self) -> Option<&GrantBinding> {
        match &self.open {
            Opener::Grant(binding) => Some(binding),
            _ => None,
        }
    }

    pub(crate) fn slice(&self, offset: u64, length: u64) -> io::Result<Self> {
        let id = format!("slice:{}:{offset}:{length}", self.id);
        if let Some(binding) = self.grant() {
            return Ok(Self::from_grant(id, binding.slice(offset, length)?));
        }
        let source = self.clone();
        Ok(Self::new(id, move || {
            Ok(Box::new(RangeReader::new(source.open()?, offset, length)?))
        }))
    }

    /// Build an efficient random-access view. The codec receives a fresh,
    /// bounded dependency reader for each open.
    #[cfg(test)]
    pub(crate) fn transform(
        &self,
        id: String,
        length: u64,
        build: impl Fn(Box<dyn Reader>) -> io::Result<Box<dyn Reader>> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        if let Some(binding) = self.grant() {
            return Ok(Self::from_grant(
                id,
                binding.transform(length, Arc::new(build))?,
            ));
        }
        let source = self.clone();
        Ok(Self::new(id, move || build(source.open()?)))
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn open(&self) -> io::Result<Box<dyn Reader>> {
        match &self.open {
            Opener::Local(open) => open(),
            Opener::Grant(binding) => binding.open(),
            Opener::Remote(export) => export.open(export.access),
        }
    }
}

impl fmt::Debug for ReaderHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReaderHandle")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ReaderHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ReaderHandle {}

impl Serialize for ReaderHandle {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("ReaderHandle", 1)?;
        state.serialize_field("id", self.id())?;
        state.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readers::inline_reader::InlineReader;

    #[test]
    fn opens_independent_random_access_readers() {
        let handle = ReaderHandle::new("test:disc", || {
            Ok(Box::new(InlineReader::new(b"disc bytes".to_vec())))
        });

        let mut first = handle.open().unwrap();
        let mut second = handle.open().unwrap();
        let mut first_bytes = [0; 4];
        let mut second_bytes = [0; 5];

        first.read_at(5, &mut first_bytes).unwrap();
        second.read_at(0, &mut second_bytes).unwrap();

        assert_eq!(&first_bytes, b"byte");
        assert_eq!(&second_bytes, b"disc ");
    }

    #[test]
    fn serializes_only_the_stable_identifier() {
        let handle = ReaderHandle::new("test:disc", || Ok(Box::new(InlineReader::new(Vec::new()))));

        assert_eq!(
            serde_json::to_value(handle).unwrap(),
            serde_json::json!({ "id": "test:disc" })
        );
    }
}
