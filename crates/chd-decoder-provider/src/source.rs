//! Seekable view of this operation's sole broker offer. A lease stores no callback sender.
use retromount_protocol::native::serving::{brokered::Call, invalid, MAX_READ};
use std::{
    cell::RefCell,
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
};
thread_local! { static ACTIVE: RefCell<Option<Arc<Call>>> = const { RefCell::new(None) }; }

pub fn during<T>(call: &Arc<Call>, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    ACTIVE.set(Some(call.clone()));
    let result = work();
    ACTIVE.take();
    result
}

pub fn check() -> io::Result<()> {
    ACTIVE.with_borrow(|c| c.as_ref().ok_or_else(invalid)?.check())
}

pub struct Source {
    pub length: u64,
    pos: u64,
}
impl Source {
    pub fn new(length: u64) -> Self {
        Self { length, pos: 0 }
    }
}
impl Seek for Source {
    fn seek(&mut self, seek: SeekFrom) -> io::Result<u64> {
        self.pos = match seek {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.length.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        }
        .ok_or_else(invalid)?;
        Ok(self.pos)
    }
}
impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let wanted = self.length.saturating_sub(self.pos).min(buf.len() as u64) as usize;
        // chd 0.4 uses a single Read for uncompressed hunks. Fill across bounded
        // callbacks, including positive short reads from the actual source.
        let mut done = 0;
        while done < wanted {
            let bytes = ACTIVE.with_borrow(|c| {
                c.as_ref()
                    .ok_or_else(invalid)?
                    .fetch(self.pos, (wanted - done).min(MAX_READ))
            })?;
            buf[done..done + bytes.len()].copy_from_slice(&bytes);
            done += bytes.len();
            self.pos += bytes.len() as u64;
        }
        Ok(done)
    }
}
