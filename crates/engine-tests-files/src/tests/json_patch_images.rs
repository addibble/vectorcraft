//! `document.jsonPatch {images}`: the pictures that the images of a patched document show, given
//! beside the patch.

use serde_json::{Value, json};
use vectorcraft_doc::links::{PROXY_SIZE, hash_bytes};
use vectorcraft_doc::{Document, NodeId, NodeKind};
use vectorcraft_format::base64_encode;

use super::links::{BLUE, Folder, RED, brush_image, brush_image_id, brush_links, image, place, png, session, settle, write};
use crate::*;

const PATCH: &str = "document.jsonPatch";

/// A picture as `images` takes it.
fn given(bytes: &[u8]) -> Value {
    json!({"mime": "image/png", "dataBase64": base64_encode(bytes)})
}

/// A patch that only renames an artboard.
fn rename() -> Value {
    json!([{"op": "replace", "path": "/artboards/0/name", "value": "x"}])
}

/// The JSON Pointer of the one match of `path`.
fn pointer(s: &mut Session, path: &str) -> String {
    let q = s.execute("document.query", &json!({"path": path})).unwrap();
    assert_eq!(q["total"], 1, "{path}: {q}");
    q["matches"][0]["pointer"].as_str().unwrap().to_string()
}

/// The pointer of image `id`.
fn image_at(s: &mut Session, id: NodeId) -> String {
    pointer(s, &format!("$.layers..[?@.id == {}].kind", id.0))
}

/// Operations that make the image at `at` show picture `key` of `w` × `h` pixels.
fn show(at: &str, key: &str, (w, h): (u32, u32)) -> Vec<Value> {
    vec![
        json!({"op": "replace", "path": format!("{at}/key"), "value": key}),
        json!({"op": "replace", "path": format!("{at}/width"), "value": w}),
        json!({"op": "replace", "path": format!("{at}/height"), "value": h}),
    ]
}

/// [`show`], with the link of the file `bytes` at `path`.
fn show_linked(at: &str, key: &str, size: (u32, u32), (path, bytes): (&str, &[u8])) -> Vec<Value> {
    let link = json!({"path": path, "hash": hash_bytes(bytes), "size": bytes.len()});
    let mut ops = show(at, key, size);
    ops.push(json!({"op": "add", "path": format!("{at}/link"), "value": link}));
    ops
}

/// The error of a refused patch, which left the document as it was.
fn refused(s: &mut Session, params: &Value) -> String {
    let before = s.doc().unwrap().doc.clone();
    let err = s.execute(PATCH, params).unwrap_err().to_string();
    assert_eq!(s.doc().unwrap().doc, before, "a refused patch changes nothing: {err}");
    err
}

/// A session with an embedded red picture, and its id.
fn with_embedded() -> (Session, NodeId) {
    let mut s = session();
    let id = embed(&mut s, &png(4, 4, RED));
    (s, id)
}

/// Places the picture `bytes` in the document itself.
fn embed(s: &mut Session, bytes: &[u8]) -> NodeId {
    let r = s.execute("file.place", &json!({"name": "a.png", "dataBase64": base64_encode(bytes), "at": [0, 0]})).unwrap();
    NodeId(r["ids"][0].as_u64().unwrap())
}

/// `width` × `height` pixels as a BMP, which is stored written again as another format, with
/// `after` past its end: files of one key and different hashes.
fn bmp(width: u32, height: u32, after: &[u8]) -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(width, height, image::Rgb([20, 40, 200])));
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Bmp).unwrap();
    [out.into_inner().as_slice(), after].concat()
}

#[test]
fn a_patch_gives_the_picture_that_its_image_shows() {
    let (mut s, id) = with_embedded();
    let side = PROXY_SIZE + 44;
    let blue = png(side, 10, BLUE);
    let key = hash_bytes(&blue);
    let old = image(&s, id).key;
    let at = image_at(&mut s, id);
    let r = s.execute(PATCH, &json!({"label": "Show blue", "patch": show(&at, &key, (side, 10)), "images": [given(&blue)]})).unwrap();
    assert_eq!(r["keys"], json!([key]));
    assert_eq!((image(&s, id).key, image(&s, id).width), (key.clone(), side));
    let blob = s.doc().unwrap().doc.images[&key].clone();
    assert!(*blob.bytes == blue && blob.proxy.is_none(), "an embedded image's picture is the file");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(image(&s, id).key, old, "one undo step");

    // A linked image's picture has its preview, as Relink keeps it.
    let ops = show_linked(&at, &key, (side, 10), ("pictures/blue.png", &blue));
    s.execute(PATCH, &json!({"patch": ops, "images": [given(&blue)]})).unwrap();
    assert!(s.doc().unwrap().doc.images[&key].proxy.is_some());
}

