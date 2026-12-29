//! The pictures a `document.jsonPatch` gives for its images to show. Their bytes are not in the
//! JSON, so they come beside the patch in the form `document.patch` takes them, and the journal
//! keeps their keys in their place.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;
use vectorcraft_brush::stored_art::StoredArt;
use vectorcraft_doc::{Document, ImageBlob, LinkInfo, NodeId, NodeKind, StoredRoot, links::hash_bytes, swatches::walk_with_masks};

use super::super::fileio::FileBytes;
use super::super::links::{kept_unread, readable, readable_and_kept, store_image, with_brush_art};
use super::super::{bad, patch, refresh_color_masks};
use super::JSON_PATCH;
use crate::Result;

/// The most pictures one patch takes.
pub(super) const MAX_IMAGES: usize = 64;

/// The most bytes of pictures one patch takes in all.
const MAX_BYTES: usize = 256 << 20;

/// The pictures of a patch as its params give them.
pub(super) enum Pictures {
    /// `images`: the pictures' files.
    Files(Vec<ImageBlob>),
    /// `imageKeys`: the keys the journal keeps in place of `images`.
    Held(Vec<String>),
}

impl Pictures {
    /// The pictures of the patch in `p`, their number and size checked before any is decoded.
    pub(super) fn of(p: &Value) -> Result<Self> {
        Self::within(p, MAX_BYTES)
    }

    /// [`Self::of`] with at most `max` bytes of pictures in all, counted from their base64.
    fn within(p: &Value, max: usize) -> Result<Self> {
        let list = |key: &str| {
            let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
            let list = v.as_array().ok_or_else(|| bad(JSON_PATCH, format!("{key} must be an array")))?;
            if list.len() > MAX_IMAGES {
                return Err(bad(JSON_PATCH, format!("at most {MAX_IMAGES} {key} a patch")));
            }
            Ok(Some(list))
        };
        match (list("images")?, list("imageKeys")?) {
            (Some(_), Some(_)) => Err(bad(JSON_PATCH, "imageKeys is what the journal keeps in place of images; give one or the other")),
            (None, Some(keys)) => {
                let key = |k: &Value| k.as_str().map(String::from).ok_or_else(|| bad(JSON_PATCH, "imageKeys: each is a picture's key"));
                Ok(Self::Held(keys.iter().map(key).collect::<Result<_>>()?))
            }
            (Some(images), None) => {
                let sizes = images.iter().filter_map(|i| i.get("dataBase64")?.as_str()).map(vectorcraft_format::base64_decoded_len);
                if sizes.sum::<u64>() > max as u64 {
                    return Err(bad(JSON_PATCH, format!("images are larger than {} MiB in all", max >> 20)));
                }
                Ok(Self::Files(images.iter().map(|i| patch::image(JSON_PATCH, i)).collect::<Result<_>>()?))
            }
            (None, None) => Ok(Self::Files(vec![])),
        }
    }

    /// Whether the patch gives the bytes of a picture.
    pub(super) fn gives_files(&self) -> bool {
        matches!(self, Self::Files(files) if !files.is_empty())
    }

    /// Keeps the pictures in the patched `doc`, made from `before`, where its images show them →
    /// their keys, in order, and the ids that the art of the stored brushes was given.
    pub(super) fn keep(&self, doc: &mut Document, before: &Document, notes: &mut Vec<String>) -> Result<(Vec<String>, Vec<NodeId>)> {
        let shown = shown_keys(doc, before);
        let keys = match self {
            Self::Files(files) => keep_files(doc, files, &shown)?,
            Self::Held(keys) => {
                keep_held(doc, keys, &shown)?;
                keys.clone()
            }
        };
        for (key, on) in shown {
            if on.new_embedding && doc.stored_picture(&key).is_none_or(ImageBlob::is_proxy) {
                return Err(bad(JSON_PATCH, format!("the document lacks the full picture {key} for an embedded image; give its file in images")));
            }
            if !doc.images.contains_key(&key) && on.linked.iter().any(|l| !l.untouched) {
                notes.push(format!("the document lacks picture {key}; the linked file must be read before it can be shown"));
            }
        }
        let fresh = if keys.is_empty() { vec![] } else { refresh_brush_art(doc, &keys) };
        Ok((keys, fresh))
    }
}

/// What the images that show one key ask of its picture.
#[derive(Default)]
struct Shown {
    /// A new embedding needs the file, even when a link already shows its preview.
    new_embedding: bool,
    /// The pixel sizes they show it at.
    sizes: BTreeSet<(u32, u32)>,
    /// The linked ones.
    linked: Vec<Linked>,
}

/// A linked image that shows a key.
struct Linked {
    id: NodeId,
    link: LinkInfo,
    /// The document showed the key with this link before the patch, wherever it did, whatever
    /// `subject` the link had: that is the patch's to write ([`same_file`]).
    untouched: bool,
}

