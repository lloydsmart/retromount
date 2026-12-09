//! Archive namespaces use decoded Unicode names, independent of host filename encoding.
use super::{
    serving::Mode,
    source::{relative_member, MAX_PAGE},
};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub fn lookup_key(parent: &str, reference: &str) -> io::Result<String> {
    let path = relative_member(Path::new(parent).to_owned(), reference)?;
    Ok(path
        .components()
        .map(|c| c.as_os_str().to_str().expect("Unicode archive key"))
        .collect::<Vec<_>>()
        .join("/"))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Backing {
    Slice { offset: u64 },
    Reader {},
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: u32,
    pub decoded: String,
    pub key: String,
    pub length: u64,
    pub mode: Mode,
    pub dependency: u8,
    pub backing: Backing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    All,
    Resolve { from: u32, reference: String },
    Siblings { from: u32 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub namespace: u64,
    pub offset: u32,
    pub total: u32,
    #[serde(deserialize_with = "Option::<u32>::deserialize")]
    pub next: Option<u32>,
    #[serde(deserialize_with = "super::artifact::bounded::<_, _, MAX_PAGE>")]
    pub entries: Vec<Member>,
}
