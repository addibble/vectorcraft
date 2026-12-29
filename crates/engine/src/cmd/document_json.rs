//! `document.query`, `document.schema` and `document.jsonPatch`: the document model's JSON read and
//! changed a part at a time ([`crate::document_json`]).
//!
//! `document.jsonPatch` changes any part of the model at the JSON Pointers `document.query` answers.
//! `document.patch` (`cmd/patch.rs`) changes objects by their ids, for a client that keeps a copy of
//! the art.

mod images;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use vectorcraft_doc::{ClippingPathAt, Document, Node, NodeId};
use vectorcraft_format::{FormatError, put_clipping_paths};

use self::images::Pictures;
use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::document_json::{patch, query, saved_form, schema};
use crate::{Result, Session};

const JSON_PATCH: &str = "document.jsonPatch";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "document.query", "Query Document", [], None, "{path: a JSONPath (RFC 9535) over the document model's JSON as a saved file holds it (a field at its default may be left out; document.schema lists every field; a clip's clipping path is its first child); such as `$.artboards[*].name`; `$.layers[0].kind.children[?@.kind.type == 'path'].id`; `$..[?@.name == 'logo']` (document.schema describes the model), limit?: at most this many matches (default 100; 0 counts only), offset?: matches skipped first, depth?: levels of each match's value shown; containers below summarized as `{…n keys}` or `[…n items]` (default all), layout?: compact (default) or pretty; how the caller writes the answer; the 1 MiB limit counts it so} → {matches: [{path: the match's normalized path, pointer: the same as a JSON Pointer (what document.jsonPatch takes), value}], total}; an answer that would come to more than 1 MiB is an error asking for a narrower query", has_doc, doc_query),
        cmd!(
            "document.jsonPatch",
            "Patch Document JSON",
            [],
            None,
            "{patch: a JSON Patch (RFC 6902); an array of operations (add; remove; replace; move; copy; test) with JSON Pointer paths (RFC 6901) into the document model's JSON as document.query points at it (each match's `pointer`; a field the model leaves out at its default is set with add; replace and test need it present); applied in order; all or none; the result must be a document a file can hold (values in range; at most 126 levels deep; keys the model has; placement.preserve accepts subject and writes fit with preserve_subject true; at least one artboard; ruler guides directly in layers, kept above their art; a standard canvas only where document.setup would make it one); at most 65536 operations; the patch tracks at most as many groups of IDs as the document can hold JSON values (including earlier copies since replaced); test compares numbers by value; the pictures (`/images`) are not patchable as JSON; give missing pictures in `images` (a new embedding requires the full picture; a missing linked picture is noted); an object or artboard added without an `id` (or a copy whose id another one has; the original keeps its own even when added earlier in this patch or moved or updated in place with the same id) gets a fresh one; moved connectors and dimensions keep their targets (even when copied together and moved onto separate layers or copied again inside a layer or given fresh ids by removing their id fields); a link copied alone keeps the target in its own diagram through id removal and in-place updates even after a move of the link’s id; copying an id field alone does not transfer connections; only a successful patch reserves generated and explicit artboard ids across undo; locked art changes as any other; refused in an editing mode (opacity mask, symbol or Puppet Warp) and while automation read roots are in force (use the document's commands there); typing or a drag or a dialog's preview in progress ends first as command.batch ends it, images?: [{mime: image/…, dataBase64}] (at most 64 and 256 MiB in all; the files of the pictures that the patched images show under keys the document lacks: a PNG or JPEG or GIF or WebP file is kept as it is and its key is `img` with the 16 hex digits of the 64-bit FNV-1a hash of its bytes; any other file or one that EXIF turns is written again and its key is what file.place gives it; refused when no image shows it or one shows it at another pixel size or a linked image that the patch changed names another file by its link's hash or size or records a modified time; taken only by a patch run on its own or as a command.batch step), imageKeys?: [at most 64 picture keys] (what the journal keeps in place of images: the patch is refused where the document does not hold each in full), label?: the undo step's name (default Patch)} → {applied: operations, freshIds: how many objects were given an id, newIds: their ids, newArtboardIds: the artboards', keys?: the keys of the images given, warnings?: what file.place warns of their size, madeStep: whether the patch made an undo step (false when it joined a batch's or an undo group's), historyStep: document.inspect's after it, notes?: missing linked pictures and changes made when reading the original document}; one undo step and one journal entry, so the patch is undone and replayed like any edit; to change objects by their ids from a copy of the art, use document.patch",
            has_doc,
            json_patch
        ),
        cmd!(query "document.schema", "Document Schema", [], None, "{type?: a type of the model to describe (default Document, the root), at?: a JSONPath (RFC 9535) into the active document as document.query reads it; describes the type of the value there (its first match; an enum as the variant the value's tag names), index?: true lists every type with a line each} → one type at a time, so a large model is read as needed: {type, description, properties: [{name, type, required?, default?, description}], variants?: [{tag|name, description, properties}] for an enum, types: [the types the properties refer to, to describe next]}", always, doc_schema),
    ]
}