/// Whether two links record the same file: they are equal but for their subjects.
fn same_file(a: &LinkInfo, b: &LinkInfo) -> bool {
    LinkInfo { subject: None, ..a.clone() } == LinkInfo { subject: None, ..b.clone() }
}

/// The keys that the images of the patched `doc` show, those in the art of its stored brushes too.
fn shown_keys(doc: &Document, before: &Document) -> BTreeMap<String, Shown> {
    let mut was: HashMap<String, Vec<LinkInfo>> = HashMap::new();
    let mut embedded = BTreeSet::new();
    with_brush_art(before).visit_stored(|n, _| {
        if let NodeKind::Image(im) = &n.kind {
            if let Some(link) = &im.link {
                was.entry(im.key.clone()).or_default().push(link.clone());
            } else {
                embedded.insert((n.id, im.key.clone()));
            }
        }
    });
    let mut keys: BTreeMap<String, Shown> = BTreeMap::new();
    with_brush_art(doc).visit_stored(|n, _| {
        let NodeKind::Image(im) = &n.kind else { return };
        let shown = keys.entry(im.key.clone()).or_default();
        shown.sizes.insert((im.width, im.height));
        if let Some(link) = &im.link {
            let untouched = was.get(&im.key).is_some_and(|links| links.iter().any(|was| same_file(was, link)));
            shown.linked.push(Linked { id: n.id, link: link.clone(), untouched });
        } else {
            shown.new_embedding |= !embedded.contains(&(n.id, im.key.clone()));
        }
    });
    keys
}

/// The pictures `keys` that a recorded patch showed: `doc` must hold each in full, not a linked
/// image's preview alone. One that a linked image shows gets its preview, as when it was given.
fn keep_held(doc: &mut Document, keys: &[String], shown: &BTreeMap<String, Shown>) -> Result<()> {
    if let Some((i, key)) = keys.iter().enumerate().find(|(_, k)| doc.stored_picture(k).is_none_or(ImageBlob::is_proxy)) {
        return Err(bad(
            JSON_PATCH,
            format!("the document doesn't hold picture {key} (imageKeys[{i}]) in full; place or relink it first, or give its file in images"),
        ));
    }
    for key in keys.iter().filter(|k| shown.get(*k).is_some_and(|on| !on.linked.is_empty())) {
        if let Some(blob) = doc.stored_picture(key).filter(|b| b.proxy.is_none()).cloned() {
            store_image(doc, key, readable(blob, false, true)?, true);
        }
    }
    Ok(())
}

/// A given picture's file as Place reads it.
struct Read {
    /// The key of what is kept: the file itself, or what it is written again as.
    key: String,
    blob: ImageBlob,
    /// The hash and length of the file's own bytes.
    file: String,
    len: u64,
    /// Only the file's header was read.
    unread: bool,
}

impl Read {
    /// Whether `link` names this file by the hash and size that it records.
    fn named_by(&self, link: &LinkInfo) -> bool {
        link.hash.as_ref().is_none_or(|h| *h == self.file) && link.size.is_none_or(|s| s == self.len)
    }
}

/// Keeps the pictures `files` in `doc`, a linked image's with its preview as Relink keeps it →
/// their keys, in order. A picture is refused when no image shows it, when one that does has
/// another pixel size, or when a linked image that shows it names another file ([`check_link`]).
/// The pixels are decoded last.
fn keep_files(doc: &mut Document, files: &[ImageBlob], shown: &BTreeMap<String, Shown>) -> Result<Vec<String>> {
    let mut read = Vec::with_capacity(files.len());
    for (i, file) in files.iter().enumerate() {
        let r = FileBytes::Shared(&file.bytes).raster_image().map_err(|e| bad(JSON_PATCH, format!("images[{i}]: {e}")))?;
        let Some(on) = shown.get(&r.key) else {
            return Err(bad(JSON_PATCH, format!("images[{i}] is shown by no image of the patched document (its key is {})", r.key)));
        };
        if let Some((w, h)) = on.sizes.iter().find(|&&size| size != (r.width, r.height)) {
            return Err(bad(
                JSON_PATCH,
                format!(
                    "images[{i}] is {} × {} pixels, but an image showing it is {w} × {h}; write the image's width and height with its key",
                    r.width, r.height
                ),
            ));
        }
        read.push(Read { key: r.key, blob: r.blob, file: hash_bytes(&file.bytes), len: file.bytes.len() as u64, unread: kept_unread(&file.bytes) });
    }
    // The first picture kept under a key is the one the document holds. Where it held only the
    // preview of a link the patch left as it was, that is the file the link names.
    let mut order: Vec<usize> = vec![];
    for (key, on) in shown {
        let given: Vec<&Read> = read.iter().filter(|r| r.key == *key).collect();
        if given.is_empty() {
            continue;
        }
        let held = doc.stored_picture(key).is_some_and(|b| !b.is_proxy());
        for l in on.linked.iter().filter(|l| !l.untouched || !held) {
            check_link(l, key, &given)?;
        }
        let named = on.linked.iter().filter(|l| l.untouched && !held);
        order.extend(named.filter_map(|l| read.iter().position(|r| r.key == *key && r.named_by(&l.link))).next());
    }
    order.extend((0..read.len()).filter(|i| !order.contains(i)).collect::<Vec<_>>());
    let keys = read.iter().map(|r| r.key.clone()).collect();
    for i in order {
        let Some(r) = read.get(i) else { continue };
        let linked = shown.get(&r.key).is_some_and(|on| !on.linked.is_empty());
        let blob = readable_and_kept(r.blob.clone(), r.unread, linked).map_err(|e| bad(JSON_PATCH, format!("images[{i}]: {e}")))?;
        store_image(doc, &r.key, blob, linked);
    }
    Ok(keys)
}

