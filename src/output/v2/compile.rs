use super::{schema::*, selection::Selection, *};
use crate::output::materialize::namespace::relative_primary;
use retromount_protocol::native::artifact::MAX_REFERENCES;

enum Draft {
    Dir(String, DirectoryMode, Vec<Draft>),
    Output(usize, Option<String>),
}
type Label = (Option<usize>, Option<usize>, String);
struct Compiler<'a> {
    content: &'a [NormalizedContent],
    catalogue: &'a Catalogue,
    policy: &'a PolicySet,
    outputs: Vec<Occurrence>,
    labels: BTreeMap<Label, Vec<usize>>,
    requests: Vec<(usize, Label)>,
}
impl Compiler<'_> {
    fn expand(
        &mut self,
        rules: &[Rule],
        s: Selection<'_>,
        into: &mut Vec<Draft>,
    ) -> io::Result<()> {
        for rule in rules {
            match rule {
                Rule::ForEach {
                    select: Select::Items,
                    rules,
                    ..
                } => {
                    for (scope, item) in self.content.iter().enumerate() {
                        self.expand(
                            rules,
                            Selection {
                                item: Some(item),
                                scope: Some(scope),
                                ..Default::default()
                            },
                            into,
                        )?;
                    }
                }
                Rule::ForEach {
                    select: Select::Parts,
                    order,
                    rules,
                } => {
                    if let Some(game) = s.game() {
                        let mut parts = game.parts.iter().enumerate().collect::<Vec<_>>();
                        if matches!(order, Order::DiscNumber) {
                            parts.sort_by_key(|(_, p)| match p {
                                crate::core::content::GamePart::Disc(d) => Some(d.disc_number),
                                _ => None,
                            });
                        }
                        for (part_index, part) in parts {
                            self.expand(
                                rules,
                                Selection {
                                    part: Some(part),
                                    part_index: Some(part_index),
                                    ..s
                                },
                                into,
                            )?;
                        }
                    }
                }
                Rule::ForEach {
                    select: Select::Sbi,
                    rules,
                    ..
                } => {
                    if let Some(aux) = s.sbi() {
                        let selected = Selection {
                            aux: Some(aux),
                            ..s
                        };
                        selected.view(&retromount_protocol::native::contracts::View::Bytes {})?;
                        self.expand(rules, selected, into)?;
                    }
                }
                Rule::When { predicate, rules } => {
                    if s.matches(predicate)? {
                        self.expand(rules, s, into)?;
                    }
                }
                Rule::Exclusive { zero, branches } => {
                    let mut chosen = None::<&Branch>;
                    for branch in branches {
                        if s.matches(&branch.when)? {
                            if let Some(first) = chosen {
                                return Err(io::Error::other(format!(
                                    "ambiguous alternatives {:?} and {:?} in item {:?}",
                                    first.name, branch.name, s.scope
                                )));
                            }
                            chosen = Some(branch);
                        }
                    }
                    match chosen {
                        Some(b) => self.expand(&b.rules, s, into)?,
                        None if matches!(zero, Zero::Error) => {
                            return Err(io::Error::other(format!(
                                "no matching alternative in item {:?}",
                                s.scope
                            )))
                        }
                        None => {}
                    }
                }
                Rule::ItemParents { rules } => {
                    use crate::core::content::ContentMeta;
                    let id = s
                        .item
                        .expect("validated item scope")
                        .id()
                        .to_string()
                        .replace('\\', "/");
                    let mut children = vec![];
                    self.expand(rules, s, &mut children)?;
                    if let Some((parents, _)) = id.trim_matches('/').rsplit_once('/') {
                        let parts = parents.split('/').filter(|p| !p.is_empty());
                        if parts.clone().count() > 128 {
                            return Err(io::Error::other(
                                "item path exceeds 128 parent components",
                            ));
                        }
                        for part in parts.rev() {
                            children =
                                vec![Draft::Dir(part.into(), DirectoryMode::Shared, children)];
                        }
                    }
                    into.extend(children);
                }
                Rule::Directory {
                    name,
                    mode,
                    create,
                    rules,
                } => {
                    let mut children = vec![];
                    self.expand(rules, s, &mut children)?;
                    if !children.is_empty() || *create == Create::Always {
                        into.push(Draft::Dir(
                            name.expand(|f| s.field(f, self.policy))?,
                            *mode,
                            children,
                        ));
                    }
                }
                Rule::Emit {
                    shape,
                    legacy,
                    contract,
                    stem,
                    set_directory,
                    suffix,
                    suffix_mode,
                    input,
                    label,
                    guarantees,
                    unique_per_part,
                } => {
                    let id = self.outputs.len();
                    let input = match input {
                        Input::View { view, optional } => match s.view(view)? {
                            Some(input) => input,
                            None if *optional => continue,
                            None => {
                                return Err(io::Error::other(format!(
                                    "required view {view:?} missing for {} in item {:?}",
                                    contract.id, s.scope
                                )))
                            }
                        },
                        Input::Primaries { label, scope } => {
                            let (item, part) = match scope {
                                ReferenceScope::Collection => (None, None),
                                ReferenceScope::Item => (s.scope, None),
                                ReferenceScope::Part => (s.scope, s.part_index),
                            };
                            self.requests.push((id, (item, part, label.clone())));
                            PlanInput::References(vec![])
                        }
                    };
                    let def = self.catalogue.representations.get(contract).map_err(|e| {
                        io::Error::other(format!(
                            "definition {} major {}: {e:?}",
                            contract.id, contract.major
                        ))
                    })?;
                    if !def.shapes.contains(shape) {
                        return Err(io::Error::other(format!(
                            "unsupported shape {shape:?} for {}",
                            contract.id
                        )));
                    }
                    let stem = self
                        .policy
                        .format_name(&stem.expand(|f| s.field(f, self.policy))?);
                    if !component(&stem) {
                        return Err(io::Error::other(format!("invalid stem {stem:?}")));
                    }
                    let primary = if *suffix_mode == SuffixMode::None
                        || (*suffix_mode == SuffixMode::IfMissing
                            && std::path::Path::new(&stem).extension().is_some())
                    {
                        stem.clone()
                    } else {
                        format!("{}.{}", stem, suffix.as_ref().unwrap_or(&def.suffixes[0]))
                    };
                    let directory = set_directory
                        .as_ref()
                        .map(|template| {
                            template
                                .expand(|f| s.field(f, self.policy))
                                .map(|v| self.policy.format_name(&v))
                        })
                        .transpose()?;
                    self.outputs.push(Occurrence {
                        id,
                        path: vec![],
                        legacy: legacy.clone(),
                        source: s.source().cloned(),
                        reservation: Reservation {
                            contract: contract.clone(),
                            shape: *shape,
                            stem,
                            primary,
                            primary_role: def.primary_role.clone(),
                        },
                        input,
                        guarantees: guarantees.union(&def.guarantees).copied().collect(),
                    });
                    if let Some(label) = label {
                        if *unique_per_part
                            && self
                                .labels
                                .contains_key(&(s.scope, s.part_index, label.clone()))
                        {
                            return Err(io::Error::other(format!(
                                "ambiguous primary label {label:?} for item {:?} part {:?}",
                                s.scope, s.part_index
                            )));
                        }
                        let mut index = |item, part| {
                            self.labels
                                .entry((item, part, label.clone()))
                                .or_default()
                                .push(id)
                        };
                        index(None, None);
                        if s.scope.is_some() {
                            index(s.scope, None);
                        }
                        if s.part_index.is_some() {
                            index(s.scope, s.part_index);
                        }
                    }
                    into.push(Draft::Output(id, directory));
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Directory {
    names: Vec<String>,
    shared: BTreeMap<String, usize>,
    entries: Vec<Node>,
}
enum Node {
    Dir(String, Directory),
    Output(usize),
}
impl Directory {
    fn reserve(&mut self, proposed: &str, policy: &PolicySet) -> io::Result<String> {
        if !component(proposed) {
            return Err(io::Error::other(format!(
                "invalid proposed name {proposed:?}"
            )));
        }
        let name = policy.resolve_name_conflict(proposed, &self.names);
        if !component(&name) || self.names.contains(&name) {
            return Err(io::Error::other(format!(
                "invalid or conflicting allocated name {name:?} (proposed {proposed:?})"
            )));
        }
        self.names.push(name.clone());
        Ok(name)
    }
    fn insert(
        &mut self,
        items: Vec<Draft>,
        parent: &[String],
        outputs: &mut [Occurrence],
        policy: &PolicySet,
    ) -> io::Result<()> {
        for item in items {
            match item {
                Draft::Dir(raw, mode, children) => {
                    let existing = self
                        .shared
                        .get(&raw)
                        .copied()
                        .filter(|_| mode == DirectoryMode::Shared);
                    let index = if let Some(i) = existing {
                        i
                    } else {
                        let proposed = policy.format_name(&raw);
                        let name = self.reserve(&proposed, policy)?;
                        let i = self.entries.len();
                        self.entries.push(Node::Dir(name, Directory::default()));
                        if mode == DirectoryMode::Shared {
                            self.shared.insert(raw, i);
                        }
                        i
                    };
                    let Node::Dir(name, dir) = &mut self.entries[index] else {
                        unreachable!()
                    };
                    let mut path = parent.to_vec();
                    path.push(name.clone());
                    dir.insert(children, &path, outputs, policy)?;
                }
                Draft::Output(id, directory) => {
                    let occ = &mut outputs[id];
                    let r = &mut occ.reservation;
                    occ.path = parent.to_vec();
                    match r.shape {
                        Shape::File => {
                            r.primary = self.reserve(&r.primary, policy)?;
                        }
                        Shape::AtomicSet => {
                            let suffix = r.primary[r.stem.len()..].to_string();
                            let allocated =
                                self.reserve(directory.as_ref().unwrap_or(&r.stem), policy)?;
                            if directory.is_none() {
                                r.stem = allocated.clone();
                                r.primary = format!("{}{suffix}", r.stem);
                            }
                            occ.path.push(allocated);
                        }
                    }
                    if !component(&r.primary) {
                        return Err(io::Error::other("invalid reserved primary"));
                    }
                    occ.path.push(r.primary.clone());
                    self.entries.push(Node::Output(id));
                }
            }
        }
        Ok(())
    }
    fn finish(self) -> Vec<Entry> {
        self.entries
            .into_iter()
            .map(|n| match n {
                Node::Dir(s, d) => Entry::Directory(s, d.finish()),
                Node::Output(id) => Entry::Occurrence(id),
            })
            .collect()
    }
}
pub(super) fn compile(
    spec: &PresentationSpec,
    content: &[NormalizedContent],
    catalogue: &Catalogue,
    policy: &PolicySet,
) -> io::Result<PresentationPlan> {
    spec.validate()?;
    let mut c = Compiler {
        content,
        catalogue,
        policy,
        outputs: vec![],
        labels: BTreeMap::new(),
        requests: vec![],
    };
    let mut draft = vec![];
    c.expand(&spec.rules, Selection::default(), &mut draft)?;
    let mut root = Directory::default();
    root.insert(draft, &[], &mut c.outputs, policy)?;
    for (id, key) in c.requests {
        let targets = c.labels.get(&key).ok_or_else(|| {
            io::Error::other(format!(
                "unresolved primary relationship {:?} in item {:?}",
                key.2, key.0
            ))
        })?;
        if targets.len() > MAX_REFERENCES || targets.contains(&id) {
            return Err(io::Error::other("invalid ordered primary relationship"));
        }
        let path = &c.outputs[id].path;
        let parent = &path[..path.len() - 1];
        let paths = targets
            .iter()
            .map(|&target| checked_relative(parent, &c.outputs[target].path))
            .collect::<io::Result<Vec<_>>>()?;
        c.outputs[id].input = PlanInput::References(paths);
    }
    Ok(PresentationPlan {
        occurrences: c.outputs,
        entries: root.finish(),
    })
}

/// Re-resolve the host-generated traversal against component identities inside
/// the virtual root. No host filesystem path normalization participates.
fn checked_relative(parent: &[String], target: &[String]) -> io::Result<String> {
    let relative = relative_primary(parent, target);
    let mut resolved = parent.iter().map(String::as_str).collect::<Vec<_>>();
    for component in relative.split('/') {
        if component == ".." {
            resolved
                .pop()
                .ok_or_else(|| io::Error::other("reference escapes virtual root"))?;
        } else {
            resolved.push(component);
        }
    }
    if resolved != target {
        return Err(io::Error::other(
            "relative reference differs from allocated primary",
        ));
    }
    Ok(relative)
}
