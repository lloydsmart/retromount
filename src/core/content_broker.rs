//! Local content and reader leases owned by one host session.
//!
//! The host keeps the broker and the authenticated recipient contexts. A
//! recipient ID can address a delegation. Only the context can exercise it.
//! Content IDs identify byte views for comparison. Source paths, artifact IDs
//! and serialized reader display names are never grant lookup keys.
//!
//! # Ownership and retirement
//!
//! A registration issues the first grant. An alias or delegation retains the
//! same immutable view. A slice gets a new identity and retains the original
//! backing and its validated byte window. Each lease retains its view and one
//! independent mutable reader. The last owner releases the backing factory.
//!
//! Revoking a grant closes that route for new opens and derivations. Existing
//! leases and independently issued grants keep their ownership. Releasing a
//! lease prevents further reads through its ID. A read admitted before release
//! or shutdown can finish with its retained reader. Shutdown retires every
//! account in one step. A late backing open must revalidate before publication.
//!
//! # Local integration
//!
//! At registration the host declares the backing's actual access. Loose files
//! and stored ZIP members support efficient random access. Compressed ZIP
//! members support offset reads by replay. A generic legacy
//! [`InputAccess::Sequential`] alone promises only sequential access.
//! [`ContentBroker::input_content`] maps replay and sequential grants to that
//! legacy value, so only efficient random access passes optical admission.
//!
//! C2 can register resolved namespace objects at the source resolver, associate
//! a verified native representation with its grant, and delegate the adopted
//! views to a mount recipient during materialization. A reader-backed VFS file
//! then opens a lease through its existing [`ReaderHandle`]. The mount must own
//! the adopted grants and session for the lifetime of the published files.

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use super::input_content::{InputAccess, InputContent};
use super::reader::Reader;
use super::reader_handle::ReaderHandle;
use crate::readers::inline_reader::InlineReader;
use crate::readers::range_reader::{check_range, RangeReader};

pub const MAX_GENERATED_BYTES: usize = 64 * 1024;

