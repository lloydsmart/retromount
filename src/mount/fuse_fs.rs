use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use fuser::{
    mount, Config, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo,
    InitFlags, KernelConfig, LockOwner, OpenAccMode, OpenFlags, ReplyAttr, ReplyData,
    ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, Request,
};

use crate::core::{reader::Reader, vfs_reader::open_vfs_file};
use crate::error::RetromountError;
use crate::mount::adapter::FilesystemAdapter;
use crate::mount::session::{MountNode, MountNodeKind, MountSession};

const TTL: Duration = Duration::from_secs(1);

type OpenReader = Arc<Mutex<Box<dyn Reader>>>;

#[derive(Default)]
struct OpenFiles {
    last_handle: u64,
    readers: HashMap<(u64, FileHandle), OpenReader>,
}

pub struct RetromountFuseFs {
    session: MountSession,
    open_files: Mutex<OpenFiles>,
}

impl RetromountFuseFs {
    pub fn new(session: MountSession) -> Self {
        Self {
            session,
            open_files: Mutex::default(),
        }
    }

    pub fn config() -> Config {
        Config::default()
    }

    fn file_attr_for_node(&self, node: &MountNode) -> FileAttr {
        let kind = match node.kind {
            MountNodeKind::Directory { .. } => FileType::Directory,
            MountNodeKind::File { .. } => FileType::RegularFile,
        };

        let perm = match kind {
            FileType::Directory => 0o555,
            FileType::RegularFile => 0o444,
            _ => 0o444,
        };

        let size = match &node.kind {
            MountNodeKind::Directory { .. } => 0,
            MountNodeKind::File { file } => file.size,
        };

        FileAttr {
            ino: INodeNo(node.inode),
            size,
            blocks: size.div_ceil(512),
            atime: SystemTime::UNIX_EPOCH,
            mtime: SystemTime::UNIX_EPOCH,
            ctime: SystemTime::UNIX_EPOCH,
            crtime: SystemTime::UNIX_EPOCH,
            kind,
            perm,
            nlink: match kind {
                FileType::Directory => 2,
                _ => 1,
            },
            uid: 0,
            gid: 0,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }

    fn open_file(&self, ino: u64, flags: OpenFlags) -> Result<FileHandle, fuser::Errno> {
        let node = self.session.get(ino).ok_or(fuser::Errno::ENOENT)?;
        let MountNodeKind::File { file } = &node.kind else {
            return Err(fuser::Errno::EISDIR);
        };
        if flags.acc_mode() != OpenAccMode::O_RDONLY {
            return Err(fuser::Errno::EROFS);
        }
        let reader = open_vfs_file(file).map_err(|_| fuser::Errno::EIO)?;
        let mut files = self.open_files.lock().map_err(|_| fuser::Errno::EIO)?;
        files.last_handle = files
            .last_handle
            .checked_add(1)
            .ok_or(fuser::Errno::EMFILE)?;
        let fh = FileHandle(files.last_handle);
        files
            .readers
            .insert((ino, fh), Arc::new(Mutex::new(reader)));
        Ok(fh)
    }

    fn release_file(&self, ino: u64, fh: FileHandle) -> Result<(), fuser::Errno> {
        let reader = self
            .open_files
            .lock()
            .map_err(|_| fuser::Errno::EIO)?
            .readers
            .remove(&(ino, fh));
        reader.map(drop).ok_or(fuser::Errno::EBADF)
    }

    fn read_file_range(
        &self,
        ino: u64,
        fh: FileHandle,
        offset: u64,
        size: u32,
    ) -> Result<Vec<u8>, fuser::Errno> {
        // Release can retire the handle while this admitted read finishes.
        let reader = self
            .open_files
            .lock()
            .map_err(|_| fuser::Errno::EIO)?
            .readers
            .get(&(ino, fh))
            .cloned()
            .ok_or(fuser::Errno::EBADF)?;
        let mut reader = reader.lock().map_err(|_| fuser::Errno::EIO)?;
        let window = u64::from(size).min(reader.len().saturating_sub(offset)) as usize;
        let mut buf = vec![0; window];
        let mut filled = 0;
        while filled < window {
            filled += reader
                .read_at(offset + filled as u64, &mut buf[filled..])
                .map_err(|error| {
                    log::warn!(
                        "read inode {ino} at {} failed: {error}",
                        offset + filled as u64
                    );
                    fuser::Errno::EIO
                })?;
        }
        Ok(buf)
    }
}

impl FilesystemAdapter for RetromountFuseFs {
    fn mount(self, mountpoint: &Path) -> Result<(), RetromountError> {
        let config = Self::config();
        mount(self, mountpoint, &config).map_err(|err| RetromountError::LoadError(err.to_string()))
    }
}

impl Filesystem for RetromountFuseFs {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> io::Result<()> {
        let mmap = InitFlags::FUSE_DIRECT_IO_ALLOW_MMAP;
        let allow_mmap = config.capabilities().contains(mmap);
        if allow_mmap {
            config
                .add_capabilities(mmap)
                .map_err(|_| io::Error::other("failed to negotiate direct I/O mmap"))?;
        }
        log::debug!("FUSE_DIRECT_IO_ALLOW_MMAP negotiated={allow_mmap}");
        Ok(())
    }

    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str() else {
            reply.error(fuser::Errno::ENOENT);
            return;
        };

