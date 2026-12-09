//! One bounded directory listing per serving generation. Byte reads stay local to the host.
use retromount_protocol::native::{
    serving::serve_metadata,
    serving::{invalid, Mode, Offer, Reply, Request},
    source::{
        relative_member, Cursor, Entry, NativePath, Page, Query, MAX_NAME_BYTES, MAX_OBJECTS,
        MAX_PAGE,
    },
    write_frame, Advertisement, Control, Descriptor, Limits, RuntimeOp,
};
use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Listing {
    entries: VecDeque<Entry>,
    name_bytes: usize,
}

fn contained(root: &Path, member: &Path) -> io::Result<PathBuf> {
    let path = root.join(member).canonicalize()?;
    if !path.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "filesystem member escapes admitted root",
        ));
    }
    Ok(path)
}

fn metadata(entry: &fs::DirEntry) -> io::Result<Option<fs::Metadata>> {
    match fs::metadata(entry.path()) {
        Ok(meta) => Ok(Some(meta)),
        Err(_) if entry.file_type()?.is_symlink() => Ok(None),
        Err(e) => Err(e),
    }
}

impl Listing {
    fn push(&mut self, member: &Path, backing: Option<Offer>) -> io::Result<()> {
        let member = NativePath::encode(member);
        self.name_bytes += member.encoded_len();
        if self.entries.len() >= MAX_OBJECTS || self.name_bytes > MAX_NAME_BYTES {
            return Err(io::Error::other(
                "filesystem collection exceeds metadata limit",
            ));
        }
        self.entries.push_back(Entry { member, backing });
        Ok(())
    }

    fn file(&mut self, root: &Path, member: &Path) -> io::Result<()> {
        let metadata = fs::metadata(contained(root, member)?)?;
        if !metadata.is_file() {
            return Err(io::Error::other("expected a regular file"));
        }
        self.push(
            member,
            Some(Offer {
                length: metadata.len(),
                mode: Mode::RandomAccess,
            }),
        )
    }

    fn traverse(
        &mut self,
        root: &Path,
        parent: &Path,
        ancestors: &mut Vec<PathBuf>,
    ) -> io::Result<()> {
        for item in fs::read_dir(root.join(parent))? {
            let item = item?;
            let member = parent.join(item.file_name());
            let Some(meta) = metadata(&item)? else {
                continue;
            };
            if meta.is_dir() {
                let directory = contained(root, &member)?;
                if ancestors.contains(&directory) {
                    return Err(io::Error::other("directory ancestor cycle"));
                }
                if ancestors.len() >= 256 {
                    return Err(io::Error::other("directory depth exceeds 256"));
                }
                ancestors.push(directory);
                self.traverse(root, &member, ancestors)?;
                ancestors.pop();
            } else if meta.is_file() {
                self.file(root, &member)?;
            }
        }
        Ok(())
    }

    fn start(query: Query) -> io::Result<Self> {
        let mut list = Self::default();
        match query {
            Query::Enumerate { root, selected } => {
                let root = root.decode()?;
                if let Some(selected) = selected {
                    let member = leaf(&selected)?;
                    list.file(&root, &member)?;
                } else {
                    list.traverse(&root, Path::new(""), &mut vec![root.clone()])?;
                }
            }
            Query::Resolve {
                root,
                from,
                reference,
            } => {
                let from = from.member()?;
                let member =
                    relative_member(from.parent().ok_or_else(invalid)?.into(), &reference)?;
                list.file(&root.decode()?, &member)?;
            }
            Query::Sibling {
                root,
                from,
                leaf: name,
            } => {
                list.file(
                    &root.decode()?,
                    &from.member()?.with_file_name(leaf(&name)?),
                )?;
            }
            Query::Siblings { root, from } => {
                let parent = from.member()?;
                let directory = contained(&root.decode()?, parent.parent().ok_or_else(invalid)?)?;
                for item in fs::read_dir(directory)? {
                    let item = item?;
                    if metadata(&item)?.is_some_and(|meta| meta.is_file()) {
                        list.push(Path::new(&item.file_name()), None)?;
                    }
                }
            }
            Query::Continue { .. } => return Err(invalid()),
        }
        list.entries
            .make_contiguous()
            .sort_unstable_by(|a, b| a.member.cmp(&b.member));
        Ok(list)
    }
}

fn leaf(path: &NativePath) -> io::Result<PathBuf> {
    let path = path.member()?;
    if path.file_name() != Some(path.as_os_str()) {
        return Err(invalid());
    }
    Ok(path)
}

struct Pending {
    namespace: u64,
    cursor: Cursor,
    entries: VecDeque<Entry>,
}

fn page(
    pending: &mut Option<Pending>,
    request: u64,
    namespace: u64,
    query: Query,
    ceiling: usize,
) -> io::Result<Reply> {
    let mut listing = match query {
        Query::Continue { cursor } => {
            let state = pending.take().ok_or_else(invalid)?;
            if state.cursor != cursor || state.namespace != namespace {
                return Err(invalid());
            }
            state
        }
        query => {
            if pending.is_some() {
                return Err(io::Error::other("another enumeration is active"));
            }
            Pending {
                namespace,
                cursor: Cursor {
                    first: request,
                    offset: 0,
                },
                entries: Listing::start(query)?.entries,
            }
        }
    };
    let mut entries = Vec::new();
    // Hex has no JSON escapes. Reserve envelope and maximum numeric widths.
    let mut bytes = 192;
    while let Some(entry) = listing.entries.front() {
        let needed = entry.member.encoded_len() + 100;
        if bytes + needed > ceiling || entries.len() == MAX_PAGE {
            break;
        }
        bytes += needed;
        entries.push(listing.entries.pop_front().unwrap());
    }
    let next = if listing.entries.is_empty() {
        None
    } else {
        if entries.is_empty() {
            return Err(io::Error::other(
                "native member exceeds negotiated source page",
            ));
        }
        listing.cursor.offset += entries.len() as u32;
        let next = listing.cursor;
        *pending = Some(listing);
        Some(next)
    };
    Ok(Reply::SourcePage {
        page: Page {
            namespace,
            entries,
            next,
        },
    })
}

fn main() -> io::Result<()> {
    let provider = Descriptor::parse(include_bytes!("../provider.json"))?.provider;
    let advertisement = Advertisement {
        provider,
        runtime_operations: [RuntimeOp::FilesystemNamespace].into(),
        limits: Limits {
            in_flight: 1,
            ..Limits::HOST
        },
    };
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => write_frame(
            &mut io::stdout().lock(),
            &Control::Advertisement { advertisement },
        ),
        Some("--serve") => {
            let mut pending = None;
            serve_metadata(
                &mut io::stdin().lock(),
                &mut io::stdout().lock(),
                advertisement,
                |request, header, limits, ad| {
                    let Request::Namespace {
                        operation,
                        namespace,
                        query,
                    } = request
                    else {
                        return Err(invalid());
                    };
                    if operation != ad.provider.operations[0].id || namespace == 0 {
                        return Err(invalid());
                    }
                    let result = page(
                        &mut pending,
                        header.request,
                        namespace,
                        query,
                        limits.control_bytes as usize,
                    )
                    .unwrap_or_else(|e| Reply::SourceError {
                        kind: e.kind().into(),
                        message: e.to_string(),
                    });
                    Ok((result, limits.control_bytes as usize))
                },
            )
        }
        _ => Err(io::Error::other("expected --probe or --serve")),
    }
}
