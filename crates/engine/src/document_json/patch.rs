//! `document.jsonPatch`: JSON Patch ([RFC 6902](https://www.rfc-editor.org/rfc/rfc6902)) with JSON
//! Pointer paths ([RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)) over the document model's
//! JSON in the form a saved file holds ([`super::saved_form`]), the way `document.query` names it
//! (each match's `pointer`), each operation applied by `craft_jsonquery::Patch`: in order, all or none. The result is read
//! the way a file's document is (`vectorcraft_format::read_document_json`, `fix_read`), which
//! refuses what the model cannot be, and the command records one undo step and one journal
//! entry, so the patch is undone and replayed like any other edit.
//!
//! [`apply`] keeps what a patch may do within bounds as it goes: its operations ([`MAX_OPS`]),
//! the values in the document, the groups tracked for ID assignment and the nesting depth ([`MAX_VALUES`], [`MAX_NESTING`]), so
//! copies cannot double the tree until memory runs out. (A session confined to read roots, which is
//! shown linked files outside them by file name only, is not offered `document.jsonPatch`.) `test`
//! compares numbers by value. It also notes where the patch put values ([`Applied::written`]), and
//! which are new, so a copy, not the object it copies, takes a fresh id
//! ([`vectorcraft_doc::Document::give_fresh_ids_in_patch`]).

use std::collections::BTreeMap;

use craft_jsonquery::Patch;
use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, PatchOrigin};

/// Most JSON values (objects, arrays, strings, numbers…) a patched document may hold, as many as
/// a file's reader buffers ([`vectorcraft_doc::node::MAX_BUFFERED_VALUES`]).
pub const MAX_VALUES: usize = vectorcraft_doc::node::MAX_BUFFERED_VALUES;

/// Most levels of JSON a patched document's values nest to. A file's reader stops at 128, and a
/// saved file holds the document inside its own top-level object, one level more.
pub const MAX_NESTING: usize = 126;

/// Most operations one patch applies.
pub const MAX_OPS: usize = 1 << 16;

/// A patch applied ([`apply`]).
pub struct Applied {
    /// The document's JSON, patched.
    pub value: Value,
    /// How many operations the patch has.
    pub ops: usize,
    /// Where in `value` the patch put values, and which of them are new.
    marks: Mark,
    /// (Operation, source group) for a copy. Original and newly written groups use (0, 0).
    pub(crate) copies: Vec<(usize, usize)>,
}

impl Applied {
    /// Whether the value at `pointer` in the patched document is one the patch added, copied or
    /// replaced, including its contents. A move preserves the origin of the value it moves.
    pub fn added(&self, pointer: &str) -> bool {
        self.origin(pointer) != 0
    }

    /// Groups are numbered in order of introduction. Zero is the original document.
    pub(crate) fn origin(&self, pointer: &str) -> usize {
        self.marks.origin(pointer)
    }

    /// A new ID changes its claim, not which diagram the object was
    /// copied with. A replacement preserving its ID keeps both.
    pub(crate) fn object_origin(&self, pointer: &str) -> PatchOrigin {
        let (op, mark) = self.marks.at(pointer);
        let id = mark.and_then(|m| m.child("id"));
        let claim = id.map_or(op, |m| m.origin);
        let group = mark.map_or(op, |m| m.links);
        let removed = id.and_then(|m| m.removed).map(|id| NodeId(id.get()));
        PatchOrigin { claim, group, removed }
    }

    /// The pointers in the patched document of the values the patch wrote (added, copied,
    /// replaced or moved), outermost only.
    pub fn written(&self) -> Vec<String> {
        let mut out = vec![];
        let mut stack = vec![(&self.marks, String::new())];
        while let Some((m, at)) = stack.pop() {
            if m.written {
                out.push(at);
                continue;
            }
            match &m.members {
                Members::None => {}
                Members::Object(o) => stack.extend(o.iter().map(|(k, c)| (c, format!("{at}/{k}")))),
                Members::Array(a) => stack.extend(a.iter().enumerate().map(|(i, c)| (c, format!("{at}/{i}")))),
            }
        }
        out
    }
}

/// Checks the patch in `p` (`{patch}`) whatever the document it is for: each operation is one that
/// RFC 6902 knows, with well-formed pointers, and there are at most [`MAX_OPS`] → how many.
pub fn check(p: &Value) -> Result<usize, String> {
    let ops = Patch::from_params(p)?.len();
    if ops > MAX_OPS {
        return Err(format!("the patch has {ops} operations; at most {MAX_OPS} are applied at once"));
    }
    Ok(ops)
}

