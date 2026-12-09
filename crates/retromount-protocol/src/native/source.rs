//! Filesystem namespace protocol. Native path octets are lowercase hex so a
//! Unix non-UTF-8 name or an unpaired Windows surrogate round trips exactly.
use super::serving::{invalid, Offer};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io,
    path::{Component, Path, PathBuf},
};

pub const MAX_PAGE: usize = 64;
pub const MAX_OBJECTS: usize = 131072;
pub const MAX_NAME_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NativePath(String);

impl NativePath {
    pub fn encode(path: &Path) -> Self {
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::ffi::OsStrExt;
            path.as_os_str().as_bytes().iter().copied()
        };
        #[cfg(windows)]
        let bytes = {
            use std::os::windows::ffi::OsStrExt;
            path.as_os_str().encode_wide().flat_map(u16::to_le_bytes)
        };
        const HEX: &[u8] = b"0123456789abcdef";
        let mut out = String::new();
        for b in bytes {
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        }
        Self(out)
    }

    pub fn encoded_len(&self) -> usize {
        self.0.len()
    }

    pub fn decode(&self) -> io::Result<PathBuf> {
        let digit = |x| match x {
            b'0'..=b'9' => Ok(x - b'0'),
            b'a'..=b'f' => Ok(x - b'a' + 10),
            _ => Err(invalid()),
        };
        let (pairs, remainder) = self.0.as_bytes().as_chunks::<2>();
        if pairs.is_empty() || !remainder.is_empty() {
            return Err(invalid());
        }
        let bytes = pairs
            .iter()
            .map(|b| Ok(digit(b[0])? * 16 + digit(b[1])?))
            .collect::<io::Result<Vec<_>>>()?;
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            if bytes.contains(&0) {
                return Err(invalid());
            }
            OsString::from_vec(bytes)
        };
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            let (pairs, remainder) = bytes.as_chunks::<2>();
            if !remainder.is_empty() {
                return Err(invalid());
            }
            let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
            if units.contains(&0) {
                return Err(invalid());
            }
            OsString::from_wide(&units)
        };
        Ok(name.into())
    }

    pub fn member(&self) -> io::Result<PathBuf> {
        let path = self.decode()?;
        let mut normalized = PathBuf::new();
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(invalid());
            };
            // A component must remain a leaf when joined independently.
            if Path::new(name).file_name() != Some(name) {
                return Err(invalid());
            }
            #[cfg(windows)]
            if name.to_string_lossy().contains(':') {
                return Err(invalid());
            }
            normalized.push(name);
        }
        if normalized.as_os_str() != path.as_os_str() {
            return Err(invalid());
        }
        Ok(path)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Enumerate {
        root: NativePath,
        selected: Option<NativePath>,
    },
    Siblings {
        root: NativePath,
        from: NativePath,
    },
    Resolve {
        root: NativePath,
        from: NativePath,
        reference: String,
    },
    Sibling {
        root: NativePath,
        from: NativePath,
        leaf: NativePath,
    },
    Continue {
        cursor: Cursor,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub first: u64,
    pub offset: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub member: NativePath,
    // Absent only on a sibling-name page.
    #[serde(deserialize_with = "Option::<Offer>::deserialize")]
    pub backing: Option<Offer>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub namespace: u64,
    #[serde(deserialize_with = "Option::<Cursor>::deserialize")]
    pub next: Option<Cursor>,
    #[serde(deserialize_with = "super::artifact::bounded::<_, _, MAX_PAGE>")]
    pub entries: Vec<Entry>,
}

/// Resolve both CUE separator conventions against a namespace-relative parent.
pub fn relative_member(mut parent: PathBuf, reference: &str) -> io::Result<PathBuf> {
    if reference.is_empty() || reference.starts_with(['/', '\\']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected relative member name",
        ));
    }
    for part in reference.split(['/', '\\']) {
        match part {
            "" | "." => (),
            ".." if parent.pop() => (),
            ".." => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "member reference escapes admitted namespace",
                ))
            }
            name if drive_prefix(name) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "drive-qualified member reference",
                ))
            }
            name => parent.push(name),
        }
    }
    if parent.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "reference names the namespace root",
        ));
    }
    Ok(parent)
}

fn drive_prefix(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Portable error classes used by namespace clients for ordinary lookup failures.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceErrorKind {
    InvalidData,
    NotFound,
    PermissionDenied,
    InvalidInput,
    Other,
}

impl From<io::ErrorKind> for SourceErrorKind {
    fn from(kind: io::ErrorKind) -> Self {
        match kind {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::InvalidInput => Self::InvalidInput,
            _ => Self::Other,
        }
    }
}

impl From<SourceErrorKind> for io::ErrorKind {
    fn from(kind: SourceErrorKind) -> Self {
        match kind {
            SourceErrorKind::InvalidData => Self::InvalidData,
            SourceErrorKind::NotFound => Self::NotFound,
            SourceErrorKind::PermissionDenied => Self::PermissionDenied,
            SourceErrorKind::InvalidInput => Self::InvalidInput,
            SourceErrorKind::Other => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_transport_preserves_all_filename_units() {
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0x0061, 0xd800])
        };
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![b'a', b'\\', 255])
        };
        assert_eq!(
            NativePath::encode(Path::new(&name))
                .member()
                .unwrap()
                .as_os_str(),
            name
        );
        for bad in [
            "",
            ".",
            "..",
            "/absolute",
            "sub/../leaf",
            "sub//leaf",
            "leaf/",
        ] {
            assert!(
                NativePath::encode(Path::new(bad)).member().is_err(),
                "{bad}"
            );
        }
    }
}