/// The open document's JSON ([`saved_form`]) with its linked files named as `document.json` names
/// them: by file name only, past the folders a session that may read only some is given. What
/// document.query and document.schema's `at` read.
fn shown_form(st: &crate::DocState) -> std::result::Result<Value, FormatError> {
    vectorcraft_format::document_json(super::links::with_hidden_paths_named(&st.doc, super::links::LinkBase::of(st)).into_owned())
}

fn doc_query(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.query";
    let opts = query::opts(p).map_err(|e| bad(C, e))?;
    let value = shown_form(s.doc()?).map_err(|e| bad(C, e.to_string()))?;
    craft_jsonquery::query::from_params(&value, p, opts).map_err(|e| bad(C, e))
}

fn doc_schema(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.schema";
    // The document is read only for `at`.
    let document = || -> std::result::Result<Value, String> { shown_form(s.doc().map_err(|e| e.to_string())?).map_err(|e| e.to_string()) };
    schema::answer(p, document).map_err(|e| bad(C, e))
}

fn json_patch(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = JSON_PATCH;
    // A session confined to read roots is shown linked files outside them by file name only, so
    // the JSON it would patch is not the document's: patching is not offered there.
    if crate::file_access::current().is_some() {
        return Err(bad(
            C,
            "patching the document isn't offered while automation read roots are in force (the document's JSON names linked files outside them by file name only); use the document's commands instead",
        ));
    }
    let label = str_param(p, "label").filter(|l| !l.is_empty()).unwrap_or("Patch").to_string();
    // What can be refused whatever the document holds is, before anything in progress ends.
    patch::check(p).map_err(|e| bad(C, e))?;
    let pictures = Pictures::of(p)?;
    if pictures.gives_files() && !s.journals_own_params() {
        return Err(bad(
            C,
            "images are taken only by a patch run on its own or as a command.batch step: a preview or another command would keep their bytes in the journal",
        ));
    }
    let doc = &s.doc()?.doc;
    // An editing mode keeps what it edits outside the saved form (the art of the symbol or mask
    // on its editing layer, the pins), so the JSON a patch changes is not all of the document.
    if doc.mask_edit.is_some() || doc.symbol_edit.is_some() || doc.puppet.is_some() {
        return Err(bad(
            C,
            "the document is in opacity-mask, symbol or Puppet Warp editing; leave it first (its JSON does not hold what that mode edits)",
        ));
    }
    if writes_images(p) {
        return Err(bad(
            C,
            "the document's pictures (`/images`) are not patchable: their bytes are not in its JSON; give a picture as images beside the patch, or place or relink it with its commands",
        ));
    }
    end_edits_in_progress(s)?;
    let before = Arc::clone(&s.doc()?.doc);
    let moves = s.doc()?.history.moves();
    // An open document that is not itself as its saved file would read (one imported, or made
    // before a range was checked) is patched as reading would make it: what reading changes is
    // noted in the answer, and what the patch changes is held to the file's ranges.
    let (base, mut notes) = as_read(&before).map_err(|e| bad(C, format!("the document does not read back as a file: {e}")))?;
    let mut applied = patch::apply(p, saved_form(&base).map_err(|e| bad(C, e.to_string()))?).map_err(|e| bad(C, e))?;
    // What the patch wrote, to find keys the model does not have once it is read.
    let written: Vec<(String, Value)> = applied.written().into_iter().filter_map(|w| applied.value.pointer(&w).cloned().map(|v| (w, v))).collect();
    let unloadable = |e: FormatError| bad(C, format!("the patched document does not load: {e}"));
    // Its clipping paths stay where the JSON has them, first, until its objects have been found by
    // their pointers.
    let mut doc = vectorcraft_format::read_document_json(std::mem::take(&mut applied.value)).map_err(unloadable)?;
    if doc.mask_edit.is_some() {
        return Err(bad(C, "`mask_edit` is opacity-mask editing's state, not part of the document; enter mask editing with its command"));
    }
    // How the document is viewed is the session's while it is open, and a save writes the session's: a
    // change here would be answered and then lost.
    let viewed = [
        ("transparency_grid", doc.transparency_grid != base.transparency_grid),
        ("last_view", doc.last_view != base.last_view),
        ("layers_open", doc.layers_open != base.layers_open),
    ];
    if let Some((at, _)) = viewed.iter().find(|(_, changed)| *changed) {
        return Err(bad(
            C,
            format!(
                "`{at}` is how the open document is viewed, which the session keeps and a save writes; change it with the view's or the Layers panel's commands"
            ),
        ));
    }
    // What reading drops or changes of what the patch wrote is refused, not lost. (Before anything
    // moves what the patch wrote: tidying the ruler guides below.)
    match unread(&doc, &base, &written, &mut notes).map_err(|e| bad(C, e.to_string()))? {
        None => {}
        Some(Unread::NoField(at)) => {
            return Err(bad(
                C,
                format!(
                    "`{at}` is not a field of the document model (reading the patched document drops it); document.schema lists each type's fields"
                ),
            ));
        }
        Some(Unread::Changed { at, reads: Some(reads) }) => {
            return Err(bad(C, format!("the value written at `{at}` is not one its field holds: reading the patched document makes it {reads}")));
        }
        Some(Unread::Changed { at, reads: None }) => {
            return Err(bad(C, format!("the value written at `{at}` is not one its field holds: reading the patched document drops it")));
        }
    }
    if doc.artboards.is_empty() && !base.artboards.is_empty() {
        return Err(bad(C, "a document needs at least one artboard"));
    }
    keep_unsaved(&mut doc, &before);
    // Ids the patch repeats, leaves out or takes back from what was deleted: fresh ones, the
    // copy's, never the original's. The counter never goes down, whatever the patch wrote in it.
    let artboard_ids = fresh_artboard_ids(&mut doc, &base, |i| applied.origin(&format!("/artboards/{i}/id")));
    doc.raise_next_id(before.peek_next_id());
    let mut fresh = doc
        .give_fresh_ids_in_patch(|p| applied.object_origin(p), &applied.copies)
        .ok_or_else(|| bad(C, "the document has no object ids left to give"))?;
    doc.fix_next_id();
    // The canvas changes as Document Setup changes it: to a standard one only when all of the
    // document lies within its limit.
    if base.canvas.is_infinite() && !doc.canvas.is_infinite() {
        super::docsetup::to_standard_check(&doc, C)?;
        doc.recenter_canvas();
    }
    // A deleted object leaves a saved selection naming it, as Delete does.
    doc.tidy_saved_selections();
    // Ruler guides go above their layer's art, as reading a file puts them: art added at the end
    // of a layer that holds guides goes below them. One anywhere else is refused.
    if doc.tidy_ruler_guides() > 0 {
        return Err(bad(C, "a ruler guide goes directly in a layer or sublayer, not in a group, another object, a symbol or a pattern"));
    }
    doc.version = doc.version.max(vectorcraft_doc::FORMAT_VERSION);
    let mut doc = read_back(doc, "keep values in their ranges")?;
    let (keys, numbered) = pictures.keep(&mut doc, &before, &mut notes)?;
    if !keys.is_empty() {
        put_clipping_paths(&mut doc, ClippingPathAt::First);
        doc = read_back(doc, "its pictures made it so")?;
        fresh.extend(numbered);
    }
    // All of its type is measured here, in the fonts there are now.
    let fonts = super::fonts::generation();
    Session::refresh_text_bounds(&mut doc);
    doc.type_measured.set(fonts);
    // What the patch left as it was stays shared with the undo history.
    share_unchanged(&mut doc, &before);
    super::links::note_given(&mut doc, super::links::shown_files(&before), |_, _| false);
    let warnings: BTreeSet<String> = keys.iter().filter_map(|k| super::fileio::size_note(&doc.stored_picture(k)?.bytes)).collect();
    let retired = doc.retired_artboard_id.get();
    doc.retired_artboard_id = before.retired_artboard_id.clone();
    s.edit(&label, |d, sel| {
        *d = doc;
        // What was selected may be gone or changed beyond recognition.
        sel.clear();
        Ok(())
    })?;
    before.retired_artboard_id.raise(retired);
    let now = s.doc()?.history.moves();
    let mut answer = json!({"applied": applied.ops, "freshIds": fresh.len(), "newIds": fresh, "newArtboardIds": artboard_ids, "madeStep": now != moves, "historyStep": now});
    if pictures.gives_files() {
        // The document holds the pictures now, so the journal keeps their keys.
        s.note_journal("imageKeys", json!(keys));
        s.note_journal("images", Value::Null);
        answer["keys"] = json!(keys);
    }
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
    }
    if !notes.is_empty() {
        answer["notes"] = json!(notes);
    }
    Ok(answer)
}