#[test]
fn a_picture_that_does_not_fit_the_patch_is_refused() {
    let (mut s, id) = with_embedded();
    let at = image_at(&mut s, id);
    let blue = png(30, 15, BLUE);
    let key = hash_bytes(&blue);
    let mut cut = png(4, 4, BLUE);
    let idat = cut.windows(4).position(|w| w == b"IDAT").unwrap();
    cut.truncate(idat + 6);
    let junk = given(b"not a picture");
    let too_many = vec![given(&blue); 65];
    let unreadable = json!([{"op": "add", "path": "/raster_effects_ppi", "value": 5000}]);
    for (params, says) in [
        (json!({"patch": rename(), "images": [given(&blue)]}), "images[0] is shown by no image"),
        (json!({"patch": show(&at, &key, (4, 4)), "images": [given(&blue)]}), "30 × 15 pixels, but an image showing it is 4 × 4"),
        (json!({"patch": show(&at, &hash_bytes(&cut), (4, 4)), "images": [given(&cut)]}), "images[0]: the image's pixels can't be read"),
        (json!({"patch": rename(), "images": too_many}), "at most 64 images"),
        (json!({"patch": rename(), "images": [{"mime": "image/png", "dataBase64": "!!!"}]}), "dataBase64"),
        (json!({"patch": rename(), "images": [{"dataBase64": ""}]}), "mime"),
        (json!({"patch": rename(), "images": [], "imageKeys": [key]}), "one or the other"),
        (json!({"patch": rename(), "imgaes": []}), "did you mean `images`"),
        // Its operations and its ranges are checked before a picture is read.
        (json!({"patch": [{"op": "remove", "path": "/no/such"}], "images": [junk]}), "/no/such"),
        (json!({"patch": unreadable, "images": [junk]}), "/raster_effects_ppi"),
    ] {
        let err = refused(&mut s, &params);
        assert!(err.contains(says), "{says}: {err}");
    }
}

#[test]
fn a_picture_shown_at_reduced_size_is_said_so() {
    let mut s = session();
    let huge = vectorcraft_engine_test_support::linkspanel::png_header(40_000, 40_000);
    let small = png(4, 4, RED);
    for (bytes, side, said) in [(huge, 40_000, true), (small, 4, false)] {
        let image = json!({"kind": {"type": "image", "key": hash_bytes(&bytes), "width": side, "height": side, "xf": [1, 0, 0, 1, 0, 0]}});
        let patch = json!([{"op": "add", "path": "/layers/0/kind/children/-", "value": image}]);
        let r = s.execute(PATCH, &json!({"patch": patch, "images": [given(&bytes)]})).unwrap();
        assert_eq!(r["warnings"].is_array(), said, "{r}");
    }
}

/// The journal keeps the pictures' keys, never their bytes: its entry does what the patch did where
/// the document holds each picture in full, and is refused elsewhere.
#[test]
fn the_journal_keeps_the_keys_of_the_pictures() {
    let (mut s, id) = with_embedded();
    let blue = png(30, 15, BLUE);
    let key = hash_bytes(&blue);
    let at = image_at(&mut s, id);
    let params = json!({"patch": show(&at, &key, (30, 15)), "images": [given(&blue)]});
    s.execute(PATCH, &params).unwrap();
    let (cmd, entry) = s.journal.last().unwrap().clone();
    assert_eq!((cmd.as_str(), &entry["imageKeys"], &entry["patch"]), (PATCH, &json!([key]), &params["patch"]));
    assert!(!entry.to_string().contains(&base64_encode(&blue)), "{entry}");
    // Undone, the picture is gone with the edit.
    s.execute("edit.undo", &json!({})).unwrap();
    let err = refused(&mut s, &entry);
    assert!(err.contains(&key) && err.contains("imageKeys[0]"), "{err}");
    embed(&mut s, &blue);
    s.replay(&cmd, &entry).unwrap();
    assert_eq!(image(&s, id).key, key);

    // As a batch's step too.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("command.batch", &json!({"commands": [{"command": PATCH, "params": params}]})).unwrap();
    let (_, entry) = s.journal.last().unwrap().clone();
    assert!(!entry.to_string().contains(&base64_encode(&blue)) && entry.to_string().contains("imageKeys"), "{entry}");
}