        let Some(node) = self.session.lookup_child(parent.0, name) else {
            reply.error(fuser::Errno::ENOENT);
            return;
        };

        let attr = self.file_attr_for_node(node);
        reply.entry(&TTL, &attr, Generation(0));
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        let Some(node) = self.session.get(ino.0) else {
            reply.error(fuser::Errno::ENOENT);
            return;
        };

        let attr = self.file_attr_for_node(node);
        reply.attr(&TTL, &attr);
    }

    fn open(
        &self,
        _req: &Request,
        ino: INodeNo,
        flags: OpenFlags,
        _kill_suid_gid: bool,
        reply: ReplyOpen,
    ) {
        match self.open_file(ino.0, flags) {
            Ok(fh) => {
                // Kernel page-cache hits bypass Reader::check_stable and generation retirement.
                let flags = match self.session.file(ino.0).map(|file| &file.backing) {
                    Some(crate::core::vfs::FileBacking::Reader(_)) => FopenFlags::FOPEN_DIRECT_IO,
                    _ => FopenFlags::empty(),
                };
                reply.opened(fh, flags)
            }
            Err(err) => reply.error(err),
        }
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        match self.read_file_range(ino.0, fh, offset, size) {
            Ok(data) => reply.data(&data),
            Err(err) => reply.error(err),
        };
    }

    fn release(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        match self.release_file(ino.0, fh) {
            Ok(()) => reply.ok(),
            Err(err) => reply.error(err),
        }
    }