/// Ends the drag, the typing or the dialog's preview in progress before a patch run on its own, as
/// `command.batch` does: its step comes before the patch's, which would otherwise be a part of it.
/// The Type tool's edit ends too, since the patch clears the selection it edits; a tool lent to
/// another stays lent.
fn end_edits_in_progress(s: &mut Session) -> Result<()> {
    if s.previewing || s.batch_stash.is_some() {
        return Ok(());
    }
    if s.in_interaction() {
        super::edit::settle_interaction(s)?;
    }
    if s.tool_wants_text() {
        s.end_text_edit();
    }
    Ok(())
}

/// `doc`, whose clipping paths are first as in a file, as reading its file makes it. Refused, saying
/// `why`, when that changes it: a value is out of range or the art can't be held.
fn read_back(doc: Document, why: &str) -> Result<Document> {
    let mut read = doc.clone();
    let notes = vectorcraft_format::fix_read(&mut read).map_err(|e| bad(JSON_PATCH, format!("the patched document does not load: {e}")))?;
    let Some(at) = changed_by_reading(&doc, &read).map_err(|e| bad(JSON_PATCH, e.to_string()))? else { return Ok(read) };
    let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) };
    Err(bad(JSON_PATCH, format!("the patched document is not one a file can hold: reading it back would change `{at}`{notes}; {why}")))
}

