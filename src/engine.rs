use crate::{
    code::{Facts, Needs, StringHits},
    dex::Dex,
    input::Input,
    query::{Kind, Query},
    Options, Result,
};
use aho_corasick::AhoCorasick;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

type Hits = BTreeSet<String>;
type Groups<'a> = HashMap<&'a str, Vec<usize>>;

#[derive(Default)]
struct Pattern {
    exact: Option<u32>,
    contains: Option<u32>,
}
// Resolve a target descriptor once per DEX, never once per invoke instruction.
// One token represents one predicate, including all alternatives of one IN query.
#[derive(Default)]
struct Targets {
    owners: HashSet<String>,
    descriptors: HashMap<String, Vec<u32>>,
}
impl Targets {
    fn add(&mut self, desc: String, token: u32) {
        if let Some((owner, _)) = desc.split_once("->") {
            self.owners.insert(owner.to_owned());
            self.descriptors.entry(desc).or_default().push(token);
        }
    }

    fn local(&self, dex: &Dex, method: bool) -> Result<Vec<Option<&[u32]>>> {
        if self.descriptors.is_empty() {
            return Ok(vec![]);
        }
        let mut owners = HashMap::new();
        let mut table = vec![None; dex.member_count(method) as usize];
        for (i, entry) in table.iter_mut().enumerate() {
            let member = dex.member(i as u32, method)?;
            let relevant = match owners.entry(member.owner) {
                std::collections::hash_map::Entry::Occupied(v) => *v.get(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    *v.insert(self.owners.contains(dex.ty(member.owner)?.as_ref()))
                }
            };
            if relevant {
                *entry = self
                    .descriptors
                    .get(&dex.descriptor(i as u32, method)?)
                    .map(Vec::as_slice);
            }
        }
        Ok(table)
    }
}

struct Plan<'a> {
    queries: &'a [&'a Query],
    targets: [Targets; 3],
    numbers: HashMap<i64, Vec<u32>>,
    needs: Needs,
    ancestry: bool,
    matcher: Option<AhoCorasick>,
    patterns: Vec<Pattern>,
    by_token: Vec<Vec<usize>>,
    required: Vec<Vec<u32>>,
    by_owner: Groups<'a>,
    by_name: Groups<'a>,
    by_proto: Groups<'a>,
    by_params: Groups<'a>,
    by_return: Groups<'a>,
    generic: Vec<usize>,
    classes: Vec<usize>,
    fields: Vec<usize>,
    hits: AtomicUsize,
    limit: usize,
}
#[derive(Default)]
struct Partial {
    hits: Vec<(usize, String)>,
    parents: Parents,
}

// Store two string boundaries per edge in a per-DEX arena. The global hierarchy borrows
// its keys only after the DEX buffers and method-local scratch space have been dropped.
#[derive(Default)]
struct Parents {
    names: String,
    edges: Vec<(u32, u32)>,
}
impl Parents {
    fn add(&mut self, class: &str, parent: &str) -> Result<()> {
        self.names.push_str(class);
        let split = self.names.len();
        self.names.push_str(parent);
        let end = u32::try_from(self.names.len()).map_err(|_| "excessive hierarchy length")?;
        self.edges.push((split as u32, end));
        Ok(())
    }
    fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let mut start = 0;
        self.edges.iter().map(move |&(split, end)| {
            let pair = (
                &self.names[start..split as usize],
                &self.names[split as usize..end as usize],
            );
            start = end as usize;
            pair
        })
    }
}