/// The patch in `p` (`{patch}`) applied to the document's JSON `value`, operation by operation; an
/// error names the operation that failed and why, and nothing is kept.
pub fn apply(p: &Value, value: Value) -> Result<Applied, String> {
    apply_limited(p, value, MAX_VALUES)
}

fn apply_limited(p: &Value, mut value: Value, limit: usize) -> Result<Applied, String> {
    // The whole patch is checked first, so a malformed operation late in it is refused up front.
    let ops = check(p)?;
    let raw = p.get("patch").and_then(Value::as_array).into_iter().flatten();
    let mut values = count(&value, usize::MAX);
    if values > limit || nesting(&value) > MAX_NESTING {
        return Err(format!("the document is too large to patch (more than {limit} values or {MAX_NESTING} levels)"));
    }
    let mut marks = Mark::default();
    let mut copies = vec![(0, 0)];
    for (i, op) in raw.enumerate() {
        let failed = |why: String| format!("operation {i} ({}): {why}", op.get("op").and_then(Value::as_str).unwrap_or("?"));
        let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let path = op.get("path").and_then(Value::as_str).unwrap_or_default();
        let from = op.get("from").and_then(Value::as_str).unwrap_or_default();
        if name == "test"
            && let Some(held) = value.pointer(path)
        {
            // Numbers are equal when their values are (RFC 6902 §4.6: 1 and 1.0).
            if op.get("value").is_some_and(|v| same(held, v)) {
                continue;
            }
        }
        // The values and levels the document holds after the operation.
        let source = match name {
            "add" | "replace" => op.get("value"),
            "copy" | "move" => value.pointer(from),
            _ => None,
        };
        let replaced = match name {
            "replace" | "remove" => value.pointer(path),
            "add" | "copy" if path.is_empty() || parent(path).is_some_and(|q| value.pointer(q).is_some_and(Value::is_object)) => value.pointer(path),
            _ => None,
        };
        if let Some(source) = source {
            let depth = path.split('/').count().saturating_sub(1) + nesting(source);
            if depth > MAX_NESTING {
                return Err(failed(format!("the document's values would nest {depth} levels deep, past the {MAX_NESTING} a file holds")));
            }
            if name != "move" {
                let removed = replaced.map_or(0, |r| count(r, usize::MAX));
                let new = count(source, limit);
                // Moves can only shrink the tree. Their destination is resolved after
                // removal (even an array index on the way can shift). Keep an upper
                // bound and recount only when it would refuse the next edit.
                if values - removed + new > limit {
                    values = count(&value, usize::MAX);
                }
                values = values - removed + new;
                if values > limit {
                    return Err(failed(format!("the document would hold more than {limit} values")));
                }
            }
        } else if name == "remove" {
            values -= replaced.map_or(0, |r| count(r, usize::MAX)).min(values);
        }
        // A copy over an existing value can grow the history without growing the JSON.
        let full = || failed(format!("the patch copies more than {limit} groups including the original, additions and replacements"));
        let mut mark = Mark::new(copies.len());
        if name == "copy" {
            let (origin, prior) = marks.at(from);
            mark = prior.cloned().unwrap_or_else(|| Mark::inherited(origin));
            mark.rebase(i + 1, &mut copies, limit).ok_or_else(full)?;
        } else if matches!(name, "add" | "replace") {
            if copies.len() == limit {
                return Err(full());
            }
            copies.push((0, 0));
        }
        // Rewriting the same ID in place does not yield it to an intervening copy.
        if matches!(name, "add" | "replace")
            && let Some((was, now)) = replaced.zip(source)
        {
            if path.ends_with("/id") && was == now {
                mark.origin = marks.origin(path);
            } else {
                let (origin, prior) = marks.at(path);
                mark.keep_ids(was, now, prior.unwrap_or(&Mark::inherited(origin)));
            }
        }
        let moved = marks.before(name, path, from, &value, mark);
        let one = |op: &Value| Patch::parse(&Value::Array(vec![op.clone()]));
        one(op)?.apply(&mut value).map_err(|e| {
            let mut why = failed(e.replacen("'/0'", &format!("'/{i}'"), 1));
            // A field the model leaves out at its default is no path yet, though it is a field.
            if matches!(name, "replace" | "test")
                && value.pointer(path).is_none()
                && parent(path).and_then(|q| value.pointer(q)).is_some_and(Value::is_object)
                && !super::schema::unknown_field(&value, path)
            {
                // `add` sets such a field, so it stands in for `replace`; it tests nothing.
                why.push_str(if name == "replace" {
                    "; the model leaves a field at its default out of the JSON: use add"
                } else {
                    "; the model leaves a field at its default out of the JSON, so there is no value to test: leave the test out, or add the field first"
                });
            }
            why
        })?;
        if let Some(moved) = moved {
            // `path` is taken with the value already gone from `from`, which can move what `path` goes through.
            marks.put(&value, path, moved, true, 1);
        }
    }
    give_missing_ids(&mut value);
    Ok(Applied { value, ops, marks, copies })
}