    fn readdir(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let Some(node) = self.session.get(ino.0) else {
            reply.error(fuser::Errno::ENOENT);
            return;
        };

        let MountNodeKind::Directory { .. } = &node.kind else {
            reply.error(fuser::Errno::ENOENT);
            return;
        };

        let Some(children) = self.session.children(ino.0) else {
            reply.error(fuser::Errno::EIO);
            return;
        };

        let mut entries: Vec<(INodeNo, FileType, String)> = Vec::new();

        entries.push((ino, FileType::Directory, ".".to_string()));

        let parent_inode = node.parent_inode.unwrap_or(ino.0);
        entries.push((INodeNo(parent_inode), FileType::Directory, "..".to_string()));

        for child in children {
            let file_type = match child.kind {
                MountNodeKind::Directory { .. } => FileType::Directory,
                MountNodeKind::File { .. } => FileType::RegularFile,
            };

            entries.push((INodeNo(child.inode), file_type, child.name.clone()));
        }

        for (index, (entry_ino, file_type, name)) in
            entries.into_iter().enumerate().skip(offset as usize)
        {
            let full = reply.add(entry_ino, (index + 1) as u64, file_type, name);
            if full {
                break;
            }
        }

        reply.ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::reader_handle::ReaderHandle;
    use crate::core::vfs::{VfsDirectory, VfsFile, VfsNode};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    const READ_ONLY: OpenFlags = OpenFlags(libc::O_RDONLY);

    const FIXTURE: &[u8] = b"abcdefgh";

    #[derive(Default)]
    struct ReaderCounts {
        opened: AtomicUsize,
        reads_at_drop: Mutex<Vec<usize>>,
    }

    struct CountingReader {
        counts: Arc<ReaderCounts>,
        reads: usize,
        pause: Option<PauseRead>,
    }

    struct PauseRead {
        started: mpsc::Sender<()>,
        resume: Mutex<mpsc::Receiver<()>>,
    }

    impl Reader for CountingReader {
        fn len(&self) -> u64 {
            FIXTURE.len() as u64
        }

        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            if let Some(pause) = self.pause.take() {
                pause.started.send(()).unwrap();
                pause
                    .resume
                    .into_inner()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
            let data = &FIXTURE[offset as usize..];
            let n = data.len().min(buf.len());
            buf[..n].copy_from_slice(&data[..n]);
            Ok(n)
        }
    }

    impl Drop for CountingReader {
        fn drop(&mut self) {
            self.counts.reads_at_drop.lock().unwrap().push(self.reads);
        }
    }

    fn counting_fs(
        size: u64,
        pause_first: Option<PauseRead>,
    ) -> (RetromountFuseFs, u64, Arc<ReaderCounts>) {
        let counts = Arc::new(ReaderCounts::default());
        let factory_counts = counts.clone();
        let pause_first = Mutex::new(pause_first);
        let handle = ReaderHandle::new("test:counting", move || {
            factory_counts.opened.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(CountingReader {
                counts: factory_counts.clone(),
                reads: 0,
                pause: pause_first.lock().unwrap().take(),
            }))
        });
        let root = VfsDirectory::with_children(
            "",
            vec![
                VfsNode::File(VfsFile::reader_backed("disc", size, handle)),
                VfsNode::File(VfsFile::inline("other", vec![0])),
            ],
        );
        let session = MountSession::from_root(&root);
        let ino = session
            .lookup_child(session.root_inode(), "disc")
            .unwrap()
            .inode;
        (RetromountFuseFs::new(session), ino, counts)
    }

    #[test]
    fn repeated_reads_retain_one_reader() {
        let (fs, ino, counts) = counting_fs(FIXTURE.len() as u64, None);
        let fh = fs.open_file(ino, READ_ONLY).unwrap();
        for (offset, size) in [(4, 3), (1, 5), (4, 3)] {
            assert_eq!(
                fs.read_file_range(ino, fh, offset, size).unwrap(),
                &FIXTURE[offset as usize..offset as usize + size as usize]
            );
        }
        assert_eq!(counts.opened.load(Ordering::SeqCst), 1);
        assert!(counts.reads_at_drop.lock().unwrap().is_empty());
        fs.release_file(ino, fh).unwrap();
        assert_eq!(*counts.reads_at_drop.lock().unwrap(), [3]);
    }