impl<'a> Plan<'a> {
    fn compile(qs: &'a [&'a Query], mut inner: HashMap<usize, Hits>, limit: usize) -> Result<Self> {
        let mut p = Plan {
            queries: qs,
            targets: Default::default(),
            numbers: HashMap::new(),
            needs: Needs::default(),
            ancestry: false,
            matcher: None,
            patterns: vec![],
            by_token: vec![],
            required: vec![vec![]; qs.len()],
            by_owner: HashMap::new(),
            by_name: HashMap::new(),
            by_proto: HashMap::new(),
            by_params: HashMap::new(),
            by_return: HashMap::new(),
            generic: vec![],
            classes: vec![],
            fields: vec![],
            hits: AtomicUsize::new(0),
            limit,
        };
        let mut dictionary = HashMap::new();
        let mut patterns = Vec::new();
        for (idx, q) in qs.iter().enumerate() {
            p.ancestry |= q.ancestor.is_some();
            p.needs.strings |= !q.strings.is_empty();
            p.needs.calls |= q.delegates || !q.calls.is_empty() || q.inner.is_some();
            p.needs.fields |= !q.reads.is_empty() || !q.writes.is_empty();
            p.needs.ops |= !q.opcodes.is_empty();
            p.needs.numbers |= !q.numbers.is_empty();
            for (s, exact) in &q.strings {
                let k = *dictionary.entry(s).or_insert_with(|| {
                    patterns.push(cesu8::to_java_cesu8(s));
                    p.patterns.push(Pattern::default());
                    patterns.len() - 1
                });
                let slot = if *exact {
                    &mut p.patterns[k].exact
                } else {
                    &mut p.patterns[k].contains
                };
                let id = *slot.get_or_insert_with(|| {
                    p.by_token.push(vec![]);
                    p.by_token.len() as u32 - 1
                });
                p.required[idx].push(id);
            }
            for (kind, targets) in [&q.calls, &q.reads, &q.writes].into_iter().enumerate() {
                for desc in targets {
                    let token = p.token(idx);
                    p.targets[kind].add(desc.clone(), token);
                }
            }
            if let Some(allowed) = inner.remove(&idx) {
                let token = p.token(idx);
                for desc in allowed {
                    p.targets[0].add(desc, token);
                }
            }
            for &number in &q.numbers {
                let token = p.token(idx);
                p.numbers.entry(number).or_default().push(token);
            }
            if q.kind == Kind::Class {
                p.classes.push(idx)
            } else if q.kind == Kind::Field {
                p.fields.push(idx)
            } else if let Some(&first) = p.required[idx].first() {
                p.by_token[first as usize].push(idx)
            } else if let Some(owner) = q
                .owner
                .as_deref()
                .or_else(|| q.descriptor.as_deref()?.split_once("->").map(|pair| pair.0))
            {
                p.by_owner.entry(owner).or_default().push(idx)
            } else if let Some(v) = &q.proto {
                p.by_proto.entry(v).or_default().push(idx)
            } else if let Some(v) = &q.name {
                p.by_name.entry(v).or_default().push(idx)
            } else if let Some(v) = &q.param_descriptors {
                p.by_params.entry(v).or_default().push(idx)
            } else if let Some(v) = &q.return_type {
                p.by_return.entry(v).or_default().push(idx)
            } else {
                p.generic.push(idx)
            }
        }
        if !patterns.is_empty() {
            p.matcher = Some(AhoCorasick::new(&patterns).map_err(|e| e.to_string())?);
        }
        Ok(p)
    }

    fn token(&mut self, idx: usize) -> u32 {
        let id = self.by_token.len() as u32;
        self.by_token.push(vec![]);
        self.required[idx].push(id);
        id
    }

    fn string_ids(&self, dex: &Dex) -> Result<StringHits> {
        let Some(ac) = &self.matcher else {
            return Ok(StringHits::default());
        };
        let mut ids = StringHits {
            ends: Vec::with_capacity(dex.string_count() as usize),
            tokens: vec![],
        };
        let mut seen = vec![u32::MAX; self.by_token.len()];
        for i in 0..dex.string_count() {
            let value = dex.raw_string(i)?;
            for m in ac.find_overlapping_iter(value) {
                let entry = &self.patterns[m.pattern().as_usize()];
                if let Some(id) = entry.contains {
                    if seen[id as usize] != i {
                        seen[id as usize] = i;
                        ids.tokens.push(id);
                    }
                }
                if m.len() == value.len() {
                    if let Some(id) = entry.exact {
                        ids.tokens.push(id);
                    }
                }
            }
            ids.ends
                .push(u32::try_from(ids.tokens.len()).map_err(|_| "too many string matches")?);
        }
        Ok(ids)
    }
    fn record(&self, out: &mut Partial, idx: usize, descriptor: String) -> Result<()> {
        if self.hits.fetch_add(1, Ordering::Relaxed) >= self.limit {
            return Err("hit budget exceeded; narrow the query".into());
        }
        out.hits.push((idx, descriptor));
        Ok(())
    }
    fn visit(&self, d: &Dex) -> Result<Partial> {
        let mut out = Partial::default();
        let strings = self.string_ids(d)?;
        let references = [
            self.targets[0].local(d, true)?,
            self.targets[1].local(d, false)?,
            self.targets[2].local(d, false)?,
        ];
        let scan_bodies = !self.by_token.is_empty();
        let mut protos = vec![];
        if !(self.by_proto.is_empty() && self.by_params.is_empty() && self.by_return.is_empty()) {
            for id in 0..d.proto_count() {
                let (sig, _) = d.signature(id)?;
                let (params, ret) = split_proto(&sig)?;
                protos.push([
                    self.by_proto.get(sig.as_str()),
                    self.by_params.get(params),
                    self.by_return.get(ret),
                ]);
            }
        }
        let mut selected = Vec::new();
        let mut facts = Facts::default();
        for ci in 0..d.class_count() {
            let c = d.class(ci)?;
            let owner = d.ty(c.ty)?;
            if self.ancestry {
                if let Some(parent) = c.parent {
                    out.parents.add(&owner, &d.ty(parent)?)?;
                }
            }
            for &idx in &self.classes {
                let q = self.queries[idx];
                if q.flags(c.flags) && matches_text(&q.descriptor, &owner) {
                    self.record(&mut out, idx, owner.to_string())?
                }
            }
            let owner_group = self.by_owner.get(owner.as_ref());
            d.declarations(&c, |method, id, flags, code| {
                if !method {
                    for &idx in &self.fields {
                        let q = self.queries[idx];
                        if !q.flags(flags) || !matches_text(&q.owner, &owner) {
                            continue;
                        }
                        let field = d.member(id, false)?;
                        if !matches_text(&q.name, &d.string(field.name)?)
                            || !matches_text(&q.field_type, &d.ty(field.ty)?)
                        {
                            continue;
                        }
                        let desc = d.descriptor(id, false)?;
                        if matches_text(&q.descriptor, &desc) {
                            self.record(&mut out, idx, desc)?
                        }
                    }
                    return Ok(());
                }
                selected.clear();
                let m = d.member(id, true)?;
                let [proto_group, params_group, return_group] = if protos.is_empty() {
                    [None; 3]
                } else {
                    *protos.get(m.ty as usize).ok_or("bad method proto")?
                };
                let name_group = if self.by_name.is_empty() {
                    None
                } else {
                    self.by_name.get(d.string(m.name)?.as_ref())
                };
                for &idx in self.generic.iter().chain(
                    [
                        owner_group,
                        proto_group,
                        name_group,
                        params_group,
                        return_group,
                    ]
                    .into_iter()
                    .flatten()
                    .flatten(),
                ) {
                    if metadata(d, id, flags, self.queries[idx])? {
                        selected.push(idx);
                    }
                }
                let needs_code = scan_bodies || selected.iter().any(|&i| self.queries[i].body());
                if needs_code && code != 0 {
                    facts.clear();
                    facts.decode(d.instructions(code)?, &self.needs, &strings)?;
                    for (ids, table) in [&facts.calls, &facts.reads, &facts.writes]
                        .into_iter()
                        .zip(&references)
                    {
                        if table.is_empty() {
                            continue;
                        }
                        for &id in ids {
                            if let Some(tokens) =
                                table.get(id as usize).ok_or("invalid reference")?
                            {
                                facts.tokens.extend_from_slice(tokens);
                            }
                        }
                    }
                    for n in &facts.numbers {
                        if let Some(tokens) = self.numbers.get(n) {
                            facts.tokens.extend_from_slice(tokens);
                        }
                    }
                    facts.tokens.sort_unstable();
                    facts.tokens.dedup();
                    for &key in &facts.tokens {
                        for &idx in &self.by_token[key as usize] {
                            if self.required[idx]
                                .iter()
                                .all(|s| facts.tokens.binary_search(s).is_ok())
                                && metadata(d, id, flags, self.queries[idx])?
                            {
                                selected.push(idx);
                            }
                        }
                    }
                }
                for &idx in &selected {
                    let q = self.queries[idx];
                    if q.body() && (code == 0 || !self.body_matches(d, id, idx, &facts)?) {
                        continue;
                    }
                    self.record(&mut out, idx, d.descriptor(id, true)?)?;
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn body_matches(&self, d: &Dex, id: u32, idx: usize, f: &Facts) -> Result<bool> {
        let q = self.queries[idx];
        if !q.opcodes.is_empty() && !f.ops.windows(q.opcodes.len()).any(|s| s == q.opcodes) {
            return Ok(false);
        }
        if q.delegates {
            let source = d.member(id, true)?;
            let mut matched = false;
            for &callee in &f.calls {
                let target = d.member(callee, true)?;
                if source.ty == target.ty && source.owner != target.owner {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
fn matches_text(expected: &Option<String>, value: &str) -> bool {
    expected.as_deref().is_none_or(|s| s == value)
}
fn split_proto(sig: &str) -> Result<(&str, &str)> {
    let split = sig.rfind(')').ok_or("bad prototype")? + 1;
    Ok(sig.split_at(split))
}
fn metadata(d: &Dex, id: u32, flags: u32, q: &Query) -> Result<bool> {
    if !q.flags(flags) {
        return Ok(false);
    }
    let m = d.member(id, true)?;
    if q.owner.is_some() && !matches_text(&q.owner, &d.ty(m.owner)?)
        || q.name.is_some() && !matches_text(&q.name, &d.string(m.name)?)
        || q.descriptor.is_some() && !matches_text(&q.descriptor, &d.descriptor(id, true)?)
    {
        return Ok(false);
    }
    if q.proto.is_some()
        || q.params.is_some()
        || q.param_descriptors.is_some()
        || q.return_type.is_some()
    {
        let (signature, count) = d.signature(m.ty)?;
        let (params, ret) = split_proto(&signature)?;
        if !matches_text(&q.proto, &signature)
            || q.params.is_some_and(|n| n != count)
            || !matches_text(&q.param_descriptors, params)
            || !matches_text(&q.return_type, ret)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// Resolve parents only after all DEX files have contributed their class declarations.
fn inherits(desc: &str, ancestor: &str, parents: &HashMap<&str, &str>) -> Result<bool> {
    let mut node = desc.split("->").next().unwrap_or(desc);
    for _ in 0..=parents.len() {
        let Some(&parent) = parents.get(node) else {
            return Ok(false);
        };
        if parent == ancestor {
            return Ok(true);
        }
        node = parent;
    }
    Err("cyclic class hierarchy".into())
}

pub fn run(inputs: &[Input], qs: &[&Query], opt: Options) -> Result<Vec<Hits>> {
    let mut deps = Vec::new();
    let mut keys = Vec::new();
    for (i, q) in qs.iter().enumerate() {
        if let Some(inner) = q.inner.as_deref() {
            deps.push(inner);
            keys.push(i)
        }
    }
    let inner = if deps.is_empty() {
        HashMap::new()
    } else {
        keys.into_iter().zip(run(inputs, &deps, opt)?).collect()
    };
    let plan = Plan::compile(qs, inner, opt.max_hits)?;
    let mut hits = vec![Hits::new(); qs.len()];
    let mut arenas = Vec::new();
    let mut start = 0;
    while start < inputs.len() {
        let mut budget = opt.max_dex_bytes;
        let mut end = start;
        while end < inputs.len() && end - start < opt.threads && inputs[end].size <= budget {
            budget -= inputs[end].size;
            end += 1;
        }
        if end == start {
            return Err("DEX exceeds active byte budget".into());
        }
        let worker = |part: &Input| -> Result<Partial> {
            let load = || plan.visit(&Dex::parse(&part.load()?)?);
            load().map_err(|e| format!("{}: {e}", part.label))
        };
        let parts = if end - start == 1 {
            vec![worker(&inputs[start])?]
        } else {
            std::thread::scope(|scope| {
                let joins: Vec<_> = inputs[start..end]
                    .iter()
                    .map(|p| scope.spawn(move || worker(p)))
                    .collect();
                joins
                    .into_iter()
                    .map(|h| h.join().map_err(|_| "worker failed")?)
                    .collect::<Result<Vec<_>>>()
            })?
        };
        for part in parts {
            for (idx, desc) in part.hits {
                if !hits[idx].insert(desc) {
                    return Err("duplicate matching declaration across DEX inputs".into());
                }
            }
            if plan.ancestry {
                arenas.push(part.parents);
            }
        }
        start = end;
    }
    let mut parents = HashMap::with_capacity(arenas.iter().map(|p| p.edges.len()).sum());
    for (class, parent) in arenas.iter().flat_map(Parents::iter) {
        if parents.insert(class, parent).is_some() {
            return Err("duplicate class in hierarchy".into());
        }
    }
    for (i, q) in qs.iter().enumerate() {
        if let Some(parent) = &q.ancestor {
            let mut keep = Hits::new();
            for desc in std::mem::take(&mut hits[i]) {
                if inherits(&desc, parent, &parents)? {
                    keep.insert(desc);
                }
            }
            hits[i] = keep;
        }
    }
    Ok(hits)
}