/// The journal entry of an action or a preview is not the patch's own, and would keep the bytes.
#[test]
fn pictures_are_not_taken_where_the_journal_would_keep_their_bytes() {
    let (mut s, id) = with_embedded();
    let blue = png(30, 15, BLUE);
    let at = image_at(&mut s, id);
    let params = json!({"patch": show(&at, &hash_bytes(&blue), (30, 15)), "images": [given(&blue)]});
    let step = json!({"command": PATCH, "params": params});
    s.execute("dataset.new", &json!({"name": "a"})).unwrap();
    let said = match s.execute("action.batch", &json!({"source": "datasets", "commands": [step]})) {
        Ok(r) => r.to_string(),
        Err(e) => e.to_string(),
    };
    assert!(said.contains("images are taken only"), "{said}");
    assert_ne!(image(&s, id).key, hash_bytes(&blue));
    s.begin_interaction("Patch").unwrap();
    let err = s.preview(PATCH, &params).unwrap_err().to_string();
    assert!(err.contains("images are taken only"), "{err}");
}

#[test]
fn a_replayed_patch_gives_a_linked_picture_its_preview() {
    let dir = Folder::new("json-patch-replay");
    let path = dir.file("red.png");
    write(&path, &png(4, 4, RED));
    let mut s = session();
    let id = place(&mut s, &path);
    let side = PROXY_SIZE + 44;
    let blue = png(side, 10, BLUE);
    let key = hash_bytes(&blue);
    let at = image_at(&mut s, id);
    let ops = show_linked(&at, &key, (side, 10), (&dir.file("blue.png"), &blue));
    s.execute(PATCH, &json!({"patch": ops, "images": [given(&blue)]})).unwrap();
    let (cmd, entry) = s.journal.last().unwrap().clone();
    s.execute("edit.undo", &json!({})).unwrap();
    embed(&mut s, &blue);
    assert!(s.doc().unwrap().doc.images[&key].proxy.is_none(), "an embedded picture has no preview");
    s.replay(&cmd, &entry).unwrap();
    assert!(s.doc().unwrap().doc.images[&key].proxy.is_some());
}

/// Links trusts what a link records of its file, so a link the patch writes describes the file given.
#[test]
fn a_link_the_patch_writes_names_the_file_given() {
    let dir = Folder::new("json-patch-link");
    let path = dir.file("red.png");
    write(&path, &png(4, 4, RED));
    settle(&path);
    let mut s = session();
    let id = place(&mut s, &path);
    let blue = png(30, 15, BLUE);
    let file = dir.file("blue.png");
    write(&file, &blue);
    let (key, len) = (hash_bytes(&blue), blue.len());
    let at = image_at(&mut s, id);
    // Its key alone changed: the link still names the red file.
    let err = refused(&mut s, &json!({"patch": show(&at, &key, (30, 15)), "images": [given(&blue)]}));
    assert!(err.contains("names another file") && err.contains(&format!("linked image {}", id.0)), "{err}");
    let modified = image(&s, id).link.unwrap().modified.unwrap();
    let with = |link: Value| {
        let mut ops = show(&at, &key, (30, 15));
        ops.push(json!({"op": "replace", "path": format!("{at}/link"), "value": link}));
        json!({"patch": ops, "images": [given(&blue)]})
    };
    for (link, says) in [
        (json!({"path": file, "hash": key, "size": len + 1}), "names another file"),
        (json!({"path": file, "hash": key, "size": len, "modified": modified}), "modified time"),
        (json!({"path": file, "hash": key, "size": len, "sidecar": 0}), "sidecar"),
    ] {
        let err = refused(&mut s, &with(link));
        assert!(err.contains(says), "{says}: {err}");
    }
    // Without a hash and a size, the link takes any file of its key.
    s.execute(PATCH, &with(json!({"path": file}))).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute(PATCH, &with(json!({"path": file, "hash": key, "size": len}))).unwrap();
    let links = s.execute("links.list", &json!({})).unwrap();
    assert_eq!(links["links"][0]["status"], "ok", "{links}");
}