/// The link of `l`, an image that shows `key`, describes one of the files `given` for that key: by
/// its `hash` and `size` when it records them. A link the patch wrote records no `modified` time
/// and no `sidecar`, which only reading the file gives: Links trusts an unchanged size and time without reading it.
fn check_link(l: &Linked, key: &str, given: &[&Read]) -> Result<()> {
    let (id, path) = (l.id.0, &l.link.path);
    if !given.iter().any(|r| r.named_by(&l.link)) {
        let files: BTreeSet<String> = given.iter().map(|r| format!("hash {} and size {}", r.file, r.len)).collect();
        let files = files.into_iter().collect::<Vec<_>>().join(", or ");
        let fix = if l.untouched { "give the file it names" } else { "write the link of the file given" };
        return Err(bad(
            JSON_PATCH,
            format!("linked image {id} shows {key}, but its link ({path}) names another file than any given for it ({files}); {fix}"),
        ));
    }
    if !l.untouched && (l.link.modified.is_some() || l.link.sidecar.is_some()) {
        return Err(bad(
            JSON_PATCH,
            format!(
                "linked image {id}'s link ({path}) records a modified time or a sidecar's, which only reading its file gives; leave modified and sidecar out"
            ),
        ));
    }
    Ok(())
}

/// Makes the color masks in the art of the stored brushes that shows a picture of `keys` again for
/// its pixels, as Relink does: an edit makes only those of the document's own art → the ids that
/// art was given, being numbered with the document's. Does nothing when no such art shows one.
fn refresh_brush_art(doc: &mut Document, keys: &[String]) -> Vec<NodeId> {
    let mut shown = false;
    with_brush_art(doc).visit_stored(|n, place| {
        shown |= matches!(place.root, StoredRoot::Mounted(_)) && matches!(&n.kind, NodeKind::Image(im) if keys.contains(&im.key));
    });
    if !shown {
        return vec![];
    }
    let had = brush_art_ids(doc);
    let art = StoredArt::read(doc);
    art.mount(doc);
    // Art that is another object than before is looked at: only the art that shows the pictures.
    let mut before = doc.clone();
    for (n, _) in &mut before.mounted_art {
        let mut shows = false;
        walk_with_masks(n, &mut |c| shows |= matches!(&c.kind, NodeKind::Image(im) if keys.contains(&im.key)));
        if shows {
            std::sync::Arc::make_mut(n).id = NodeId(0);
        }
    }
    refresh_color_masks(Some(&before), doc);
    art.write_back(doc);
    brush_art_ids(doc).difference(&had).copied().collect()
}

/// The ids of the art of `doc`'s stored brushes, as it is stored.
fn brush_art_ids(doc: &Document) -> BTreeSet<NodeId> {
    let mut d = doc.clone();
    StoredArt::read(doc).mount_as_stored(&mut d);
    let mut ids = BTreeSet::new();
    for (n, _) in &d.mounted_art {
        walk_with_masks(n, &mut |c| {
            ids.insert(c.id);
        });
    }
    ids
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The pictures' bytes are bounded in all, not only their number.
    #[test]
    fn the_bytes_of_the_pictures_are_bounded_in_all() {
        let one = json!({"mime": "image/png", "dataBase64": vectorcraft_format::base64_encode(&[7; 300])});
        assert!(matches!(Pictures::within(&json!({"images": [one]}), 400), Ok(Pictures::Files(files)) if files.len() == 1));
        let err = Pictures::within(&json!({"images": [one, one]}), 400).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("larger than"), "{err}");
    }

    /// The bounds the command's description states are the ones it holds to.
    #[test]
    fn the_description_states_the_bounds() {
        let params = crate::find_command(JSON_PATCH).unwrap().params;
        for bound in [format!("at most {MAX_IMAGES} and {} MiB in all", MAX_BYTES >> 20), format!("at most {MAX_IMAGES} picture keys")] {
            assert!(params.contains(&bound), "the description says `{bound}`");
        }
    }

    #[test]
    fn base64_padding_does_not_count_against_the_picture_budget() {
        let one = json!({"mime": "image/png", "dataBase64": vectorcraft_format::base64_encode(&[7; 100])});
        let both = json!({"images": [one, one]});
        assert!(Pictures::within(&both, 200).is_ok());
        assert!(Pictures::within(&both, 199).is_err());
    }
}