/// Whether `a` and `b` are equal as RFC 6902's `test` compares them: numbers by their values,
/// arrays item by item, objects member by member whatever their order.
fn same(a: &Value, b: &Value) -> bool {
    let mut stack = vec![(a, b)];
    while let Some((a, b)) = stack.pop() {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => {
                // Comparing both as f64 rounds integers past 2^53, including object ids.
                // Widen the integral float instead so u64::MAX cannot saturate into a match.
                let equal = |integer: &serde_json::Number, float: &serde_json::Number| {
                    if !float.is_f64() {
                        return false;
                    }
                    let n = integer.as_u64().map(i128::from).or_else(|| integer.as_i64().map(i128::from));
                    n.zip(float.as_f64()).is_some_and(|(n, f)| f.fract() == 0.0 && f as i128 == n)
                };
                if x != y && !equal(x, y) && !equal(y, x) {
                    return false;
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => stack.extend(x.iter().zip(y)),
            (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
                for (k, v) in x {
                    let Some(w) = y.get(k) else { return false };
                    stack.push((v, w));
                }
            }
            _ if a == b => {}
            _ => return false,
        }
    }
    true
}

/// The pointer of the value holding `path`'s; `None` for the whole document.
fn parent(path: &str) -> Option<&str> {
    path.rfind('/').map(|i| &path[..i])
}

/// How many JSON values `v` holds, itself included, counted up to just past `cap`.
fn count(v: &Value, cap: usize) -> usize {
    let (mut n, mut stack) = (0usize, vec![v]);
    while let Some(v) = stack.pop() {
        n += 1;
        if n > cap {
            break;
        }
        match v {
            Value::Array(a) => stack.extend(a),
            Value::Object(o) => stack.extend(o.values()),
            _ => {}
        }
    }
    n
}

/// How many levels of arrays and objects `v` nests to (0 for a number, string, boolean or null).
fn nesting(v: &Value) -> usize {
    let (mut deepest, mut stack) = (0, vec![(v, 0)]);
    while let Some((v, level)) = stack.pop() {
        let children: Box<dyn Iterator<Item = &Value>> = match v {
            Value::Array(a) => Box::new(a.iter()),
            Value::Object(o) => Box::new(o.values()),
            _ => continue,
        };
        deepest = deepest.max(level + 1);
        stack.extend(children.map(|c| (c, level + 1)));
    }
    deepest
}

/// A JSON Pointer's reference tokens, unescaped (RFC 6901 §4).
fn unescaped(token: &str) -> std::borrow::Cow<'_, str> {
    if token.contains('~') { token.replace("~1", "/").replace("~0", "~").into() } else { token.into() }
}

/// Where a patch put values, as a tree beside the document's JSON: what the operations wrote
/// (`written`) and where each value came from (`origin`). Array marks shift with the items.
/// A move carries its marks along. A copy rebases them in order of introduction.
#[derive(Clone, Default)]
struct Mark {
    origin: usize,
    /// A replacement retaining an ID keeps the object's connections even
    /// though the replacement supplies new values for its other fields.
    links: usize,
    removed: Option<std::num::NonZeroU64>,
    written: bool,
    members: Members,
}

#[derive(Clone, Default)]
enum Members {
    #[default]
    None,
    Object(BTreeMap<String, Mark>),
    Array(Vec<Mark>),
}

impl Mark {
    fn new(origin: impl Into<usize>) -> Mark {
        Mark { written: true, ..Mark::inherited(origin.into()) }
    }

    /// An untouched member inherits its parent's origin. A move into a newly added
    /// group can give a member a different origin from its parent.
    fn inherited(origin: usize) -> Mark {
        Mark { origin, links: origin, ..Self::default() }
    }

    fn origin(&self, pointer: &str) -> usize {
        self.at(pointer).0
    }

    fn child(&self, token: &str) -> Option<&Mark> {
        match &self.members {
            Members::Object(o) => o.get(token),
            Members::Array(a) => a.get(token.parse::<usize>().ok()?),
            Members::None => None,
        }
    }