#[test]
fn a_link_the_patch_leaves_alone_is_not_checked() {
    let dir = Folder::new("json-patch-untouched");
    let path = dir.file("blue.png");
    let blue = png(30, 15, BLUE);
    write(&path, &blue);
    settle(&path);
    let mut s = session();
    let linked = place(&mut s, &path);
    // One in a pattern swatch's art too, which a patch reads back as new objects.
    s.execute("object.pattern.make", &json!({"ids": [linked.0], "name": "Tiles", "edit": false})).unwrap();
    assert!(image(&s, linked).link.is_some_and(|l| l.modified.is_some()), "a placed link records its time");
    let id = embed(&mut s, &png(4, 4, RED));
    let at = image_at(&mut s, id);
    s.execute(PATCH, &json!({"patch": show(&at, &hash_bytes(&blue), (30, 15)), "images": [given(&blue)]})).unwrap();
}

/// A link whose subject alone the patch writes names the file it named, so it isn't held to the rules
/// for a link the patch wrote.
#[test]
fn a_link_whose_subject_alone_the_patch_writes_is_not_checked() {
    let dir = Folder::new("json-patch-subject");
    let path = dir.file("blue.png");
    let blue = png(30, 15, BLUE);
    write(&path, &blue);
    settle(&path);
    let mut s = session();
    let linked = place(&mut s, &path);
    assert!(image(&s, linked).link.is_some_and(|l| l.modified.is_some() && l.sidecar.is_some()), "a placed link records its times");
    let id = embed(&mut s, &png(4, 4, RED));
    let mut ops = show(&image_at(&mut s, id), &hash_bytes(&blue), (30, 15));
    let subject = json!({"left": 0.1, "top": 0.1, "right": 0.5, "bottom": 0.5});
    ops.push(json!({"op": "add", "path": format!("{}/link/subject", image_at(&mut s, linked)), "value": subject}));
    s.execute(PATCH, &json!({"patch": ops, "images": [given(&blue)]})).unwrap();
    assert!(image(&s, linked).link.is_some_and(|l| l.subject.is_some()));
}

/// Where the document holds only a link's preview, the picture given becomes the link's pixels, so
/// it is the file the link names, though another file has the same key.
#[test]
fn a_picture_given_for_a_preview_is_the_file_its_link_names() {
    let (one, other) = (bmp(600, 300, &[]), bmp(600, 300, &[0]));
    let dir = Folder::new("json-patch-preview");
    let path = dir.file("a.bmp");
    write(&path, &one);
    let mut s = session();
    let id = place(&mut s, &path);
    let key = image(&s, id).key;
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&path).unwrap();
    s.execute("document.open", &json!({"name": "poster.vectorcraft", "dataBase64": base64_encode(&saved)})).unwrap();
    assert!(s.doc().unwrap().doc.images[&key].is_proxy(), "only the preview is held");
    let err = refused(&mut s, &json!({"patch": rename(), "images": [given(&other)]}));
    assert!(err.contains("give the file it names"), "{err}");
    s.execute(PATCH, &json!({"patch": rename(), "images": [given(&other), given(&one)]})).unwrap();
    assert!(!s.doc().unwrap().doc.images[&key].is_proxy());
}

/// Two links that show one picture from two files are each held to their own.
#[test]
fn each_link_is_held_to_its_own_file() {
    let (one, other) = (bmp(6, 5, &[]), bmp(6, 5, &[0]));
    let dir = Folder::new("json-patch-two-files");
    let (path, a, b) = (dir.file("red.png"), dir.file("a.bmp"), dir.file("b.bmp"));
    write(&path, &png(4, 4, RED));
    let mut s = session();
    let ids = [place(&mut s, &path), place(&mut s, &path)];
    let sample = embed(&mut s, &one);
    let key = image(&s, sample).key;
    assert_ne!(key, hash_bytes(&one), "stored written again");
    let mut ops = vec![];
    for (id, (file, bytes)) in ids.into_iter().zip([(&a, &one), (&b, &other)]) {
        let at = image_at(&mut s, id);
        ops.extend(show_linked(&at, &key, (6, 5), (file, bytes)));
    }
    let err = refused(&mut s, &json!({"patch": ops, "images": [given(&one)]}));
    assert!(err.contains(&format!("linked image {}", ids[1].0)), "{err}");
    s.execute(PATCH, &json!({"patch": ops, "images": [given(&one), given(&other)]})).unwrap();
    assert!(ids.iter().all(|&id| image(&s, id).key == key));
}