    #[test]
    fn two_opens_have_independent_state_and_lifetimes() {
        let (fs, ino, counts) = counting_fs(FIXTURE.len() as u64, None);
        let first = fs.open_file(ino, READ_ONLY).unwrap();
        let second = fs.open_file(ino, READ_ONLY).unwrap();
        assert_ne!(first, second);
        assert_eq!(counts.opened.load(Ordering::SeqCst), 2);
        assert_eq!(fs.read_file_range(ino, first, 4, 3).unwrap(), b"efg");
        assert_eq!(fs.read_file_range(ino, second, 2, 5).unwrap(), b"cdefg");

        let other = fs
            .session
            .lookup_child(fs.session.root_inode(), "other")
            .unwrap()
            .inode;
        for (wrong_ino, wrong_fh) in [(other, first), (ino, FileHandle(0))] {
            assert_eq!(
                fs.read_file_range(wrong_ino, wrong_fh, 0, 1),
                Err(fuser::Errno::EBADF)
            );
            assert_eq!(
                fs.release_file(wrong_ino, wrong_fh),
                Err(fuser::Errno::EBADF)
            );
        }
        fs.release_file(ino, first).unwrap();
        assert_eq!(*counts.reads_at_drop.lock().unwrap(), [1]);
        assert_eq!(
            fs.read_file_range(ino, first, u64::MAX, 0),
            Err(fuser::Errno::EBADF)
        );
        assert_eq!(fs.release_file(ino, first), Err(fuser::Errno::EBADF));
        assert_eq!(fs.read_file_range(ino, second, 0, 3).unwrap(), b"abc");
        drop(fs); // Session ended without a release for the second open.
        assert_eq!(*counts.reads_at_drop.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn failed_opens_leave_no_handle_or_reader() {
        let (fs, ino, counts) = counting_fs(FIXTURE.len() as u64 + 1, None);
        assert_eq!(
            fs.open_file(fs.session.root_inode(), READ_ONLY),
            Err(fuser::Errno::EISDIR)
        );
        assert_eq!(fs.open_file(u64::MAX, READ_ONLY), Err(fuser::Errno::ENOENT));
        for flags in [libc::O_RDWR, libc::O_WRONLY] {
            assert_eq!(
                fs.open_file(ino, OpenFlags(flags)),
                Err(fuser::Errno::EROFS)
            );
        }
        assert_eq!(counts.opened.load(Ordering::SeqCst), 0);
        assert_eq!(fs.open_file(ino, READ_ONLY), Err(fuser::Errno::EIO));
        assert_eq!(counts.opened.load(Ordering::SeqCst), 1);
        assert_eq!(*counts.reads_at_drop.lock().unwrap(), [0]);
        assert!(fs.open_files.lock().unwrap().readers.is_empty());
    }

    #[test]
    fn an_in_flight_read_survives_release_and_allows_an_independent_open() {
        let (started, entered) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let pause = PauseRead {
            started,
            resume: Mutex::new(paused),
        };
        let (fs, ino, counts) = counting_fs(FIXTURE.len() as u64, Some(pause));
        let first = fs.open_file(ino, READ_ONLY).unwrap();
        std::thread::scope(|scope| {
            let read = scope.spawn(|| fs.read_file_range(ino, first, 4, 4));
            entered.recv_timeout(Duration::from_secs(5)).unwrap();
            fs.release_file(ino, first).unwrap();
            assert!(counts.reads_at_drop.lock().unwrap().is_empty());
            assert_eq!(
                fs.read_file_range(ino, first, 0, 1),
                Err(fuser::Errno::EBADF)
            );
            let second = fs.open_file(ino, READ_ONLY).unwrap();
            assert_ne!(first, second);
            assert_eq!(fs.read_file_range(ino, second, 2, 3).unwrap(), b"cde");
            fs.release_file(ino, second).unwrap();
            assert_eq!(*counts.reads_at_drop.lock().unwrap(), [1]);
            resume.send(()).unwrap();
            assert_eq!(read.join().unwrap().unwrap(), b"efgh");
        });
        assert_eq!(counts.opened.load(Ordering::SeqCst), 2);
        assert_eq!(*counts.reads_at_drop.lock().unwrap(), [1, 1]);
    }

    fn inline_session() -> (MountSession, u64) {
        let root = VfsDirectory::with_children(
            "",
            vec![VfsNode::File(VfsFile::inline(
                "playlist.m3u",
                b"disc1.cue\ndisc2.cue\n".to_vec(),
            ))],
        );

        let session = MountSession::from_root(&root);
        let inode = session
            .lookup_child(session.root_inode(), "playlist.m3u")
            .expect("expected inline file")
            .inode;

        (session, inode)
    }

    #[test]
    fn read_file_range_fills_only_the_published_window() {
        struct ChunkedReader;
        impl Reader for ChunkedReader {
            fn len(&self) -> u64 {
                8
            }

            fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                let data = b"abcdef".get(offset as usize..).unwrap_or_default();
                let count = 2.min(buf.len()).min(data.len());
                buf[..count].copy_from_slice(&data[..count]);
                Ok(count)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        std::fs::write(&path, b"abcdef").unwrap();
        let source = crate::core::source::SourceRef::new(path.to_str().unwrap());
        let mut inline = VfsFile::inline("inline", b"abcdef".to_vec());
        inline.size = 5;
        let handle = ReaderHandle::new("test:chunked", || Ok(Box::new(ChunkedReader)));
        let root = VfsDirectory::with_children(
            "",
            vec![
                VfsNode::File(inline),
                VfsNode::File(VfsFile::source_backed("source", 5, source)),
                VfsNode::File(VfsFile::reader_backed("bounded", 5, handle.clone())),
                VfsNode::File(VfsFile::reader_backed("truncated", 8, handle)),
            ],
        );
        let fs = RetromountFuseFs::new(MountSession::from_root(&root));
        let inode = |name| {
            fs.session
                .lookup_child(fs.session.root_inode(), name)
                .unwrap()
                .inode
        };
        for name in ["inline", "source", "bounded"] {
            let ino = inode(name);
            let fh = fs.open_file(ino, READ_ONLY).unwrap();
            assert_eq!(fs.read_file_range(ino, fh, 1, 8).unwrap(), b"bcde");
            let tail = fs.read_file_range(ino, fh, 4, 65536).unwrap();
            assert_eq!(tail, b"e");
            assert_eq!(tail.capacity(), 1);
            assert!(fs.read_file_range(ino, fh, 1, 0).unwrap().is_empty());
            for offset in [5, 6, u64::MAX] {
                assert!(fs
                    .read_file_range(ino, fh, offset, u32::MAX)
                    .unwrap()
                    .is_empty());
            }
        }
        let truncated = inode("truncated");
        let fh = fs.open_file(truncated, READ_ONLY).unwrap();
        assert_eq!(
            fs.read_file_range(truncated, fh, 3, 5),
            Err(fuser::Errno::EIO)
        );
    }

    #[test]
    fn read_file_range_reads_full_inline_file() {
        let (session, ino) = inline_session();
        let fs = RetromountFuseFs::new(session);

        let fh = fs.open_file(ino, READ_ONLY).unwrap();
        let data = fs
            .read_file_range(ino, fh, 0, 1024)
            .expect("expected read to succeed");

        assert_eq!(data, b"disc1.cue\ndisc2.cue\n");
    }

    #[test]
    fn read_file_range_reads_partial_inline_file() {
        let (session, ino) = inline_session();
        let fs = RetromountFuseFs::new(session);

        let fh = fs.open_file(ino, READ_ONLY).unwrap();
        let data = fs
            .read_file_range(ino, fh, 5, 8)
            .expect("expected partial read to succeed");

        assert_eq!(data, b".cue\ndis");
    }

    #[test]
    fn read_file_range_returns_empty_at_eof() {
        let (session, ino) = inline_session();
        let fs = RetromountFuseFs::new(session);

        let fh = fs.open_file(ino, READ_ONLY).unwrap();
        let data = fs
            .read_file_range(ino, fh, 20, 16)
            .expect("expected eof read to succeed");

        assert!(data.is_empty());
    }

    #[test]
    fn read_file_range_returns_error_for_directory_inode() {
        let (session, ino) = inline_session();
        let fs = RetromountFuseFs::new(session);

        let fh = fs.open_file(ino, READ_ONLY).unwrap();
        let result = fs.read_file_range(fs.session.root_inode(), fh, 0, 16);

        assert!(result.is_err(), "expected directory read to fail");
    }

    #[test]
    fn file_attr_uses_backing_file_size() {
        let (session, ino) = inline_session();
        let fs = RetromountFuseFs::new(session);

        let node = fs.session.get(ino).expect("expected mounted node");
        let attr = fs.file_attr_for_node(node);

        assert_eq!(attr.size, b"disc1.cue\ndisc2.cue\n".len() as u64);
        assert_eq!(attr.kind, FileType::RegularFile);
    }
}