    fn at(&self, pointer: &str) -> (usize, Option<&Mark>) {
        let mut m = self;
        for t in pointer.split('/').skip(1) {
            let Some(next) = m.child(t) else { return (m.origin, None) };
            m = next;
        }
        (m.origin, Some(m))
    }

    /// The member `t` of this mark, whose value in the document is `container`; `create` makes
    /// it (and the array's items before it) when there is none.
    fn member(&mut self, container: &Value, t: &str, create: bool) -> Option<&mut Mark> {
        match container {
            Value::Array(_) => {
                let i = t.parse::<usize>().ok()?;
                if !matches!(self.members, Members::Array(_)) {
                    if !create {
                        return None;
                    }
                    self.members = Members::Array(vec![]);
                }
                let Members::Array(a) = &mut self.members else { return None };
                if i >= a.len() {
                    if !create {
                        return None;
                    }
                    a.resize_with(i + 1, || Mark::inherited(self.origin));
                }
                a.get_mut(i)
            }
            Value::Object(_) => {
                if !matches!(self.members, Members::Object(_)) {
                    if !create {
                        return None;
                    }
                    self.members = Members::Object(BTreeMap::new());
                }
                let Members::Object(o) = &mut self.members else { return None };
                if !o.contains_key(t) && !create {
                    return None;
                }
                Some(o.entry(t.to_string()).or_insert_with(|| Mark::inherited(self.origin)))
            }
            _ => None,
        }
    }

    /// The mark of the value holding `path`'s, with that value in `doc` and `path`'s last token;
    /// `create` makes the marks on the way.
    fn container<'m, 'd>(&'m mut self, doc: &'d Value, path: &'d str, create: bool) -> Option<(&'m mut Mark, &'d Value, &'d str)> {
        let (q, last) = path.rsplit_once('/')?;
        let (mut m, mut value) = (self, doc);
        for t in q.split('/').skip(1) {
            let next = match value {
                Value::Array(a) => a.get(t.parse::<usize>().ok()?),
                Value::Object(o) => o.get(unescaped(t).as_ref()),
                _ => None,
            }?;
            (m, value) = (m.member(value, t, create)?, next);
        }
        Some((m, value, last))
    }

    /// Put `mark` at `path`, inserted in an array (`-` appends; `doc` holds `there` of the items
    /// being put already) or as an object's member.
    fn put(&mut self, doc: &Value, path: &str, mark: Mark, insert: bool, there: usize) {
        if path.is_empty() {
            *self = mark;
            return;
        }
        let Some((m, container, last)) = self.container(doc, path, true) else { return };
        match container {
            Value::Array(items) => {
                let len = items.len().saturating_sub(there);
                let Some(i) = (if last == "-" { Some(len) } else { last.parse::<usize>().ok() }) else { return };
                // Past the end, the operation fails when it is applied, with JSON Patch's own error;
                // no marks are made for items it never adds (an index of billions would make them).
                if i > len {
                    return;
                }
                if !matches!(m.members, Members::Array(_)) {
                    m.members = Members::Array(vec![]);
                }
                let Members::Array(a) = &mut m.members else { return };
                if i < a.len() {
                    if insert {
                        a.insert(i, mark);
                    } else if let Some(slot) = a.get_mut(i) {
                        *slot = mark;
                    }
                } else {
                    a.resize_with(i, || Mark::inherited(m.origin));
                    a.push(mark);
                }
            }
            Value::Object(_) => {
                if !matches!(m.members, Members::Object(_)) {
                    m.members = Members::Object(BTreeMap::new());
                }
                if let Members::Object(o) = &mut m.members {
                    o.insert(last.to_string(), mark);
                }
            }
            _ => {}
        }
    }

    /// Take out the mark at `path` (an array's items after it move down one), answering it.
    fn take(&mut self, doc: &Value, path: &str) -> Mark {
        let Some((m, _, last)) = self.container(doc, path, false) else {
            return Mark::inherited(self.origin(path));
        };
        match &mut m.members {
            Members::Array(a) => last.parse::<usize>().ok().filter(|&i| i < a.len()).map(|i| a.remove(i)),
            Members::Object(o) => o.remove(last),
            Members::None => None,
        }
        .unwrap_or_else(|| Mark::inherited(m.origin))
    }