/// Whether the patch in `p` reads or writes under `/images`: the pictures' bytes are not in the
/// JSON, so what it wrote there would be answered and then dropped.
fn writes_images(p: &Value) -> bool {
    let under_images = |at: &str| at == "/images" || at.starts_with("/images/");
    p.get("patch").and_then(Value::as_array).into_iter().flatten().any(|op| {
        // A value written at the root holds the document's `images` as one under it does.
        let whole = op.get("path").and_then(Value::as_str) == Some("")
            && op.get("value").and_then(Value::as_object).is_some_and(|v| v.contains_key("images"));
        whole || ["path", "from"].iter().any(|k| op.get(*k).and_then(Value::as_str).is_some_and(under_images))
    })
}

/// Gives `doc`, read from the JSON of `before`, what `before` keeps without saving it: its
/// pictures' bytes, and what the session knows of the file it came from and of its links.
fn keep_unsaved(doc: &mut Document, before: &Document) {
    doc.images = before.images.clone();
    // Keep allocations private until the edit succeeds. The live counter is shared with undo.
    doc.retired_artboard_id.raise(before.retired_artboard_id.get());
    doc.opened_artboard = before.opened_artboard;
    doc.units_from_file = before.units_from_file;
    doc.profile_owners = before.profile_owners.clone();
    doc.unresolved_fonts = before.unresolved_fonts.clone();
    doc.link_given = before.link_given.clone();
}

/// `before` as reading its saved file would make it, with what reading changed of its JSON.
fn as_read(before: &Document) -> std::result::Result<(Document, Vec<String>), FormatError> {
    let mut d = before.clone();
    d.tidy_saved_selections();
    d.version = d.version.max(vectorcraft_doc::FORMAT_VERSION);
    put_clipping_paths(&mut d, ClippingPathAt::First);
    let mut read = d.clone();
    let mut notes = vectorcraft_format::fix_read(&mut read)?;
    match changed_by_reading(&d, &read)? {
        Some(at) => notes.insert(0, format!("the document was first made as reading its file makes it, which changed `{at}`")),
        None => notes.clear(),
    }
    Ok((read, notes))
}

/// The first JSON Pointer at which [`vectorcraft_format::fix_read`] changed `d`, whose clipping
/// paths are first as in a file, into `read`; `None` when it changed none of its JSON.
fn changed_by_reading(d: &Document, read: &Document) -> std::result::Result<Option<String>, FormatError> {
    let mut again = read.clone();
    put_clipping_paths(&mut again, ClippingPathAt::First);
    if again == *d {
        return Ok(None);
    }
    Ok(first_difference(&saved_form(d)?, &saved_form(&again)?, String::new()))
}