/// The color masks in a brush's art are made for the pixels given to its image, in a replay too,
/// and the other brushes stay as they are.
#[test]
fn a_picture_given_to_brush_art_remakes_its_color_mask() {
    let mut s = session();
    let hide_white = json!({"background": "colors", "colors": "#ffffff", "contiguous": false, "tolerance": 0, "softness": 0});
    for (name, bytes) in [("Masked", png(12, 10, RED)), ("Other", png(12, 10, [0, 200, 0]))] {
        let id = embed(&mut s, &bytes);
        s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
        s.execute("addon.image.colorMask", &hide_white).unwrap();
        s.execute("brush.new", &json!({"type": "scatter", "name": name, "ids": [id.0]})).unwrap();
        s.execute("edit.clear", &json!({"ids": [id.0]})).unwrap();
    }
    let masks = |s: &Session, name: &str| {
        let doc = &s.doc().unwrap().doc;
        let mut masks = vec![];
        for art in vectorcraft_brush::find(doc, name).unwrap().art() {
            art.walk(&mut |n| {
                if let (NodeKind::Image(im), Some(m)) = (&n.kind, Document::color_mask_of(n)) {
                    masks.push((im.key.clone(), m.made_for(im), doc.images.contains_key(&m.key)));
                }
            });
        }
        masks
    };
    let old = brush_image(&s, "Masked").key;
    let at = pointer(&mut s, &format!("$.unknown..[?@.key == '{old}' && @.width]"));
    let blue = png(14, 10, BLUE);
    let key = hash_bytes(&blue);
    let ops = show(&at, &key, (14, 10));
    let r = s.execute(PATCH, &json!({"patch": ops, "images": [given(&blue)]})).unwrap();
    assert_eq!(r["keys"], json!([key]), "{r}");
    assert_eq!(masks(&s, "Masked"), [(key.clone(), true, true)]);
    let (cmd, entry) = s.journal.last().unwrap().clone();
    s.execute("edit.undo", &json!({})).unwrap();
    embed(&mut s, &blue);
    s.replay(&cmd, &entry).unwrap();
    assert_eq!(masks(&s, "Masked"), [(key.clone(), true, true)], "the replay makes the mask too");

    // Without a picture given, the art is as the patch writes it, its mask out of date; giving one
    // to another brush leaves it so.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute(PATCH, &json!({"patch": ops})).unwrap();
    assert_eq!(masks(&s, "Masked"), [(key.clone(), false, true)]);
    let masked = vectorcraft_brush::find(&s.doc().unwrap().doc, "Masked").unwrap();
    let old = brush_image(&s, "Other").key;
    let at = pointer(&mut s, &format!("$.unknown..[?@.key == '{old}' && @.width]"));
    let gray = png(16, 10, [90, 90, 90]);
    s.execute(PATCH, &json!({"patch": show(&at, &hash_bytes(&gray), (16, 10)), "images": [given(&gray)]})).unwrap();
    assert_eq!(masks(&s, "Other"), [(hash_bytes(&gray), true, true)]);
    assert_eq!(vectorcraft_brush::find(&s.doc().unwrap().doc, "Masked").unwrap(), masked);
}

/// Brush art that is given ids of its own answers them with the new ids.
#[test]
fn the_ids_given_to_brush_art_are_answered() {
    let dir = Folder::new("json-patch-brush-ids");
    let (mut s, kept) = brush_links(&dir);
    let path = dir.file("band2.png");
    let bytes = png(20, 10, [200, 30, 30]);
    write(&path, &bytes);
    let old = brush_image(&s, "Band");
    let at = pointer(&mut s, &format!("$.unknown..[?@.key == '{}' && @.width]", old.key));
    let mut ops = show_linked(&at, &hash_bytes(&bytes), (20, 10), (&path, &bytes));
    // The id of an object in the layers.
    ops.push(json!({"op": "replace", "path": format!("{}/id", at.strip_suffix("/kind").unwrap()), "value": kept.0}));
    let r = s.execute(PATCH, &json!({"patch": ops, "images": [given(&bytes)]})).unwrap();
    let band = brush_image_id(&s, "Band");
    assert_ne!(band, kept.0);
    let new = r["newIds"].as_array().unwrap();
    assert!(new.contains(&json!(band)) && r["freshIds"] == json!(new.len()), "{r}");
}