    /// An update can replace a whole layer or document. Preserve the claims of
    /// objects at the same positions that still name the same IDs. Only store
    /// the exceptions to the replacement's origin.
    fn keep_ids(&mut self, old: &Value, new: &Value, prior: &Mark) {
        let mut child = |key: &str, old: &Value, value: &Value| {
            let inherited = Mark::inherited(prior.origin);
            let before = prior.child(key).unwrap_or(&inherited);
            let mut m = Mark::inherited(self.origin);
            if key == "id" && old == value {
                m.origin = before.origin;
            } else if value.is_object() || value.is_array() {
                m.keep_ids(old, value, before);
            }
            if (m.origin != self.origin || m.links != self.origin || !matches!(m.members, Members::None))
                && let Some(slot) = self.member(new, key, true)
            {
                *slot = m;
            }
        };
        match (old, new) {
            (Value::Array(a), Value::Array(b)) => {
                for (i, (a, b)) in a.iter().zip(b).enumerate() {
                    child(&i.to_string(), a, b);
                }
            }
            (Value::Object(a), Value::Object(b)) => {
                for (k, v) in b {
                    if (k == "id" || v.is_object() || v.is_array())
                        && let Some(was) = a.get(k)
                    {
                        child(&k.replace('~', "~0").replace('/', "~1"), was, v);
                    }
                }
                // After remove /id the name survives only in the marks.
                // An in-place update that still omits it keeps that name.
                if !b.contains_key("id")
                    && let Some(id) = prior.child("id").filter(|m| m.removed.is_some())
                    && let Some(slot) = self.member(new, "id", true)
                {
                    *slot = id.clone();
                }
                if b.contains_key("kind") && a.get("id") == b.get("id") {
                    self.links = prior.links;
                }
            }
            _ => {}
        }
    }

    /// Give each incoming group a new identity in the same order. Keep
    /// its source so a connector copied alone can still find its target.
    fn rebase(&mut self, operation: usize, copies: &mut Vec<(usize, usize)>, limit: usize) -> Option<()> {
        fn walk(mark: &mut Mark, visit: &mut impl FnMut(&mut usize)) {
            visit(&mut mark.origin);
            visit(&mut mark.links);
            match &mut mark.members {
                Members::Object(o) => o.values_mut().for_each(|m| walk(m, visit)),
                Members::Array(a) => a.iter_mut().for_each(|m| walk(m, visit)),
                Members::None => {}
            }
        }
        let mut groups = BTreeMap::new();
        walk(self, &mut |old| {
            groups.insert(*old, 0);
        });
        if groups.len() > limit - copies.len() {
            return None;
        }
        for (&old, group) in &mut groups {
            *group = copies.len();
            copies.push((operation, old));
        }
        walk(self, &mut |old| *old = groups[old]);
        self.written = true;
        Some(())
    }

    /// Note the operation before applying it. A move puts its mark back
    /// at the destination once the source is gone.
    fn before(&mut self, name: &str, path: &str, from: &str, doc: &Value, mark: Mark) -> Option<Mark> {
        match name {
            "add" | "copy" => self.put(doc, path, mark, true, 0),
            "replace" => self.put(doc, path, mark, false, 0),
            "remove" => {
                let mut old = self.take(doc, path);
                if path.ends_with("/id")
                    && let Some(id) = doc.pointer(path).and_then(Value::as_u64)
                {
                    // Keep the target name only in the marks. The JSON really
                    // loses its ID and receives a fresh one on commit.
                    old.removed = std::num::NonZeroU64::new(id);
                    old.written = false;
                    self.put(doc, path, old, false, 0);
                }
            }
            "move" if from != path => {
                let mut moved = self.take(doc, from);
                moved.written = true;
                return Some(moved);
            }
            _ => {}
        }
        None
    }
}