/// What reading did not keep of what a patch wrote.
enum Unread {
    /// A key, by its pointer, of no field.
    NoField(String),
    /// The value at `at`, which the document holds as `reads` (its JSON, shortened), or not at all.
    Changed { at: String, reads: Option<String> },
}

/// The first thing the patch wrote (`written`: each value's pointer and JSON) that the patched
/// document `doc`, read from it, does not have: a key of no field, or a value its field does not
/// hold, which reading clamps, cuts or drops. A top-level key the document keeps for a newer version
/// only (`Document::extra`) counts as dropped too, unless `base` kept it already. Where `doc` holds a
/// value of another form than the one written (a field read from either), nothing below it is
/// compared. A field the model leaves out at its default shows no value to compare: a list written
/// there was dropped, and any other value than an empty one is told in `notes`. `doc` is as it was
/// read, each clip's clipping path first, so the pointers of `written` are its objects'.
fn unread(doc: &Document, base: &Document, written: &[(String, Value)], notes: &mut Vec<String>) -> serde_json::Result<Option<Unread>> {
    if let Some(k) = doc.extra.keys().find(|k| !base.extra.contains_key(*k)) {
        return Ok(Some(Unread::NoField(format!("/{}", token(k)))));
    }
    if written.is_empty() {
        return Ok(None);
    }
    let out = serde_json::to_value(doc)?;
    // A value the document's JSON leaves out: no field, or a field at its default.
    let mut absent = |at: &str, w: &Value| {
        if crate::document_json::schema::unknown_field(&out, at) {
            return Some(Unread::NoField(at.to_string()));
        }
        // Its own keys are checked too.
        if let Some(bad) = crate::document_json::schema::unknown_key_within(&out, at, w) {
            return Some(Unread::NoField(bad));
        }
        left_out(w, at, notes).map(|at| Unread::Changed { at, reads: None })
    };
    for (at, w) in written {
        let Some(o) = out.pointer(at) else {
            if let Some(bad) = absent(at, w) {
                return Ok(Some(bad));
            }
            continue;
        };
        let mut stack = vec![(w, o, at.clone())];
        while let Some((w, o, at)) = stack.pop() {
            match (w, o) {
                (Value::Object(w), Value::Object(o)) => {
                    for (k, v) in w {
                        let here = format!("{at}/{}", token(k));
                        match o.get(k) {
                            Some(x) => stack.push((v, x, here)),
                            None => {
                                if let Some(bad) = absent(&here, v) {
                                    return Ok(Some(bad));
                                }
                            }
                        }
                    }
                }
                (Value::Array(w), Value::Array(o)) if w.len() == o.len() => {
                    stack.extend(w.iter().zip(o).enumerate().map(|(i, (v, x))| (v, x, format!("{at}/{i}"))));
                }
                // PlacementOptions writes Subject in a form older readers understand.
                _ if w == "subject"
                    && o == "fit"
                    && at
                        .strip_suffix("/preserve")
                        .and_then(|parent| out.pointer(parent))
                        .is_some_and(|placement| placement["preserve_subject"] == true) => {}
                _ if same_value(w, o) => {}
                _ => return Ok(Some(Unread::Changed { at, reads: Some(shortened(o)) })),
            }
        }
    }
    Ok(None)
}

/// `key` as a token of a JSON Pointer.
fn token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Does a field read from `w` that serializes as `o` hold what `w` says? Numbers compare by value,
/// to the precision of a field of 32 bits. Null asks for a field's default, and a value of another
/// form is one the field reads and writes differently.
fn same_value(w: &Value, o: &Value) -> bool {
    match (w, o) {
        (Value::Null, _) => true,
        (_, Value::Null) => false,
        (Value::Number(a), Value::Number(b)) => {
            let whole = |n: &serde_json::Number| n.is_i64() || n.is_u64();
            let near = |a: f64, b: f64| (a - b).abs() <= a.abs().max(b.abs()) * f64::from(f32::EPSILON);
            a == b || (!(whole(a) && whole(b)) && a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| near(a, b)))
        }
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        // Lists of as many items were compared item by item.
        (Value::Array(_), Value::Array(_)) => false,
        _ => true,
    }
}

/// `v`'s JSON, cut to what a message can show.
fn shortened(v: &Value) -> String {
    const MOST: usize = 80;
    let text = v.to_string();
    if text.chars().count() <= MOST { text } else { format!("{}…", text.chars().take(MOST).collect::<String>()) }
}