// Never reuse a name, including in a later broker generation. Authority comes
// from lookup in the live recipient's account, independently of this number.
fn next_id() -> io::Result<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| io::Error::other("broker identifiers exhausted"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RecipientId(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentId(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GrantId(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LeaseId(u64);

/// Ordered by the strongest read mode the caller may request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    /// In-range, nonempty reads advance from zero by the actual bytes returned.
    Sequential,
    /// Arbitrary offsets are supported and may require replaying a prefix.
    Replay,
    /// Arbitrary offsets can be served efficiently.
    RandomAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantPolicy {
    pub access: Access,
    pub open: bool,
    pub derive: bool,
    pub delegate: bool,
}

impl GrantPolicy {
    fn permits(self, requested: Self) -> bool {
        requested.access <= self.access
            && (!requested.open || self.open)
            && (!requested.derive || self.derive)
            && (!requested.delegate || self.delegate)
    }

    fn check_open(self, access: Access) -> io::Result<()> {
        if !self.open {
            return Err(denied());
        }
        if access > self.access {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "read mode exceeds grant",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantInfo {
    pub content: ContentId,
    pub length: u64,
    pub policy: GrantPolicy,
}

struct Backing {
    factory: ReaderHandle,
    length: u64,
    access: Access,
}

// A slice retains its root backing directly. Checking each immediate parent
// before flattening keeps the narrower authority without a recursive open/drop.
struct Content {
    id: ContentId,
    backing: Arc<Backing>,
    offset: u64,
    length: u64,
}

impl Content {
    fn open(&self) -> io::Result<RangeReader> {
        let mut root = RangeReader::new(self.backing.factory.open()?, 0, self.backing.length)?;
        if self.offset == 0 && self.length == root.len() {
            return Ok(root);
        }
        if self.backing.access == Access::Sequential && self.length != 0 && self.offset != 0 {
            // A sequential factory may only accept contiguous reads. Position
            // this independent reader at the slice start with bounded storage.
            let mut scratch = [0; 8192];
            let mut position = 0;
            while position < self.offset {
                let count = (self.offset - position).min(scratch.len() as u64) as usize;
                position += root.read_at(position, &mut scratch[..count])? as u64;
            }
        }
        RangeReader::new(Box::new(root), self.offset, self.length)
    }

    fn slice(&self, offset: u64, length: u64) -> io::Result<Self> {
        check_range(offset, length, self.length)?;
        let start = self.offset.checked_add(offset).ok_or_else(|| {
            io::Error::new(
                ErrorKind::InvalidInput,
                "slice start overflows backing offset",
            )
        })?;
        Ok(Self {
            id: ContentId(next_id()?),
            backing: self.backing.clone(),
            offset: start,
            length,
        })
    }
}

struct Grant {
    content: Arc<Content>,
    policy: GrantPolicy,
}

struct OpenReader {
    reader: RangeReader,
    next_sequential_offset: Option<u64>,
    _content: Arc<Content>,
}

impl OpenReader {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(next) = self.next_sequential_offset {
            if !buf.is_empty() && offset < self.reader.len() && offset != next {
                return Err(io::Error::new(ErrorKind::Unsupported, "nonsequential read"));
            }
        }
        let count = self.reader.read_at(offset, buf)?;
        if count != 0 && self.next_sequential_offset.is_some() {
            // RangeReader bounded count to the remaining extent.
            self.next_sequential_offset = Some(offset + count as u64);
        }
        Ok(count)
    }
}

#[derive(Default)]
struct Account {
    grants: HashMap<GrantId, Grant>,
    leases: HashMap<LeaseId, Arc<Mutex<OpenReader>>>,
}

impl Account {
    fn grant(&self, id: GrantId) -> io::Result<&Grant> {
        self.grants.get(&id).ok_or_else(denied)
    }

    fn issue(&mut self, content: &Arc<Content>, policy: GrantPolicy) -> io::Result<GrantId> {
        let id = GrantId(next_id()?);
        self.grants.insert(
            id,
            Grant {
                content: content.clone(),
                policy,
            },
        );
        Ok(id)
    }
}

fn denied() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, "content authority denied")
}

fn retired() -> io::Error {
    io::Error::new(ErrorKind::NotConnected, "content broker session ended")
}

type Accounts = HashMap<RecipientId, Account>;

struct Session(Mutex<Option<Accounts>>);

impl Session {
    fn with<T>(&self, f: impl FnOnce(&mut Accounts) -> io::Result<T>) -> io::Result<T> {
        let mut state = self.0.lock().expect("broker registry poisoned");
        f(state.as_mut().ok_or_else(retired)?)
    }
}

/// Trusted host entry point. Dropping or shutting it down retires this generation.
pub struct ContentBroker {
    session: Arc<Session>,
}

impl Default for ContentBroker {
    fn default() -> Self {
        Self {
            session: Arc::new(Session(Mutex::new(Some(Accounts::new())))),
        }
    }
}

impl ContentBroker {
    pub fn recipient(&self) -> io::Result<Recipient> {
        let id = RecipientId(next_id()?);
        self.session.with(|accounts| {
            accounts.insert(id, Account::default());
            Ok(())
        })?;
        Ok(self.context(id))
    }

    fn context(&self, id: RecipientId) -> Recipient {
        Recipient {
            session: Arc::downgrade(&self.session),
            id,
        }
    }

    /// The trusted factory promises an independent reader on each open.
    /// Its declared extent and access bound the first grant and all later views.
    pub fn register_reader(
        &self,
        recipient: RecipientId,
        factory: ReaderHandle,
        length: u64,
        access: Access,
        policy: GrantPolicy,
    ) -> io::Result<GrantId> {
        if policy.access > access {
            return Err(denied());
        }
        let content = Arc::new(Content {
            id: ContentId(next_id()?),
            backing: Arc::new(Backing {
                factory,
                length,
                access,
            }),
            offset: 0,
            length,
        });
        self.context(recipient)
            .with_account(|account| account.issue(&content, policy))
    }

    pub fn register_generated(
        &self,
        recipient: RecipientId,
        bytes: &[u8],
        policy: GrantPolicy,
    ) -> io::Result<GrantId> {
        if bytes.len() > MAX_GENERATED_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "generated content exceeds size limit",
            ));
        }
        let reader = InlineReader::new(bytes.to_vec());
        let factory = ReaderHandle::new("generated", move || Ok(Box::new(reader.clone())));
        self.register_reader(
            recipient,
            factory,
            bytes.len() as u64,
            Access::RandomAccess,
            policy,
        )
    }

    /// Bind a grant to the existing host input/VFS interfaces. Each factory
    /// call checks the grant again and each returned Reader releases on drop.
    pub fn input_content(
        &self,
        recipient: RecipientId,
        grant: GrantId,
    ) -> io::Result<InputContent> {
        let caller = self.context(recipient);
        let info = caller.describe(grant)?;
        let access = info.policy.access;
        info.policy.check_open(access)?;
        let legacy_access = match access {
            Access::Sequential | Access::Replay => InputAccess::Sequential,
            Access::RandomAccess => InputAccess::RandomAccess,
        };
        let handle = ReaderHandle::new(format!("broker:{}", grant.0), move || {
            let lease = caller.open(grant, access)?;
            Ok(Box::new(LeaseReader {
                caller: caller.clone(),
                lease,
                length: info.length,
            }))
        });
        Ok(InputContent::new(info.length, legacy_access, handle))
    }

    pub fn shutdown(&self) {
        let accounts = self
            .session
            .0
            .lock()
            .expect("broker registry poisoned")
            .take();
        drop(accounts);
    }
}

impl Drop for ContentBroker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Bound by the host to one recipient in one session. Copies share that scope.
#[derive(Clone)]
pub struct Recipient {
    session: Weak<Session>,
    id: RecipientId,
}

impl Recipient {
    pub fn id(&self) -> RecipientId {
        self.id
    }

    fn with_account<T>(&self, f: impl FnOnce(&mut Account) -> io::Result<T>) -> io::Result<T> {
        self.session
            .upgrade()
            .ok_or_else(retired)?
            .with(|accounts| f(accounts.get_mut(&self.id).ok_or_else(denied)?))
    }

    pub fn describe(&self, id: GrantId) -> io::Result<GrantInfo> {
        self.with_account(|account| {
            let grant = account.grant(id)?;
            Ok(GrantInfo {
                content: grant.content.id,
                length: grant.content.length,
                policy: grant.policy,
            })
        })
    }

    pub fn delegate(
        &self,
        id: GrantId,
        recipient: RecipientId,
        policy: GrantPolicy,
    ) -> io::Result<GrantId> {
        self.session
            .upgrade()
            .ok_or_else(retired)?
            .with(|accounts| {
                let grant = accounts.get(&self.id).ok_or_else(denied)?.grant(id)?;
                if !grant.policy.delegate || !grant.policy.permits(policy) {
                    return Err(denied());
                }
                let content = grant.content.clone();
                accounts
                    .get_mut(&recipient)
                    .ok_or_else(denied)?
                    .issue(&content, policy)
            })
    }

    pub fn alias(&self, id: GrantId, policy: GrantPolicy) -> io::Result<GrantId> {
        self.derive(id, policy, None)
    }

    pub fn slice(
        &self,
        id: GrantId,
        offset: u64,
        length: u64,
        policy: GrantPolicy,
    ) -> io::Result<GrantId> {
        self.derive(id, policy, Some((offset, length)))
    }

    fn derive(
        &self,
        id: GrantId,
        policy: GrantPolicy,
        range: Option<(u64, u64)>,
    ) -> io::Result<GrantId> {
        self.with_account(|account| {
            let grant = account.grant(id)?;
            if !grant.policy.derive || !grant.policy.permits(policy) {
                return Err(denied());
            }
            let content = match range {
                Some((offset, length)) => Arc::new(grant.content.slice(offset, length)?),
                None => grant.content.clone(),
            };
            account.issue(&content, policy)
        })
    }

    pub fn revoke(&self, id: GrantId) -> io::Result<()> {
        let grant = self.with_account(|account| account.grants.remove(&id).ok_or_else(denied))?;
        drop(grant);
        Ok(())
    }

    /// Open in the requested mode. Selecting sequential access restricts this
    /// lease to contiguous reads even when its backing can seek.
    pub fn open(&self, id: GrantId, access: Access) -> io::Result<LeaseId> {
        let content = self.with_account(|account| {
            let grant = account.grant(id)?;
            grant.policy.check_open(access)?;
            Ok(grant.content.clone())
        })?;
        let reader = Arc::new(Mutex::new(OpenReader {
            reader: content.open()?,
            next_sequential_offset: (access == Access::Sequential).then_some(0),
            _content: content,
        }));
        // Opens may block or re-enter the broker. Publish only if the same
        // immutable grant is still live when the backing open finishes.
        self.with_account(|account| {
            account.grant(id)?;
            let lease = LeaseId(next_id()?);
            account.leases.insert(lease, reader.clone());
            Ok(lease)
        })
    }

    pub fn read_at(&self, id: LeaseId, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let reader =
            self.with_account(|account| account.leases.get(&id).cloned().ok_or_else(denied))?;
        let mut reader = reader
            .lock()
            .map_err(|_| io::Error::other("broker reader poisoned"))?;
        reader.read_at(offset, buf)
    }

    pub fn release(&self, id: LeaseId) -> io::Result<()> {
        let reader = self.with_account(|account| account.leases.remove(&id).ok_or_else(denied))?;
        drop(reader);
        Ok(())
    }
}

struct LeaseReader {
    caller: Recipient,
    lease: LeaseId,
    length: u64,
}

impl Reader for LeaseReader {
    fn len(&self) -> u64 {
        self.length
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.caller.read_at(self.lease, offset, buf)
    }
}

impl Drop for LeaseReader {
    fn drop(&mut self) {
        let _ = self.caller.release(self.lease);
    }
}

#[cfg(test)]
mod tests;