/// Give every artboard and every object of the patched document's art without an `id` the id 0,
/// which the patch's artboard ids and `Document::give_fresh_ids` then replace with a fresh one. Only where the model keeps its
/// objects: the layers, the art of symbols, graph designs and pattern swatches, and inside an
/// object its opacity mask's art and its members (`children`, an envelope's `content`, a
/// repeat's `source`); other JSON (an effect's parameters, foreign data) is left as it is.
fn give_missing_ids(doc: &mut Value) {
    fn node(v: &mut Value) {
        let Value::Object(o) = v else { return };
        o.entry("id").or_insert(json!(0));
        if let Some(art) = o.get_mut("mask").and_then(|m| m.get_mut("art")) {
            node(art);
        }
        if let Some(Value::Object(kind)) = o.get_mut("kind") {
            for key in ["children", "content", "source"] {
                if let Some(Value::Array(members)) = kind.get_mut(key) {
                    members.iter_mut().for_each(node);
                }
            }
        }
    }
    let Value::Object(d) = doc else { return };
    if let Some(Value::Array(artboards)) = d.get_mut("artboards") {
        for a in artboards.iter_mut().filter_map(Value::as_object_mut) {
            a.entry("id").or_insert(json!(0));
        }
    }
    if let Some(Value::Array(layers)) = d.get_mut("layers") {
        layers.iter_mut().for_each(node);
    }
    for key in ["symbols", "graph_designs"] {
        if let Some(Value::Array(defs)) = d.get_mut(key) {
            defs.iter_mut().filter_map(|def| def.get_mut("art")).for_each(node);
        }
    }
    if let Some(Value::Array(patterns)) = d.get_mut("patterns") {
        for art in patterns.iter_mut().filter_map(|p| p.get_mut("art")).filter_map(Value::as_array_mut) {
            art.iter_mut().for_each(node);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(doc: Value, patch: Value) -> Result<Applied, String> {
        apply(&json!({"patch": patch}), doc)
    }

    #[test]
    fn objects_added_without_an_id_get_id_0_where_the_model_keeps_objects_only() {
        let doc = json!({"layers": [{"id": 1, "kind": {"type": "layer", "children": []}}], "symbols": [{"name": "s", "art": {"id": 2, "kind": {"type": "group", "children": []}}}]});
        let a = applied(
            doc,
            json!([
                {"op": "add", "path": "/layers/0/kind/children/-", "value": {"kind": {"type": "envelope", "content": [{"kind": {"type": "path"}}]}, "mask": {"art": {"kind": {"type": "path"}}}}},
                {"op": "add", "path": "/symbols/0/art/kind/children/-", "value": {"kind": {"type": "repeat", "source": [{"kind": {"type": "path"}}]}, "appearance": {"kind": {"type": "x"}}}}
            ]),
        )
        .unwrap();
        let v = &a.value;
        let added = &v["layers"][0]["kind"]["children"][0];
        assert_eq!((&added["id"], &added["kind"]["content"][0]["id"], &added["mask"]["art"]["id"]), (&json!(0), &json!(0), &json!(0)));
        let repeat = &v["symbols"][0]["art"]["kind"]["children"][0];
        assert_eq!((&repeat["id"], &repeat["kind"]["source"][0]["id"]), (&json!(0), &json!(0)));
        assert!(repeat["appearance"].get("id").is_none(), "an appearance is not an object of the art");
        assert!(a.added("/layers/0/kind/children/0/kind/content/0") && a.added("/symbols/0/art/kind/children/0"));
        assert!(!a.added("/layers/0") && !a.added("/symbols/0/art"));
    }

    #[test]
    fn a_copy_placed_before_what_it_copies_is_the_added_one() {
        let doc = json!({"layers": [{"id": 1, "kind": {"type": "layer", "children": [{"id": 2, "kind": {"type": "path"}}, {"id": 3, "kind": {"type": "path"}}]}}]});
        let a = applied(
            doc,
            json!([
                {"op": "copy", "from": "/layers/0/kind/children/1", "path": "/layers/0/kind/children/0"},
                {"op": "add", "path": "/layers/0/kind/children/0", "value": {"id": 9, "kind": {"type": "path"}}},
                {"op": "move", "from": "/layers/0/kind/children/1", "path": "/layers/0/kind/children/-"},
                {"op": "remove", "path": "/layers/0/kind/children/0"}
            ]),
        )
        .unwrap();
        let ids: Vec<&Value> = a.value["layers"][0]["kind"]["children"].as_array().unwrap().iter().map(|c| &c["id"]).collect();
        assert_eq!(ids, [&json!(2), &json!(3), &json!(3)]);
        let added: Vec<bool> = (0..3).map(|i| a.added(&format!("/layers/0/kind/children/{i}"))).collect();
        assert_eq!(added, [false, false, true], "the copy, moved last, is still the added one");
    }

    #[test]
    fn a_copy_moved_through_an_array_its_removal_shifts_is_still_the_added_one() {
        let layer = |id: u32, kids: &[u32]| json!({"id": id, "kind": {"type": "layer", "children": kids.iter().map(|k| json!({"id": k})).collect::<Vec<_>>()}});
        let a = applied(
            json!({"layers": [layer(1, &[11, 12, 13]), layer(2, &[21])]}),
            json!([
                {"op": "copy", "from": "/layers/1/kind/children/0", "path": "/layers/0"},
                // With it gone from the start, layer 2 is `/layers/1`.
                {"op": "move", "from": "/layers/0", "path": "/layers/1/kind/children/-"}
            ]),
        )
        .unwrap();
        assert_eq!(a.value["layers"][1]["kind"]["children"], json!([{"id": 21}, {"id": 21}]));
        assert_eq!(a.written(), ["/layers/1/kind/children/1"]);
        assert!(a.added("/layers/1/kind/children/1") && !a.added("/layers/1/kind/children/0") && !a.added("/layers/0"));
    }

    #[test]
    fn an_index_past_the_end_of_an_array_makes_no_marks_and_is_refused() {
        let doc = json!({"layers": [{"id": 1, "kind": {"type": "layer", "children": [{"id": 2, "kind": {"type": "path"}}]}}]});
        // The marks hold nothing for items the patch did not put: the index is checked first.
        fn total(m: &Mark) -> usize {
            1 + match &m.members {
                Members::None => 0,
                Members::Object(o) => o.values().map(total).sum(),
                Members::Array(a) => a.iter().map(total).sum(),
            }
        }
        // As few as a put that finds no place at all (an index that is no number) makes: the marks
        // of the containers on the way.
        let (mut past, mut none) = (Mark::default(), Mark::default());
        past.put(&doc, "/layers/0/kind/children/5", Mark::new(true), true, 0);
        none.put(&doc, "/layers/0/kind/children/x", Mark::new(true), true, 0);
        assert_eq!(total(&past), total(&none), "a put past the end made marks for items it did not add");
        let err = applied(doc.clone(), json!([{"op": "add", "path": "/layers/0/kind/children/4000000000", "value": {}}])).err().unwrap();
        assert!(err.starts_with("operation 0 (add)"), "{err}");
        // The end itself and `-` still append.
        let a = applied(doc, json!([{"op": "add", "path": "/layers/0/kind/children/1", "value": {"kind": {"type": "path"}}}, {"op": "add", "path": "/layers/0/kind/children/-", "value": {"kind": {"type": "path"}}}])).unwrap();
        assert_eq!(a.value["layers"][0]["kind"]["children"].as_array().unwrap().len(), 3);
        assert!(a.added("/layers/0/kind/children/1") && a.added("/layers/0/kind/children/2") && !a.added("/layers/0/kind/children/0"));
    }

    #[test]
    fn replacing_values_in_a_patch_releases_their_space() {
        let original = json!({"a": 1, "b": [2, 3]});
        let limit = count(&original, usize::MAX);
        for ops in [
            json!([{"op":"move", "from":"/a", "path":"/b"}, {"op":"add","path":"/c","value":[4,5]}]),
            json!([{"op":"add","path":"","value":original}]),
        ] {
            let result = apply_limited(&json!({"patch":ops}), original.clone(), limit).unwrap();
            assert_eq!(count(&result.value, usize::MAX), limit);
        }
    }

    #[test]
    fn copies_that_would_double_the_document_past_the_budget_are_refused() {
        let mut patch = vec![json!({"op": "add", "path": "/a", "value": [0, 1]})];
        for _ in 0..40 {
            patch.push(json!({"op": "copy", "from": "/a", "path": "/a/-"}));
        }
        let err = applied(json!({"layers": []}), Value::Array(patch)).err().unwrap();
        assert!(err.contains("nest") || err.contains("values"), "{err}");
        let mut patch = vec![json!({"op": "add", "path": "/a", "value": {"b": [0, 1, 2, 3]}})];
        for i in 0..40 {
            patch.push(json!({"op": "copy", "from": "/a", "path": format!("/c{i}")}));
            patch.push(json!({"op": "copy", "from": "/a", "path": "/a/b/-"}));
        }
        let err = applied(json!({"layers": []}), Value::Array(patch)).err().unwrap();
        assert!(err.contains(&format!("more than {MAX_VALUES} values")), "{err}");
    }

    #[test]
    fn nesting_past_what_a_file_holds_is_refused() {
        let mut deep = json!(0);
        for _ in 0..MAX_NESTING {
            deep = json!([deep]);
        }
        let err = applied(json!({"layers": []}), json!([{"op": "add", "path": "/x", "value": deep}])).err().unwrap();
        assert!(err.starts_with("operation 0 (add)") && err.contains("nest"), "{err}");
    }

    #[test]
    fn nesting_up_to_what_a_saved_file_holds_is_allowed() {
        let mut deep = json!(0);
        for _ in 0..MAX_NESTING - 1 {
            deep = json!([deep]);
        }
        let a = applied(json!({"layers": []}), json!([{"op": "add", "path": "/x", "value": deep}])).unwrap();
        assert_eq!(nesting(&a.value), MAX_NESTING);
        // A saved file holds the document one level down, and its reader takes 128 levels.
        let file = json!({"version": 1, "document": a.value});
        assert!(serde_json::from_str::<Value>(&file.to_string()).is_ok());
        let one_more = json!({"version": 1, "document": {"x": [file["document"]["x"].clone()]}});
        assert!(serde_json::from_str::<Value>(&one_more.to_string()).is_err(), "the reader's limit is where MAX_NESTING says");
    }

    #[test]
    fn test_does_not_round_a_large_integer_to_a_nearby_float() {
        let p = json!({"patch":[{"op":"test","path":"/id","value":9007199254740992.0}]});
        assert!(apply(&p, json!({"id":9007199254740993_u64})).is_err());
        assert!(apply(&p, json!({"id":9007199254740992_u64})).is_ok());
    }

    #[test]
    fn test_compares_numbers_by_value() {
        let doc = json!({"a": {"x": 1, "y": [2.0, {"z": -3}]}});
        let ok = json!([{"op": "test", "path": "/a", "value": {"y": [2, {"z": -3.0}], "x": 1.0}}]);
        assert!(applied(doc.clone(), ok).is_ok());
        for wrong in [json!({"x": 1.5, "y": [2, {"z": -3}]}), json!({"x": 1, "y": [2]}), json!({"x": "1", "y": [2, {"z": -3}]})] {
            assert!(applied(doc.clone(), json!([{"op": "test", "path": "/a", "value": wrong}])).is_err(), "{wrong}");
        }
        assert!(applied(doc, json!([{"op": "test", "path": "/b", "value": 1}])).is_err(), "nothing to test");
    }

    #[test]
    fn a_patch_past_the_most_operations_is_refused() {
        let ops: Vec<Value> = (0..=MAX_OPS).map(|_| json!({"op": "test", "path": "/a", "value": 1})).collect();
        let err = applied(json!({"a": 1}), Value::Array(ops)).err().unwrap();
        assert!(err.contains(&format!("at most {MAX_OPS}")), "{err}");
    }

    #[test]
    fn what_a_patch_wrote_is_followed_through_moves_and_removals() {
        let doc = json!({"a": [{"id": 1}, {"id": 2}, {"id": 3}], "b": {"c": {"id": 4}}});
        let a = applied(
            doc,
            json!([
                // Something new inside a value moved: the new one only.
                {"op": "move", "from": "/b/c", "path": "/a/1"},
                {"op": "add", "path": "/a/1/kids", "value": [{"id": 5}]},
                // Out of a new value, still new.
                {"op": "add", "path": "/n", "value": {"inner": {"id": 6}}},
                {"op": "move", "from": "/n/inner", "path": "/a/0"},
                {"op": "remove", "path": "/n"},
                // The items after one removed move down.
                {"op": "remove", "path": "/a/1"}
            ]),
        )
        .unwrap();
        let ids: Vec<&Value> = a.value["a"].as_array().unwrap().iter().map(|v| &v["id"]).collect();
        assert_eq!(ids, [&json!(6), &json!(4), &json!(2), &json!(3)]);
        let added: Vec<bool> = ["/a/0", "/a/1", "/a/1/kids/0", "/a/2", "/b"].iter().map(|p| a.added(p)).collect();
        assert_eq!(added, [true, false, true, false, false]);
        let mut written = a.written();
        written.sort();
        assert_eq!(written, ["/a/0", "/a/1"]);
    }

    #[test]
    fn copies_that_replace_each_other_are_bounded_too() {
        // The document stays small. What the patch remembers of each copy must as well.
        let mut ops: Vec<Value> = (0..40).map(|i| json!({"op": "add", "path": "/a/-", "value": i})).collect();
        ops.extend((0..100).map(|_| json!({"op": "copy", "from": "/a", "path": "/b"})));
        let err = apply_limited(&json!({"patch": ops}), json!({"a": [], "b": 0}), 500).map(|a| a.copies.len()).unwrap_err();
        assert!(err.contains("copies more than 500"), "{err}");
    }

    #[test]
    fn replacing_values_cannot_extend_a_full_copy_history() {
        let mut ops = vec![json!({"op":"copy","from":"/a","path":"/b"}); 7];
        ops.push(json!({"op":"replace","path":"/a","value":2}));
        let result = apply_limited(&json!({"patch":ops}), json!({"a":1,"b":0}), 8);
        assert!(result.is_err(), "the history outgrew its limit");
    }
}