/// The pointer of the first list with items in `w`, written at `at` where the document's JSON has
/// nothing: no field is left out holding one, so it was dropped. Any other value that is not empty
/// is noted in `notes`: the field's default, or one it doesn't hold.
fn left_out(w: &Value, at: &str, notes: &mut Vec<String>) -> Option<String> {
    match w {
        Value::Object(o) => o.iter().find_map(|(k, v)| left_out(v, &format!("{at}/{}", token(k)), notes)),
        Value::Array(a) => (!a.is_empty()).then(|| at.to_string()),
        Value::Null | Value::Bool(false) => None,
        Value::Number(n) if n.as_f64() == Some(0.0) => None,
        Value::String(s) if s.is_empty() => None,
        _ => {
            notes.push(format!(
                "`{at}` holds its default, which the document's JSON leaves out: {} is that, or a value the field doesn't hold",
                shortened(w)
            ));
            None
        }
    }
}

/// Give each artboard whose id another artboard has, or 0, or one `base` does not have that was
/// given out or deleted before ([`Document::retired_artboard_id`]), a fresh id; of those sharing
/// one, the original or the one introduced first keeps it. Answers the new ids.
fn fresh_artboard_ids(doc: &mut Document, base: &Document, origin: impl Fn(usize) -> usize) -> Vec<u32> {
    let had: BTreeSet<_> = base.artboards.iter().map(|a| a.id).collect();
    let now: BTreeSet<_> = doc.artboards.iter().map(|a| a.id).collect();
    for &gone in had.difference(&now) {
        doc.retire_artboard_id(gone);
    }
    let retired = doc.retired_artboard_id.get();
    let mut taken = BTreeSet::new();
    let mut renumber = vec![];
    let mut order: Vec<_> = (0..doc.artboards.len()).collect();
    order.sort_by_cached_key(|&i| origin(i));
    for i in order {
        let id = doc.artboards[i].id;
        if id == 0 || (id <= retired && !had.contains(&id)) || !taken.insert(id) {
            renumber.push(i);
        }
    }
    renumber.sort_unstable();
    let mut fresh = vec![];
    for i in renumber {
        let id = doc.next_artboard_id_above(now.last().copied());
        if let Some(a) = doc.artboards.get_mut(i) {
            a.id = id;
            fresh.push(id);
        }
    }
    // An explicit new id also stays taken if this patch is undone.
    if let Some(&id) = now.difference(&had).last() {
        doc.retired_artboard_id.raise(id);
    }
    fresh
}

/// The first JSON Pointer where `a` and `b` differ, `None` when they don't.
fn first_difference(a: &Value, b: &Value, at: String) -> Option<String> {
    match (a, b) {
        _ if a == b => None,
        (Value::Object(x), Value::Object(y)) => x
            .iter()
            .find_map(|(k, v)| y.get(k).map_or(Some(format!("{at}/{k}")), |w| first_difference(v, w, format!("{at}/{k}"))))
            .or_else(|| y.keys().find(|k| !x.contains_key(*k)).map(|k| format!("{at}/{k}"))),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).enumerate().find_map(|(i, (v, w))| first_difference(v, w, format!("{at}/{i}")))
        }
        _ => Some(at),
    }
}

/// `doc`'s art, wherever it equals `before`'s, the very objects `before` holds, so the undo
/// history keeps one copy of what a patch did not change.
fn share_unchanged(doc: &mut Document, before: &Document) {
    fn share(n: &mut Arc<Node>, old: &Arc<Node>) {
        if Arc::ptr_eq(n, old) {
            return;
        }
        if **n == **old {
            *n = Arc::clone(old);
            return;
        }
        let Some(old_children) = old.children() else { return };
        let by_id: HashMap<NodeId, &Arc<Node>> = old_children.iter().map(|c| (c.id, c)).collect();
        if let Some(children) = Arc::make_mut(n).children_mut() {
            for c in children {
                if let Some(old) = by_id.get(&c.id) {
                    share(c, old);
                }
            }
        }
    }
    let old_layers: HashMap<NodeId, &Arc<Node>> = before.layers.iter().map(|l| (l.id, l)).collect();
    for l in &mut doc.layers {
        if let Some(old) = old_layers.get(&l.id) {
            share(l, old);
        }
    }
    for s in &mut doc.symbols {
        if let Some(old) = before.symbols.iter().find(|o| o.name == s.name) {
            share(&mut s.art, &old.art);
        }
    }
}
