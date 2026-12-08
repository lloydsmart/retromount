use std::fmt;
use std::io;

use serde::Serialize;

use crate::core::content_broker::Access;
use crate::core::reader::Reader;
use crate::core::reader_handle::ReaderHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum InputAccess {
    Sequential,
    RandomAccess,
}

/// Opaque, clonable access to the encoded bytes of one input object.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct InputContent {
    pub size: u64,
    /// Compatibility classification for decoders that require efficient random access.
    pub access: InputAccess,
    mode: Access,
    pub handle: ReaderHandle,
}

impl InputContent {
    pub fn new(size: u64, access: InputAccess, handle: ReaderHandle) -> Self {
        Self::with_mode(
            size,
            match access {
                InputAccess::RandomAccess => Access::RandomAccess,
                InputAccess::Sequential => Access::Sequential,
            },
            handle,
        )
    }

    pub(crate) fn with_mode(size: u64, mode: Access, handle: ReaderHandle) -> Self {
        Self {
            size,
            mode,
            access: match mode {
                Access::Sequential | Access::Replay => InputAccess::Sequential,
                Access::RandomAccess => InputAccess::RandomAccess,
            },
            handle,
        }
    }

    /// Authoritative local read semantics, including offset reads by replay.
    pub fn mode(&self) -> Access {
        self.mode
    }

    pub fn open(&self) -> io::Result<Box<dyn Reader>> {
        self.handle.open()
    }

    pub fn open_random_access(&self) -> io::Result<Box<dyn Reader>> {
        if self.mode != Access::RandomAccess {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "input does not provide efficient random access",
            ));
        }

        self.open()
    }
}

impl fmt::Debug for InputContent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InputContent")
            .field("size", &self.size)
            .field("access", &self.access)
            .field("handle", &self.handle)
            .finish()
    }
}