/// A key the patch makes an image show must name a picture the document holds or the patch gives: an embedded
/// image without one draws nothing, and a save drops the picture it had. A linked image can read its file later,
/// so there the answer says it.
#[test]
fn a_key_of_no_picture_is_refused_or_noted() {
    let (mut s, id) = with_embedded();
    let at = image_at(&mut s, id);
    let blue = png(30, 15, BLUE);
    let key = hash_bytes(&blue);
    let err = refused(&mut s, &json!({"patch": show(&at, &key, (30, 15))}));
    assert!(err.contains(&key) && err.contains("images"), "{err}");
    // Beside a picture given for another image too.
    let other = embed(&mut s, &png(5, 5, RED));
    let there = image_at(&mut s, other);
    let red = png(7, 7, RED);
    let ops = [show(&at, "img0", (30, 15)), show(&there, &hash_bytes(&red), (7, 7))].concat();
    let err = refused(&mut s, &json!({"patch": ops, "images": [given(&red)]}));
    assert!(err.contains("img0"), "{err}");

    let r = s.execute(PATCH, &json!({"patch": show_linked(&at, &key, (30, 15), ("pictures/blue.png", &blue))})).unwrap();
    assert!(r["notes"].to_string().contains(&key), "{r}");
    // What the document lacked before is not the patch's.
    let r = s.execute(PATCH, &json!({"patch": rename()})).unwrap();
    assert!(!r["notes"].to_string().contains(&key), "{r}");
}

/// Preserve: Subject is saved as `fit` with `preserve_subject`, and read from either form: a patch may write either.
#[test]
fn a_patch_may_write_preserve_subject_by_its_name() {
    let (mut s, id) = with_embedded();
    let at = image_at(&mut s, id);
    let preserve = |s: &Session| image(s, id).placement.preserve;
    for (path, value) in [
        ("placement", json!({"preserve": "subject"})),
        ("placement/preserve", json!("subject")),
        ("placement", json!({"preserve": "fit", "preserve_subject": true})),
    ] {
        s.execute(PATCH, &json!({"patch": [{"op": "add", "path": format!("{at}/placement"), "value": {"preserve": "fill"}}]})).unwrap();
        assert_eq!(preserve(&s), vectorcraft_doc::links::Preserve::Fill);
        s.execute(PATCH, &json!({"patch": [{"op": "add", "path": format!("{at}/{path}"), "value": value}]})).unwrap();
        assert_eq!(preserve(&s), vectorcraft_doc::links::Preserve::Subject, "{path} {value}");
    }
}

#[test]
fn removing_a_link_cannot_embed_its_preview_as_the_file() {
    let dir = Folder::new("patch-embed-preview");
    let path = dir.file("a.png");
    write(&path, &png(600, 300, RED));
    let mut s = session();
    let id = place(&mut s, &path);
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&path).unwrap();
    s.execute("document.open", &json!({"name":"preview.vectorcraft","dataBase64":base64_encode(&saved)})).unwrap();
    let at = image_at(&mut s, id);
    let err = refused(&mut s, &json!({"patch":[{"op":"remove","path":format!("{at}/link")}]}));
    assert!(err.contains("images"), "{err}");
}

#[test]
fn seeded_json_patches_match_plain_arrays_and_replay_atomically() {
    use std::sync::Arc;
    // The same two leaves in a group and a symbol. Keep blue separately too,
    // so the journal's image key is available even after Undo.
    let (mut s, red) = with_embedded();
    let at = image_at(&mut s, red);
    let bytes = png(4, 4, RED);
    let link = show_linked(&at, &hash_bytes(&bytes), (4, 4), ("pictures/red.png", &bytes));
    s.execute(PATCH, &json!({"patch":link,"images":[given(&bytes)]})).unwrap();
    let blue = png(4, 4, BLUE);
    let other = embed(&mut s, &blue);
    s.execute("select.set", &json!({"ids":[red.0,other.0]})).unwrap();
    s.execute("object.group", &json!({})).unwrap();
    s.edit("Symbol", |d, _| {
        let group = d.layers[0].children().unwrap()[0].clone();
        let art = Arc::new(d.reid(&group));
        d.symbols.push(vectorcraft_doc::Symbol { name: "Pair".into(), art, dynamic: false });
        Ok(())
    })
    .unwrap();
    embed(&mut s, &blue);
    let roots = ["/layers/0/kind/children/0/kind/children", "/symbols/0/art/kind/children"];
    let before = s.doc().unwrap().doc.clone();
    let form = |d: &Document| vectorcraft_format::document_json(d.clone()).unwrap();
    let base = form(&before);
    let normalized = |mut v: Value| {
        v.as_object_mut().unwrap().remove("next_id");
        for root in roots {
            for child in v.pointer_mut(root).unwrap().as_array_mut().unwrap() {
                child.as_object_mut().unwrap().remove("id");
            }
        }
        v
    };
    let steps = |s: &Session| {
        let h = &s.doc().unwrap().history;
        (h.undo.len(), h.redo.len())
    };
    for seed in 0..128 {
        let mut rng = vectorcraft_color::recolor::Rng::new(seed);
        let mut pick = |n: usize| rng.next_u64() as usize % n;
        let mut plain = base.clone();
        let mut ops = vec![rename()[0].clone()];
        plain["artboards"][0]["name"] = json!("x");
        for _ in 0..6 {
            let src = roots[pick(2)];
            let a = plain.pointer_mut(src).unwrap().as_array_mut().unwrap();
            let i = pick(a.len());
            let from = format!("{src}/{i}");
            let value = a[i].clone();
            match pick(7) {
                0 => {
                    ops.push(json!({"op":"add","path":from,"value":value}));
                    a.insert(i, value);
                }
                1 if a.len() > 1 => {
                    ops.push(json!({"op":"remove","path":from}));
                    a.remove(i);
                }
                2 => {
                    let name = format!("Photo {}", pick(10));
                    ops.push(json!({"op":"add","path":format!("{from}/name"),"value":name}));
                    a[i]["name"] = json!(name);
                }
                5 => {
                    let other = base.pointer(roots[pick(2)]).unwrap()[pick(2)].clone();
                    ops.push(json!({"op":"replace","path":from,"value":other}));
                    a[i] = other;
                }
                op @ (3 | 4) => {
                    let moving = op == 3 && a.len() > 1;
                    if moving {
                        a.remove(i);
                    }
                    let dst = roots[pick(2)];
                    let b = plain.pointer_mut(dst).unwrap().as_array_mut().unwrap();
                    let j = pick(b.len() + 1);
                    let op = if moving { "move" } else { "copy" };
                    ops.push(json!({"op": op, "from": from, "path": format!("{dst}/{j}")}));
                    b.insert(j, value);
                }
                _ => ops.push(json!({"op":"test","path":from,"value":value})),
            }
        }
        let invalid = pick(6);
        if invalid == 0 {
            ops.push(json!({"op":"test","path":"/artboards/0/name","value":"old"}));
        }
        if invalid == 1 {
            ops.push(json!({"op":"remove","path":format!("{}/99",roots[pick(2)])}));
        }
        let mut pictures = vec![given(&blue)];
        if invalid == 2 {
            pictures.push(given(&png(2, 1, RED))); // no object shows it
        }
        let prior = steps(&s);
        let result = s.execute(PATCH, &json!({"patch":ops,"images":pictures}));
        if invalid < 3 {
            assert!(result.is_err() && steps(&s) == prior && Arc::ptr_eq(&s.doc().unwrap().doc, &before), "{seed}: {ops:?}");
            continue;
        }
        result.unwrap_or_else(|e| panic!("{seed}: {ops:?}: {e}"));
        let after = s.doc().unwrap().doc.clone();
        assert_eq!(normalized(form(&after)), normalized(plain), "{seed}: {ops:?}");
        let (cmd, entry) = s.journal.last().unwrap().clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        s.replay(&cmd, &entry).unwrap();
        assert!(after == s.doc().unwrap().doc, "{seed}: {ops:?}");
        s.execute("edit.undo", &json!({})).unwrap();
    }
}
