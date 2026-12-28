//! Link sources (`links.addSources`): a document opened from bytes, whose linked file can't be
//! read, shows the preview until the image is drawn larger than it, then the file is asked for at
//! its placement's size, drawn once supplied, exported, and never saved or undone; the Links
//! panel shows a sourced link as found, and missing again once its source fails.

use serde_json::json;

use super::links::{Folder, image, near, place, png, session, write};
use crate::*;

/// Colors and sizes no other test links, so the shared pixels are this test's alone.
const FILE: [u8; 3] = [10, 200, 90];
const SUPPLIED: [u8; 3] = [200, 120, 10];

/// Tests that keep supplied pixels or set the process's linked budget hold this, so a small budget
/// one sets drops none of another's.
static BUDGET: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The color at the center of `d` drawn as a view draws it.
fn centre_colour(d: &vectorcraft_doc::Document) -> [u8; 3] {
    super::links::centre_colour(&link_sources::for_output(d))
}

fn hold() -> std::sync::MutexGuard<'static, ()> {
    let held = BUDGET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // As the web shell: what the engine asks for is fetched.
    link_sources::set_fetcher(true);
    held
}

#[test]
fn a_sourced_link_is_asked_for_when_drawn_large_supplied_drawn_and_exported() {
    let _held = hold();
    let dir = Folder::new("sources");
    let pic = dir.file("sourced.png");
    write(&pic, &png(640, 320, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&pic).unwrap();
    s.execute("document.open", &json!({"name": "sourced.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let im = image(&s, id);
    let key = im.key.clone();
    let path = im.link.as_ref().unwrap().path.clone();
    assert!(s.doc().unwrap().doc.images[&key].is_proxy(), "the web shows the preview");

    let status = |s: &mut Session| s.execute("links.list", &json!({})).unwrap()["links"][0]["status"].clone();
    assert_eq!(status(&mut s), "missing", "no file and no source");
    let revision = s.doc().unwrap().revision;
    let added = s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "pictures/sourced.png?side={side}"}]})).unwrap();
    assert_eq!(s.doc().unwrap().revision, revision, "sources are no edit");
    assert_eq!(status(&mut s), "ok", "the host supplies it: found, as the Links panel shows");
    assert_eq!(s.execute("links.check", &json!({})).unwrap()["missing"], 0);
    let updated = s.execute("links.update", &json!({})).unwrap();
    assert_eq!((&updated["updated"], &updated["missing"]), (&json!([]), &json!([])), "nothing to read, nothing missing");
    assert_eq!((added["added"].clone(), added["resolution"].clone()), (json!(1), json!(300.0)), "{added}");
    assert!(link_sources::requests(&s).iter().all(|r| r.path != path), "nothing drawn yet: nothing asked for");

    assert!(script::refused_to_scripts("links.addSources"), "a script may not name URLs to fetch");

    // Drawn at 640 device pixels, past the 256 px preview: asked for at its placement's size (1 pt
    // a pixel at 300 ppi needs more than the file has, so the file whole).
    assert!(near(centre_colour(&s.doc().unwrap().doc), FILE));
    let asked: Vec<_> = link_sources::requests(&s).into_iter().filter(|r| r.path == path).collect();
    assert_eq!(asked.len(), 1);
    let request = &asked[0];
    assert_eq!((&request.path, request.url.as_str(), request.width, request.height), (&path, "pictures/sourced.png?side=640", 640, 320));
    centre_colour(&s.doc().unwrap().doc);
    assert!(link_sources::requests(&s).iter().all(|r| r.path != path), "asked for once while it is on its way");

    let revision = s.doc().unwrap().revision;
    let generation = link_sources::generation();
    let data = vectorcraft_format::base64_encode(&png(640, 320, SUPPLIED));
    let r = s.execute("links.supplySource", &json!({"path": path, "dataBase64": data})).unwrap();
    assert_eq!(r, json!({"images": 1, "pixelWidth": 640, "pixelHeight": 320}));
    // Not an edit, so no revision: a screenshot or a drag under way goes on. The canvas draws
    // again by the pixels' generation.
    assert_eq!(s.doc().unwrap().revision, revision, "no revision for what no document holds");
    assert!(link_sources::generation() > generation, "the canvas draws again");
    assert!(near(centre_colour(&s.doc().unwrap().doc), SUPPLIED), "drawn over the preview");
    assert!(link_sources::requests(&s).iter().all(|r| r.path != path), "supplied: not asked for again");
    assert_eq!(s.execute("links.loadSources", &json!({})).unwrap(), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}));

    // Not an edit: the document still holds the preview, nothing to undo, and a save writes it.
    let st = s.doc().unwrap();
    assert!(st.doc.images[&key].is_proxy() && !st.is_dirty(), "the document is unchanged");
    // Output uses the supplied pixels, the preview kept as the preview.
    let out = link_sources::for_output(&st.doc);
    assert_eq!(out.images[&key].bytes.as_ref(), &png(640, 320, SUPPLIED));
    assert!(!out.images[&key].is_proxy() && out.images[&key].proxy.is_some());
    let pdf = s.execute("document.export", &json!({"format": "pdf"})).unwrap();
    assert!(pdf["dataBase64"].as_str().is_some_and(|d| !d.is_empty()));

    // Dropped (past its budget), it is drawn from the preview. Drawn, it is not asked for again
    // (each fetch could drop another); `links.loadSources` asks for it.
    link_sources::drop_kept(&path);
    assert!(near(centre_colour(&s.doc().unwrap().doc), FILE));
    let again = [self::asked(&s, &path).len(), load(&mut s)["loading"].as_u64().unwrap_or(0) as usize, self::asked(&s, &path).len()];
    assert_eq!(again, [0, 1, 1], "drawn, dropped pixels are not asked for again; loadSources asks for them");
    let failed = s.execute("links.supplySource", &json!({"path": path, "dataBase64": vectorcraft_format::base64_encode(b"no picture")}));
    assert!(failed.is_err(), "bytes that are no picture are refused");
    centre_colour(&s.doc().unwrap().doc);
    assert!(link_sources::requests(&s).iter().all(|r| r.path != path), "a failed source is not asked for again by itself");
    assert_eq!(s.execute("links.loadSources", &json!({})).unwrap(), json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 0}));
    assert_eq!(status(&mut s), "missing", "a source whose file failed is missing again");

    for bad in
        [json!({}), json!({"sources": []}), json!({"sources": [{"path": "p"}]}), json!({"sources": [{"path": "p", "url": "u"}], "resolution": 0})]
    {
        assert!(s.execute("links.addSources", &bad).is_err(), "{bad}");
    }
}

#[test]
fn the_image_caches_budgets_are_told_and_set() {
    let _held = hold();
    let before = s_cache(&json!({}));
    let linked = before["linked"]["budget"].as_u64().unwrap();
    let set = s_cache(&json!({"linked": linked + (1 << 20)}));
    assert_eq!(set["linked"]["budget"], json!(linked + (1 << 20)));
    s_cache(&json!({"linked": linked}));
    assert!(Session::new().execute("view.imageCache", &json!({"decoded": 1024})).is_err(), "at least 16 MB");
}

fn s_cache(p: &serde_json::Value) -> serde_json::Value {
    Session::new().execute("view.imageCache", p).unwrap()
}

fn subject_xmp(x: f64) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"><Iptc4xmpExt:ImageRegion><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:RegionBoundary rdf:parseType="Resource"><Iptc4xmpExt:rbShape>rectangle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>relative</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>{x}</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>0.2</Iptc4xmpExt:rbY><Iptc4xmpExt:rbW>0.25</Iptc4xmpExt:rbW><Iptc4xmpExt:rbH>0.4</Iptc4xmpExt:rbH></Iptc4xmpExt:RegionBoundary><Iptc4xmpExt:rRole><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:Identifier><rdf:Bag><rdf:li>http://cv.iptc.org/newscodes/imageregionrole/mainSubjectArea</rdf:li></rdf:Bag></Iptc4xmpExt:Identifier></rdf:li></rdf:Bag></Iptc4xmpExt:rRole></rdf:li></rdf:Bag></Iptc4xmpExt:ImageRegion></rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

#[test]
fn replay_places_the_subject_seen_on_ok_after_the_host_changes_its_sidecar() {
    let dir = Folder::new("subjects-replayed");
    let pic = dir.file("replay.png");
    write(&pic, &png(600, 300, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let path = image(&s, id).link.unwrap().path;
    let give = |s: &mut Session, x| {
        s.execute("links.addSources", &json!({"sources":[{"path":path,"url":"photo","sidecar":subject_xmp(x)}]})).unwrap();
    };
    give(&mut s, 0.25);
    let start = s.journal.len();
    let params = json!({"ids":[id], "preserve":"subject", "target":{"x":0,"y":0,"width":300,"height":120}});
    s.execute("links.placementOptions", &params).unwrap();
    let placed = image(&s, id).xf;
    let (cmd, entry) = s.journal.last().unwrap().clone();
    assert_eq!(s.journal_for_action(start)[0].1, params);
    s.execute("edit.undo", &json!({})).unwrap();
    give(&mut s, 0.5);
    s.replay(&cmd, &entry).unwrap();
    assert_eq!(image(&s, id).xf, placed);
}

/// A source may carry the file's XMP sidecar: its main subject (an IPTC image region) is the
/// link's, before the one kept when the file was read, for Link Info and Placement Options ›
/// Preserve: Subject, in the web build where no `<name>.xmp` beside the file can be read. A new
/// sidecar alone changes no pixels.
#[test]
fn a_source_s_sidecar_names_the_link_s_subject() {
    let dir = Folder::new("sources-sidecar");
    let pic = dir.file("subject-sourced.png");
    write(&pic, &png(600, 300, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let path = image(&s, id).link.unwrap().path;
    assert_eq!(s.execute("links.info", &json!({"id": id.0})).unwrap().get("subject"), None);
    let add = |s: &mut Session, x: f64| {
        s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "subject-sourced.png?side={side}", "sidecar": subject_xmp(x)}]}))
            .unwrap()
    };
    assert_eq!(add(&mut s, 0.25)["added"], 1);
    let subject = s.execute("links.info", &json!({"id": id.0})).unwrap()["subject"].clone();
    let sides = ["left", "top", "right", "bottom"].map(|k| (subject[k].as_f64().unwrap() * 1e9).round() / 1e9);
    assert_eq!(sides, [0.25, 0.2, 0.5, 0.6], "{subject}");
    // Its subject (50, 60, 200, 180 on the artboard) fits a target: 75, 0, 225, 120 at scale 1.
    s.execute("links.placementOptions", &json!({"ids": [id.0], "preserve": "subject", "target": {"x": 0, "y": 0, "width": 300, "height": 120}}))
        .unwrap();
    let b = s.doc().unwrap().doc.node(id).unwrap().geometric_bounds().unwrap();
    assert_eq!([b.x0, b.y0, b.x1, b.y1].map(f64::round), [-75.0, -60.0, 525.0, 240.0]);
    // Moved by the host: the new sidecar's subject, the same source.
    assert_eq!(add(&mut s, 0.5)["added"], 0);
    assert_eq!(s.execute("links.info", &json!({"id": id.0})).unwrap()["subject"]["left"], json!(0.5));
    let too_big = "x".repeat(300 << 10);
    assert!(s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "u", "sidecar": too_big}]})).is_err());
}

/// Color adjustment effects recolor a linked image live: its preview, the pixels a source
/// supplied over it, and the supplied pixels for output; Edit Colors, an edit, leaves its file be.
#[test]
fn a_color_adjustment_recolors_a_sourced_link_live_and_for_output() {
    let _held = hold();
    // Colors no other test links, so the shared pixels are this test's alone.
    const FILE: [u8; 3] = [30, 60, 220];
    const SUPPLIED: [u8; 3] = [220, 40, 40];
    let dir = Folder::new("sources-adjust");
    let pic = dir.file("adjusted.png");
    write(&pic, &png(600, 300, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&pic).unwrap();
    s.execute("document.open", &json!({"name": "adjusted.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let im = image(&s, id);
    let (key, path) = (im.key.clone(), im.link.as_ref().unwrap().path.clone());
    s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "pictures/adjusted.png?side={side}"}]})).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();

    // Edit Colors would write the file's pixels into the document: a linked image is left alone.
    assert_eq!(s.execute("edit.colors.invert", &json!({})).unwrap()["changed"], json!(0));
    assert_eq!(image(&s, id).key, key);

    let effect = vectorcraft_doc::Effect { id: "adjust.hueSaturation".into(), params: json!({"hue": 120}), visible: true };
    let map = vectorcraft_render::effects::color_map(std::slice::from_ref(&effect)).unwrap();
    s.execute("effect.apply", &json!({"effect": effect.id, "params": effect.params})).unwrap();
    assert!(near(centre_colour(&s.doc().unwrap().doc), map.apply_rgb8(FILE)), "the preview, recolored");
    let r = s.execute("links.supplySource", &json!({"path": path, "dataBase64": vectorcraft_format::base64_encode(&png(600, 300, SUPPLIED))}));
    assert_eq!(r.unwrap()["images"], json!(1));
    assert!(near(centre_colour(&s.doc().unwrap().doc), map.apply_rgb8(SUPPLIED)), "the supplied pixels, recolored");

    // Output recolors the supplied pixels at their size, into a new embedded image: it no longer
    // shows its file, so an export writes its pixels and Update Links leaves it be.
    let st = s.doc().unwrap();
    let node = st.doc.node(id).unwrap().clone();
    let mut out = link_sources::for_output(&st.doc).into_owned();
    let NodeKind::Image(baked) = vectorcraft_render::effects::adjust_in_document(&mut out, &node, None).unwrap().kind else { panic!("an image") };
    assert!(baked.key != key && baked.link.is_none());
    let blob = &out.images[&baked.key];
    assert!(!blob.is_proxy());
    let rgba = image::load_from_memory(&blob.bytes).unwrap().to_rgba8();
    assert_eq!(rgba.dimensions(), (600, 300));
    let [r, g, b, _] = rgba.get_pixel(300, 150).0;
    assert!(near([r, g, b], map.apply_rgb8(SUPPLIED)));
    let mut doc = (*st.doc).clone();
    assert_eq!(doc.image_blob(&im).unwrap().bytes, out.images[&key].bytes);
    // A clone has the same source until eviction. Without supplied pixels
    // the preview is never baked in its file's place.
    link_sources::drop_kept(&path);
    assert!(doc.image_blob(&im).unwrap().is_proxy());
    let kept = vectorcraft_render::effects::adjust_in_document(&mut doc, &node, None);
    assert!(kept.is_none_or(|n| matches!(&n.kind, NodeKind::Image(im) if im.key == key)));
}

/// A `w`×`h` PNG of noise from `seed`: its bytes barely compress, so its size is known roughly.
fn noise_png(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    let img = image::RgbImage::from_fn(w, h, |_, _| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let [r, g, b, _] = x.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut out = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// Supplied pixels past the linked budget: a file alone larger than it is refused (never kept
/// and dropped at once, which asked for it again forever), and files that together pass it leave
/// `links.loadSources` reporting them over budget rather than loading them forever.
#[test]
fn supplied_pixels_past_the_linked_budget_end_loading() {
    let _held = hold();
    let dir = Folder::new("sources-budget");
    let files: Vec<(String, Vec<u8>)> = (0..3).map(|i| (dir.file(&format!("budget-{i}.png")), noise_png(320, 320, 7700 + i))).collect();
    let mut s = session();
    for (pic, bytes) in &files {
        write(pic, bytes);
        place(&mut s, pic);
    }
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    for (pic, _) in &files {
        std::fs::remove_file(pic).unwrap();
    }
    s.execute("document.open", &json!({"name": "budget.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let mut paths = vec![];
    s.doc().unwrap().doc.visit_images(|_, im| paths.push(im.link.as_ref().unwrap().path.clone()));
    let sources: Vec<_> = paths.iter().map(|p| json!({"path": p, "url": "budget?side={side}"})).collect();
    s.execute("links.addSources", &json!({"sources": sources})).unwrap();
    let size = files.iter().map(|(_, b)| b.len()).max().unwrap();
    let old = link_sources::budget();
    let supply = |s: &mut Session, path: &str| {
        let name = path.rsplit(['/', '\\']).next().unwrap();
        let bytes = &files.iter().find(|(p, _)| p.ends_with(name)).unwrap().1;
        s.execute("links.supplySource", &json!({"path": path, "dataBase64": vectorcraft_format::base64_encode(bytes)}))
    };
    let load = |s: &mut Session| s.execute("links.loadSources", &json!({})).unwrap();

    // Two of the three fit: the third supplied drops the first.
    link_sources::set_budget(size * 5 / 2);
    assert_eq!(load(&mut s)["loading"], 3);
    for p in &paths {
        supply(&mut s, p).unwrap();
    }
    let mut asks = 0;
    loop {
        let l = load(&mut s);
        if l["loading"] == 0 {
            assert_eq!((l["loaded"].clone(), l["failed"].clone(), l["overBudget"].clone()), (json!(2), json!(1), json!(1)), "{l}");
            break;
        }
        asks += 1;
        assert!(asks < 4, "loadSources asks for what the budget drops again and again: {l}");
        for r in link_sources::requests(&s) {
            supply(&mut s, &r.path).unwrap();
        }
    }

    // A budget smaller than one file: it is refused, kept for no image, and not asked for again.
    link_sources::set_budget(size / 2);
    let refused = supply(&mut s, &paths[0]);
    assert!(refused.is_err(), "larger than the budget: {refused:?}");
    let l = load(&mut s);
    assert_eq!((l["loading"].clone(), l["failed"].clone(), l["overBudget"].clone()), (json!(0), json!(3), json!(3)), "{l}");
    // Drawn magnified past their previews.
    vectorcraft_render::Renderer::new().render_region(
        &link_sources::for_output(&s.doc().unwrap().doc),
        craft_geom::Rect::new(0.0, 0.0, 400.0, 300.0),
        4.0,
        true,
    );
    let again: Vec<_> = link_sources::requests(&s).into_iter().filter(|r| paths.contains(&r.path)).collect();
    assert!(again.is_empty(), "drawn, a file past the budget is not asked for again: {again:?}");
    link_sources::set_budget(old);
}

/// A file of `size` pixels in `rgb`, placed linked at `scale` (%), the document saved and opened
/// again from its bytes with the file gone (as the web opens one) → the session, the image, its key
/// and the path its link names.
fn opened_without_its_file(name: &str, size: (u32, u32), rgb: [u8; 3], scale: f64) -> (Session, NodeId, String, String) {
    let dir = Folder::new(name);
    let pic = dir.file(&format!("{name}.png"));
    write(&pic, &png(size.0, size.1, rgb));
    let mut s = session();
    let id = place(&mut s, &pic);
    if scale != 100.0 {
        s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
        s.execute("object.scale", &json!({"sx": scale, "sy": scale})).unwrap();
    }
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&pic).unwrap();
    s.execute("document.open", &json!({"name": format!("{name}.vectorcraft"), "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let im = image(&s, id);
    (s, id, im.key.clone(), im.link.unwrap().path)
}

fn add_source(s: &mut Session, path: &str, url: &str) {
    s.execute("links.addSources", &json!({"sources": [{"path": path, "url": url}]})).unwrap();
}

fn supply(s: &mut Session, path: &str, bytes: &[u8]) -> Result<serde_json::Value> {
    s.execute("links.supplySource", &json!({"path": path, "dataBase64": vectorcraft_format::base64_encode(bytes)}))
}

fn load(s: &mut Session) -> serde_json::Value {
    s.execute("links.loadSources", &json!({})).unwrap()
}

/// The requests for `path` now.
fn asked(s: &Session, path: &str) -> Vec<link_sources::SourceRequest> {
    link_sources::requests(s).into_iter().filter(|r| r.path == path).collect()
}

/// A source given a new URL while its file is on its way is asked for again from the new one; what
/// the old one brings then is not credited to it.
#[test]
fn a_new_url_asks_again_and_drops_what_the_old_one_brings() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-moved", (640, 320), [11, 22, 33], 100.0);
    add_source(&mut s, &path, "old/{side}");
    centre_colour(&s.doc().unwrap().doc);
    let old = asked(&s, &path);
    assert_eq!(old.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["old/640"]);
    add_source(&mut s, &path, "new/{side}");
    centre_colour(&s.doc().unwrap().doc);
    let new = asked(&s, &path);
    assert_eq!(new.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["new/640"], "asked again from the new URL");
    let stale = link_sources::supply_fetched(&mut s, &old[0], png(640, 320, [1, 2, 3]));
    assert!(stale.is_err() && link_sources::kept(&path).is_none(), "the old URL's file is dropped: {stale:?}");
    assert!(!link_sources::fetch_failed(&old[0]), "nor does its failure count");
    assert_eq!(load(&mut s)["failed"], 0);
    link_sources::supply_fetched(&mut s, &new[0], png(640, 320, [1, 2, 3])).unwrap();
    assert!(link_sources::kept(&path).is_some());
}

/// A file supplied smaller than a later request asks for answers for its own width: the larger
/// one is still to come.
#[test]
fn a_smaller_file_answers_for_its_own_width() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-grown", (1280, 640), [12, 23, 34], 12.5);
    add_source(&mut s, &path, "grown/{side}");
    load(&mut s);
    let small = asked(&s, &path);
    assert!(small.len() == 1 && small[0].width < 1280, "{small:?}");
    // Grown back to 100% while that is on its way: the whole file is asked for.
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 800, "sy": 800})).unwrap();
    load(&mut s);
    assert_eq!(asked(&s, &path).iter().map(|r| r.width).collect::<Vec<_>>(), [1280]);
    let (w, h) = (small[0].width, small[0].height);
    supply(&mut s, &path, &png(w, h, [1, 2, 3])).unwrap();
    assert_eq!(load(&mut s)["loading"], 1, "{w} px is not the 1280 asked for since");
}

/// A placement smaller than the preview asks for at least the preview's pixels, so what arrives
/// is never blurrier than what it replaces.
#[test]
fn a_small_placement_asks_for_no_fewer_pixels_than_the_preview() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-tiny", (1280, 640), [13, 24, 35], 2.0);
    add_source(&mut s, &path, "tiny/{side}");
    load(&mut s);
    let r = asked(&s, &path);
    assert!(r.len() == 1 && r[0].width >= 256, "the preview is 256 px across: {r:?}");
}

/// A supplied file of another shape than the link's is refused: it would be stretched on screen
/// and in output.
#[test]
fn a_supplied_file_of_another_shape_is_refused() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-shape", (640, 320), [14, 25, 36], 100.0);
    add_source(&mut s, &path, "shape/{side}");
    let e = supply(&mut s, &path, &png(320, 320, [1, 2, 3]));
    assert!(e.is_err(), "{e:?}");
    assert!(link_sources::kept(&path).is_none());
    // Rounded to the pixel, a smaller file of the same shape is fine.
    supply(&mut s, &path, &png(321, 160, [1, 2, 3])).unwrap();
}

/// A source whose fetch failed and then is supplied after all is found again.
#[test]
fn a_source_supplied_after_failing_is_found_again() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-again", (640, 320), [15, 26, 37], 100.0);
    add_source(&mut s, &path, "again/{side}");
    assert!(supply(&mut s, &path, b"no picture").is_err());
    assert_eq!(load(&mut s)["failed"], 1);
    supply(&mut s, &path, &png(640, 320, [1, 2, 3])).unwrap();
    assert_eq!(load(&mut s), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}));
    assert_eq!(s.execute("links.list", &json!({})).unwrap()["links"][0]["status"], "ok");
}

/// A truncated file whose header reads is refused: it would draw, and print, half a picture.
#[test]
fn a_truncated_file_is_refused() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-cut", (640, 320), [16, 27, 38], 100.0);
    add_source(&mut s, &path, "cut/{side}");
    let whole = noise_png(640, 320, 4242);
    let e = supply(&mut s, &path, &whole[..whole.len() * 3 / 5]);
    assert!(e.is_err(), "{e:?}");
    assert!(link_sources::kept(&path).is_none());
}

/// A linked image used only in a pattern's art is asked for by `links.loadSources` too, at its
/// placement in the pattern.
#[test]
fn a_linked_image_in_a_pattern_is_asked_for() {
    let _held = hold();
    let dir = Folder::new("source-pattern");
    let pic = dir.file("in-pattern.png");
    write(&pic, &png(640, 320, [17, 28, 39]));
    let mut s = session();
    let id = place(&mut s, &pic);
    s.execute("object.pattern.make", &json!({"ids": [id.0], "edit": false})).unwrap();
    if s.doc().unwrap().doc.node(id).is_some() {
        s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
    }
    let mut path = None;
    s.doc().unwrap().doc.visit_images(|_, im| path = im.link.as_ref().map(|l| l.path.clone()));
    let path = path.expect("the pattern's art links the file");
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&pic).unwrap();
    s.execute("document.open", &json!({"name": "pattern.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    add_source(&mut s, &path, "pattern/{side}");
    assert_eq!(load(&mut s)["loading"], 1);
    assert_eq!(asked(&s, &path).len(), 1);
}

/// What `links.loadSources` asked for is handed out once, whether its document is still open or
/// not: no repaint looks for it again.
#[test]
fn what_load_sources_asks_for_is_handed_out_once() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-closed", (640, 320), [18, 29, 40], 100.0);
    add_source(&mut s, &path, "closed/{side}");
    assert_eq!(load(&mut s)["loading"], 1);
    // Both tabs: the one it was placed in links the file too.
    while s.doc().is_ok() {
        s.execute("file.close", &json!({})).unwrap();
    }
    assert_eq!(asked(&s, &path).len(), 1);
    assert!(asked(&s, &path).is_empty(), "asked for once");
}

/// A source's sidecar in pixel units names the subject in the file's pixels.
#[test]
fn a_source_s_sidecar_in_pixels_names_the_subject() {
    let dir = Folder::new("sources-sidecar-px");
    let pic = dir.file("px-subject.png");
    write(&pic, &png(600, 300, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let path = image(&s, id).link.unwrap().path;
    let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"><Iptc4xmpExt:ImageRegion><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:RegionBoundary rdf:parseType="Resource"><Iptc4xmpExt:rbShape>rectangle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>pixel</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>150</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>60</Iptc4xmpExt:rbY><Iptc4xmpExt:rbW>150</Iptc4xmpExt:rbW><Iptc4xmpExt:rbH>120</Iptc4xmpExt:rbH></Iptc4xmpExt:RegionBoundary><Iptc4xmpExt:rRole><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:Identifier><rdf:Bag><rdf:li>http://cv.iptc.org/newscodes/imageregionrole/mainSubjectArea</rdf:li></rdf:Bag></Iptc4xmpExt:Identifier></rdf:li></rdf:Bag></Iptc4xmpExt:rRole></rdf:li></rdf:Bag></Iptc4xmpExt:ImageRegion></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "px-subject.png?side={side}", "sidecar": xmp}]})).unwrap();
    let subject = s.execute("links.info", &json!({"id": id.0})).unwrap()["subject"].clone();
    assert_eq!(subject, json!({"left": 0.25, "top": 0.2, "right": 0.5, "bottom": 0.6}));
}

#[test]
fn link_info_measures_a_subject_in_pixels_inside_a_symbol() {
    let dir = Folder::new("symbol-subject");
    let pic = dir.file("photo.png");
    write(&pic, &png(600, 300, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let path = image(&s, id).link.unwrap().path;
    let sidecar = subject_xmp(150.).replace(">relative<", ">pixel<").replace(">0.25<", ">150<").replace(">0.4<", ">120<");
    s.execute("links.addSources", &json!({"sources":[{"path":path, "url":"photo", "sidecar":sidecar}]})).unwrap();
    let subject = s.execute("links.info", &json!({"id":id})).unwrap()["subject"].clone();
    assert_eq!(subject["left"], 0.25);
    s.execute("symbol.new", &json!({"name":"Photo", "ids":[id]})).unwrap();
    let mut nested = None;
    s.doc().unwrap().doc.visit_images(|n, _| nested = Some(n.id));
    let nested = nested.unwrap();
    assert!(s.doc().unwrap().doc.node(nested).is_none());
    assert_eq!(s.execute("links.info", &json!({"id":nested})).unwrap()["subject"], subject);
}

/// Supplied pixels take the preview's place, not paint over it: where they are clear, nothing of
/// the preview shows through.
#[test]
fn supplied_pixels_take_the_preview_s_place() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-clear", (640, 320), [19, 30, 41], 100.0);
    add_source(&mut s, &path, "clear/{side}");
    let mut clear = vec![];
    image::RgbaImage::from_pixel(640, 320, image::Rgba([0, 0, 0, 0]))
        .write_to(&mut std::io::Cursor::new(&mut clear), image::ImageFormat::Png)
        .unwrap();
    supply(&mut s, &path, &clear).unwrap();
    assert!(!near(centre_colour(&s.doc().unwrap().doc), [19, 30, 41]), "the preview does not show through");
}

/// A quick fill (`kept_images_only`) decodes nothing: supplied pixels not yet decoded draw as the
/// preview the store holds.
#[test]
fn a_quick_fill_decodes_no_supplied_pixels() {
    let _held = hold();
    let (mut s, _, key, path) = opened_without_its_file("source-quick", (640, 320), [20, 31, 42], 100.0);
    add_source(&mut s, &path, "quick/{side}");
    // The preview decoded.
    centre_colour(&s.doc().unwrap().doc);
    supply(&mut s, &path, &noise_png(640, 320, 4242)).unwrap();
    let opts = vectorcraft_render::RenderOptions { kept_images_only: true, ..Default::default() };
    let shown = link_sources::shown(&s.doc().unwrap().doc);
    let quick = vectorcraft_render::Renderer::new().render(&shown, 400, 300, craft_geom::Affine::IDENTITY, &opts);
    assert!(!vectorcraft_render::image_cached(&shown.images[&key]), "decoded by a quick fill");
    let i = (4 * (150 * quick.width + 200)) as usize;
    assert!(near([quick.pixels[i], quick.pixels[i + 1], quick.pixels[i + 2]], [20, 31, 42]), "the preview is drawn");
}

/// The image caches' budgets have a ceiling: a wrong number can't let them hold all of memory.
#[test]
fn the_image_caches_budgets_have_a_ceiling() {
    let _held = hold();
    let huge = json!(1u64 << 50);
    assert!(Session::new().execute("view.imageCache", &json!({"linked": huge})).is_err());
    assert!(Session::new().execute("view.imageCache", &json!({"decoded": huge})).is_err());
}

/// The straight RGBA `d` draws at document point `at`, on nothing.
fn drawn_at(d: &vectorcraft_doc::Document, at: (f64, f64)) -> [u8; 4] {
    let r = vectorcraft_render::Renderer::new().render_region(
        &link_sources::for_output(d),
        craft_geom::Rect::new(at.0 - 0.5, at.1 - 0.5, at.0 + 0.5, at.1 + 0.5),
        1.0,
        false,
    );
    let px = r.to_straight();
    [px[0], px[1], px[2], px[3]]
}

/// Expand Appearance of a color adjustment on a linked image a host supplied: the recolored
/// image is made from the supplied pixels, not the preview, and is embedded.
#[test]
fn expanding_an_adjusted_sourced_link_recolors_the_supplied_pixels() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("adjust-expand", (640, 320), [21, 32, 43], 100.0);
    add_source(&mut s, &path, "expand/{side}");
    supply(&mut s, &path, &png(640, 320, [210, 40, 40])).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let mut found = None;
    doc.visit_images(|_, im| found = Some(im.clone()));
    let im = found.unwrap();
    assert!(im.key != key && im.link.is_none(), "an embedded, recolored image: {:?}", im.link);
    let rgba = image::load_from_memory(&doc.images[&im.key].bytes).unwrap().to_rgba8();
    assert_eq!(rgba.dimensions(), (640, 320), "made from the supplied pixels");
}

#[test]
fn expanding_a_reduced_link_uses_its_real_pixel_dimensions_and_keeps_its_frame() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("reduced-expand", (1280, 640), [33, 44, 55], 100.0);
    let old = image(&s, id);
    add_source(&mut s, &path, "reduced/{side}");
    supply(&mut s, &path, &png(640, 320, [210, 40, 40])).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("effect.apply", &json!({"effect":"adjust.hueSaturation", "params":{"hue":120}})).unwrap();
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let mut found = None;
    doc.visit_images(|_, im| found = Some(im.clone()));
    let im = found.unwrap();
    assert!(im.link.is_none());
    let pixels = vectorcraft_doc::header_size(&doc.images[&im.key].bytes).unwrap();
    assert_eq!((im.width, im.height), pixels);
    let frame = |im: &vectorcraft_doc::ImageObject| im.xf * craft_geom::Affine::scale_non_uniform(im.width.into(), im.height.into());
    assert_eq!(frame(&im), frame(&old));
}

/// A `w`×`h` JPEG, its left half red and the rest white, whose EXIF orientation 6 says it shows
/// turned a quarter clockwise (`h`×`w`, the red half on top), as a camera held upright stores it.
fn turned_jpeg(w: u32, h: u32) -> Vec<u8> {
    let rgb = image::RgbImage::from_fn(w, h, |x, _| image::Rgb(if x < w / 2 { [220, 0, 0] } else { [255, 255, 255] }));
    let mut jpg = vec![];
    image::DynamicImage::ImageRgb8(rgb).write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
    let exif: Vec<u8> =
        [b"Exif\0\0".as_slice(), b"II", &[0x2a, 0, 8, 0, 0, 0], &[1, 0], &[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0], &[0, 0, 0, 0]].concat();
    let mut turned = jpg[..2].to_vec();
    turned.extend([0xff, 0xe1]);
    turned.extend(u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
    turned.extend(&exif);
    turned.extend(&jpg[2..]);
    turned
}

/// A file whose EXIF orientation turns or flips it is refused: a supplied file is drawn and
/// printed as its pixels are stored, so the host supplies it upright.
#[test]
fn a_supplied_photo_turned_by_its_exif_orientation_is_refused() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-turned", (320, 640), [22, 33, 44], 100.0);
    add_source(&mut s, &path, "turned/{side}");
    let e = supply(&mut s, &path, &turned_jpeg(640, 320)).unwrap_err().to_string();
    assert!(e.contains("supply the picture upright (its EXIF orientation is 6)"), "{e}");
    assert!(link_sources::kept(&path).is_none());
    assert_eq!(load(&mut s)["failed"], 1, "the source failed");
}

/// A fetch that comes after a larger one for the same file, asked for before it, is dropped: the
/// larger pixels stay. Its failure (a timeout) then says nothing of the source either.
#[test]
fn a_late_smaller_fetch_leaves_the_larger_pixels() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-late", (1280, 640), [23, 34, 45], 12.5);
    add_source(&mut s, &path, "late/{side}");
    load(&mut s);
    let small = asked(&s, &path);
    assert!(small.len() == 1 && small[0].width < 1280, "{small:?}");
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 800, "sy": 800})).unwrap();
    load(&mut s);
    let large = asked(&s, &path);
    assert_eq!(large.iter().map(|r| r.width).collect::<Vec<_>>(), [1280]);
    link_sources::supply_fetched(&mut s, &large[0], png(1280, 640, [1, 2, 3])).unwrap();
    let late = link_sources::supply_fetched(&mut s, &small[0], png(small[0].width, small[0].height, [4, 5, 6]));
    assert!(late.is_err(), "{late:?}");
    assert_eq!(link_sources::kept(&path).map(|k| k.0), Some((1280, 640)), "the larger pixels stay");
    assert!(!link_sources::fetch_failed(&small[0]), "a smaller request's failure says nothing now");
    assert_eq!(load(&mut s), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}));
}

/// A file refused for the linked budget while smaller pixels of it are kept: `links.loadSources`
/// says it is over budget, not loaded (the smaller pixels would print), and it is not asked for
/// again.
#[test]
fn a_file_refused_for_the_budget_is_not_loaded_by_older_pixels() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-refused", (1280, 640), [24, 35, 46], 100.0);
    add_source(&mut s, &path, "refused/{side}");
    supply(&mut s, &path, &png(640, 320, [1, 2, 3])).unwrap();
    assert_eq!(load(&mut s)["loading"], 1, "640 px is not the 1280 its placement needs");
    let big = noise_png(1280, 640, 9100);
    let old = link_sources::budget();
    link_sources::set_budget(big.len() / 2);
    let refused = supply(&mut s, &path, &big);
    let l = load(&mut s);
    let again = asked(&s, &path);
    link_sources::set_budget(old);
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(l, json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 1}));
    assert!(again.is_empty(), "{again:?}");
}

/// A linked image drawn larger than its preview before the host gave its source is asked for
/// once the source comes, without being drawn again.
#[test]
fn an_image_drawn_before_its_source_is_asked_for_once_it_comes() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-later", (640, 320), [25, 36, 47], 100.0);
    centre_colour(&s.doc().unwrap().doc);
    assert!(asked(&s, &path).is_empty(), "no source yet");
    add_source(&mut s, &path, "later/{side}");
    assert_eq!(asked(&s, &path).iter().map(|r| r.width).collect::<Vec<_>>(), [640]);
}

/// Linked images drawn together whose files don't all fit the linked budget: the one dropped is
/// not asked for again and again while they all show (each fetch would drop another).
#[test]
fn images_drawn_together_past_the_budget_are_not_fetched_forever() {
    let _held = hold();
    let dir = Folder::new("sources-shown");
    let files: Vec<(String, Vec<u8>)> = (0..3).map(|i| (dir.file(&format!("shown-{i}.png")), noise_png(320, 320, 8800 + i))).collect();
    let mut s = session();
    for (pic, bytes) in &files {
        write(pic, bytes);
        place(&mut s, pic);
    }
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    for (pic, _) in &files {
        std::fs::remove_file(pic).unwrap();
    }
    s.execute("document.open", &json!({"name": "shown.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let mut paths = vec![];
    s.doc().unwrap().doc.visit_images(|_, im| paths.push(im.link.as_ref().unwrap().path.clone()));
    let sources: Vec<_> = paths.iter().map(|p| json!({"path": p, "url": "shown?side={side}"})).collect();
    s.execute("links.addSources", &json!({"sources": sources})).unwrap();
    let size = files.iter().map(|(_, b)| b.len()).max().unwrap();
    let old = link_sources::budget();
    link_sources::set_budget(size * 5 / 2);
    let mut rounds = 0;
    let mut fetched = 0;
    while rounds < 8 {
        vectorcraft_render::Renderer::new().render_region(
            &link_sources::for_output(&s.doc().unwrap().doc),
            craft_geom::Rect::new(0.0, 0.0, 400.0, 300.0),
            4.0,
            true,
        );
        let asked: Vec<_> = link_sources::requests(&s).into_iter().filter(|r| paths.contains(&r.path)).collect();
        if asked.is_empty() {
            break;
        }
        for r in asked {
            let name = r.path.rsplit(['/', '\\']).next().unwrap().to_string();
            let bytes = files.iter().find(|(p, _)| p.ends_with(&name)).unwrap().1.clone();
            fetched += 1;
            link_sources::supply_fetched(&mut s, &r, bytes).unwrap();
        }
        rounds += 1;
    }
    link_sources::set_budget(old);
    assert!(fetched <= 3, "fetched {fetched} times in {rounds} rounds");
}

/// Pixels a source supplied go when the source is given another URL (it may serve other pixels):
/// the preview shows, and prints, until the new one comes.
#[test]
fn pixels_of_an_old_source_go_with_it() {
    let _held = hold();
    let (mut s, _, key, path) = opened_without_its_file("source-old-pixels", (640, 320), [26, 37, 48], 100.0);
    add_source(&mut s, &path, "first/{side}");
    supply(&mut s, &path, &png(640, 320, [1, 2, 3])).unwrap();
    assert!(link_sources::kept(&path).is_some());
    add_source(&mut s, &path, "second/{side}");
    assert!(link_sources::kept(&path).is_none(), "the old URL's pixels go");
    assert!(link_sources::for_output(&s.doc().unwrap().doc).images[&key].is_proxy(), "the preview prints");
}

/// A fetch for more pixels that fails after fewer were kept leaves those drawn, and printed, but
/// counts the image failed: they are fewer than it needs.
#[test]
fn a_failed_larger_fetch_keeps_the_smaller_pixels() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-timeout", (1280, 640), [29, 40, 51], 12.5);
    add_source(&mut s, &path, "timeout/{side}");
    load(&mut s);
    let small = asked(&s, &path);
    link_sources::supply_fetched(&mut s, &small[0], png(small[0].width, small[0].height, [1, 2, 3])).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 800, "sy": 800})).unwrap();
    load(&mut s);
    let large = asked(&s, &path);
    assert!(link_sources::fetch_failed(&large[0]));
    assert_eq!(link_sources::kept(&path).map(|k| k.0.0), Some(small[0].width), "the smaller pixels stay");
    assert_eq!(load(&mut s), json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 0}));
}

/// An image linked to `path`, 64 pt wide at (100, 100), whose preview is the missing-file placeholder.
fn placeholder_link(s: &mut Session, key: &str, path: &str) -> NodeId {
    let placeholder = vectorcraft_doc::links::missing_placeholder().unwrap();
    s.edit("t", |d, _| {
        let bytes = std::sync::Arc::new(placeholder.clone());
        d.images.insert(
            key.into(),
            vectorcraft_doc::ImageBlob { mime: "image/png".into(), bytes: bytes.clone(), proxy: Some(bytes), file_font: Default::default() },
        );
        let im = vectorcraft_doc::ImageObject {
            key: key.into(),
            width: 640,
            height: 640,
            xf: craft_geom::Affine::translate((100.0, 100.0)) * craft_geom::Affine::scale(0.1),
            link: Some(vectorcraft_doc::LinkInfo::new(path)),
            placement: Default::default(),
            pixels: None,
        };
        let n = vectorcraft_doc::Node::new(d.alloc_id(), NodeKind::Image(Box::new(im)));
        let id = n.id;
        let layer = d.layers[0].id;
        d.insert(Some(layer), 0, n)?;
        Ok(id)
    })
    .unwrap()
}

/// A linked image whose preview is the missing-file placeholder, drawn from pixels a host supplied
/// for its file, is recolored by a color adjustment: the placeholder no longer shows.
#[test]
fn supplied_pixels_over_a_placeholder_are_recolored() {
    let _held = hold();
    let mut s = session();
    let id = placeholder_link(&mut s, "missing-art-supplied", "/nowhere/supplied-art.png");
    add_source(&mut s, "/nowhere/supplied-art.png", "art/{side}");
    supply(&mut s, "/nowhere/supplied-art.png", &png(640, 640, [210, 40, 40])).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    let [r, g, b, _] = drawn_at(&s.doc().unwrap().doc, (132.0, 132.0));
    assert!(g > r && g > b, "recolored from red: {:?}", [r, g, b]);
}

/// Art that a renderer keeps for an adjusted image is made again when the pixels a host supplies take the
/// place of the missing-file placeholder, which nothing recolors, and when they go.
#[test]
fn an_adjusted_placeholder_is_recolored_once_its_file_is_supplied() {
    let _held = hold();
    let mut s = session();
    let path = "/nowhere/supplied-later.png";
    let id = placeholder_link(&mut s, "missing-art-later", path);
    add_source(&mut s, path, "later/{side}");
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    let mut renderer = vectorcraft_render::Renderer::new();
    let mut draw = |s: &Session| {
        let shown = link_sources::shown(&s.doc().unwrap().doc);
        let px = renderer.render_region(&shown, craft_geom::Rect::new(131.5, 131.5, 132.5, 132.5), 1.0, false).to_straight();
        [px[0], px[1], px[2]]
    };
    let placeholder = draw(&s);
    supply(&mut s, path, &png(640, 640, [210, 40, 40])).unwrap();
    let [r, g, b] = draw(&s);
    assert!(g > r && g > b, "recolored from red: {:?}", [r, g, b]);
    link_sources::drop_kept(path);
    assert_eq!(draw(&s), placeholder, "the placeholder again, as it is");
}

/// A `w`×`h` noise PNG for path `path`'s source.
fn noisy(w: u32, h: u32, seed: u32) -> Vec<u8> {
    noise_png(w, h, seed)
}

/// `links.loadSources` charges the room pixels asked for again need against the document's own:
/// pixels another document keeps are dropped to make it, so a print never stops at them.
#[test]
fn load_sources_room_counts_this_documents_pixels_alone() {
    let _held = hold();
    let (mut other, _, _, others) = opened_without_its_file("source-room-other", (640, 320), [30, 41, 52], 100.0);
    add_source(&mut other, &others, "room-other/{side}");
    let (mut s, _, _, path) = opened_without_its_file("source-room", (640, 320), [31, 42, 53], 100.0);
    add_source(&mut s, &path, "room/{side}");
    let bytes = noisy(640, 320, 5150);
    let old = link_sources::budget();
    link_sources::set_budget(bytes.len() * 3 / 2);
    supply(&mut s, &path, &bytes).unwrap();
    // Another deck's pixels, supplied since: this one's go.
    supply(&mut other, &others, &noisy(640, 320, 5151)).unwrap();
    assert!(link_sources::kept(&path).is_none());
    let l = load(&mut s);
    asked(&s, &path);
    link_sources::set_budget(old);
    assert_eq!(l, json!({"loaded": 0, "loading": 1, "failed": 0, "overBudget": 0}));
}

/// A file a pixel narrower than asked (a host rounding the other side) and refused for the budget
/// is not asked for again at the width it nearly answers: it is over budget.
#[test]
fn a_refused_file_a_pixel_short_is_not_asked_for_again() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-short-refused", (1280, 640), [32, 43, 54], 100.0);
    add_source(&mut s, &path, "short-refused/{width}x{height}");
    load(&mut s);
    let r = asked(&s, &path);
    assert_eq!(r.iter().map(|r| r.width).collect::<Vec<_>>(), [1280]);
    let big = noisy(1279, 639, 6160);
    let old = link_sources::budget();
    link_sources::set_budget(big.len() / 2);
    assert!(link_sources::supply_fetched(&mut s, &r[0], big).is_err());
    let l = load(&mut s);
    let again = asked(&s, &path);
    link_sources::set_budget(old);
    assert_eq!(l, json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 1}));
    assert!(again.is_empty(), "{again:?}");
}

/// A source that failed, or whose larger file the budget refused, while pixels that still cover
/// what its placement needs are kept: those print, so the image is loaded.
#[test]
fn kept_pixels_that_cover_the_need_are_loaded_after_a_failure() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-covered", (1280, 640), [33, 44, 55], 12.5);
    add_source(&mut s, &path, "covered/{side}");
    load(&mut s);
    let small = asked(&s, &path);
    link_sources::supply_fetched(&mut s, &small[0], png(small[0].width, small[0].height, [1, 2, 3])).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 800, "sy": 800})).unwrap();
    load(&mut s);
    let large = asked(&s, &path);
    assert!(link_sources::fetch_failed(&large[0]));
    s.execute("object.scale", &json!({"sx": 12.5, "sy": 12.5})).unwrap();
    assert_eq!(load(&mut s), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}), "failed, but covered");
    // Refused for the budget the same way.
    add_source(&mut s, &path, "covered-again/{side}");
    supply(&mut s, &path, &png(small[0].width, small[0].height, [1, 2, 3])).unwrap();
    let big = noisy(1280, 640, 7170);
    let old = link_sources::budget();
    link_sources::set_budget(big.len() / 2);
    assert!(supply(&mut s, &path, &big).is_err());
    let l = load(&mut s);
    link_sources::set_budget(old);
    assert_eq!(l, json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}), "refused, but covered");
}

/// Pixels the budget dropped are asked for again at the size their placement needs now. A reply with
/// fewer is shown, being more than the preview, but the source fails: it is not asked for again.
#[test]
fn dropped_pixels_are_asked_for_again_at_the_size_needed() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-narrower", (1280, 640), [34, 45, 56], 100.0);
    add_source(&mut s, &path, "narrower/{side}");
    supply(&mut s, &path, &png(1280, 640, [1, 2, 3])).unwrap();
    link_sources::drop_kept(&path);
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 12.5, "sy": 12.5})).unwrap();
    assert_eq!(load(&mut s)["loading"], 1);
    let r = asked(&s, &path);
    assert!(r.len() == 1 && r[0].width > 320 && r[0].width < 1280, "{r:?}");
    assert!(link_sources::supply_fetched(&mut s, &r[0], png(320, 160, [4, 5, 6])).is_err());
    assert_eq!(link_sources::kept(&path).map(|k| k.0), Some((320, 160)));
    assert_eq!(load(&mut s), json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 0}));
}

/// A fetch the source no longer waits for changes nothing, unless nothing is kept or asked for
/// (it is taken), or it brings more pixels than are kept: a failed source stays failed, an idle one
/// is not failed by it.
#[test]
fn a_fetch_not_waited_for_changes_nothing() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-unawaited", (640, 320), [35, 46, 57], 100.0);
    add_source(&mut s, &path, "unawaited/{side}");
    load(&mut s);
    let r = asked(&s, &path);
    assert!(supply(&mut s, &path, b"no picture").is_err());
    assert!(link_sources::supply_fetched(&mut s, &r[0], png(640, 320, [1, 2, 3])).is_err(), "a failed source is not waiting");
    assert_eq!(load(&mut s)["failed"], 1, "still failed");
    // Moved away and back: the source is idle, and the old request's URL is its URL again.
    add_source(&mut s, &path, "elsewhere/{side}");
    add_source(&mut s, &path, "unawaited/{side}");
    let _ = link_sources::supply_fetched(&mut s, &r[0], b"no picture".to_vec());
    assert_eq!(load(&mut s)["failed"], 0, "bad bytes it did not wait for fail nothing");
}

/// Without a host that fetches (the desktop, a headless host), `links.loadSources` asks for
/// nothing: an image without its pixels is failed, not loading forever, until they are supplied by
/// hand.
#[test]
fn without_a_fetcher_load_sources_ends() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-desktop", (640, 320), [36, 47, 58], 100.0);
    add_source(&mut s, &path, "desktop/{side}");
    link_sources::set_fetcher(false);
    let first = load(&mut s);
    let asked_then = asked(&s, &path);
    supply(&mut s, &path, &png(640, 320, [1, 2, 3])).unwrap();
    let then = load(&mut s);
    link_sources::set_fetcher(true);
    assert_eq!(first, json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 0}));
    assert!(asked_then.is_empty());
    assert_eq!(then["loaded"], 1);
}

/// What the model drives the fetch machine with: the host's calls, the canvas drawing, the web
/// shell's fetches answering in any order, the linked budget, documents closing and opening.
#[derive(Clone, Debug)]
enum Event {
    /// `links.addSources` for path `0`; with `1`, a new URL (a re-point).
    Add(usize, bool),
    /// Image `0` placed at the `1`th of [`MODEL_SCALES`].
    Scale(usize, usize),
    /// Both images drawn magnified past their previews.
    Draw,
    /// The `0`th fetch under way (modulo how many there are) answers, as [`Reply`] `1`.
    Reply(usize, usize),
    /// The linked budget set to the `0`th of the model's budgets.
    Budget(usize),
    /// `links.loadSources`.
    Load,
    /// Every document closed.
    Close,
    /// The document opened again in two tabs, when none is: the first's placements at the
    /// smallest scale, the second's (active) at the model's.
    Open,
    /// `links.supplySource` for path `0`, at the width of the `1`th of [`MODEL_SCALES`].
    Hand(usize, usize),
}

/// The placements' scales: the file's pixels a placement needs at 300 ppi.
const MODEL_SCALES: [f64; 4] = [0.25, 0.5, std::f64::consts::FRAC_1_SQRT_2, 1.0];
/// The model's files' pixel size.
const MODEL_FILE: (u32, u32) = (1024, 512);

fn event() -> impl proptest::strategy::Strategy<Value = Event> {
    use proptest::prelude::*;
    prop_oneof![
        1 => (0usize..2, any::<bool>()).prop_map(|(p, r)| Event::Add(p, r)),
        1 => (0usize..2, 0usize..MODEL_SCALES.len()).prop_map(|(i, k)| Event::Scale(i, k)),
        3 => Just(Event::Draw),
        4 => (any::<usize>(), 0usize..6).prop_map(|(i, r)| Event::Reply(i, r)),
        1 => (0usize..2, 0usize..MODEL_SCALES.len()).prop_map(|(i, k)| Event::Hand(i, k)),
        1 => (0usize..3).prop_map(Event::Budget),
        2 => Just(Event::Load),
        1 => Just(Event::Close),
        1 => Just(Event::Open),
    ]
}

/// One run of the model: the paths, their URLs' versions and epochs (each `links.addSources`
/// starts one), the fetches under way, and what each supplied file's bytes came from.
struct Model {
    s: Session,
    saved: Vec<u8>,
    ids: [NodeId; 2],
    keys: [String; 2],
    paths: [String; 2],
    scales: [usize; 2],
    added: [bool; 2],
    version: [u32; 2],
    epoch: [u32; 2],
    /// Fetches under way, with the epoch of their path they were asked in.
    flying: Vec<(link_sources::SourceRequest, u32)>,
    /// Supplied bytes → (path, version).
    made: std::collections::HashMap<Vec<u8>, (usize, u32)>,
    /// The widest pixels supplied for each path's URL now.
    widest: [u32; 2],
    budgets: [usize; 3],
}

impl Model {
    fn new(run: u32) -> Self {
        let dir = Folder::new(&format!("model-{run}"));
        let pics = [0, 1].map(|i| dir.file(&format!("model-{run}-{i}.png")));
        let mut s = session();
        let mut ids = [NodeId(0); 2];
        for (i, pic) in pics.iter().enumerate() {
            write(pic, &png(MODEL_FILE.0, MODEL_FILE.1, [61, 62 + i as u8, 63]));
            ids[i] = place(&mut s, pic);
        }
        let keys = ids.map(|id| image(&s, id).key);
        let paths = ids.map(|id| image(&s, id).link.unwrap().path);
        let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
        for pic in &pics {
            std::fs::remove_file(pic).unwrap();
        }
        while s.doc().is_ok() {
            s.execute("file.close", &json!({})).unwrap();
        }
        let one = png(MODEL_FILE.0, MODEL_FILE.1, [1, 2, 3]).len();
        let mut m = Model {
            s,
            saved,
            ids,
            keys,
            paths,
            scales: [3, 3],
            added: [false; 2],
            version: [0; 2],
            epoch: [0; 2],
            flying: vec![],
            made: Default::default(),
            widest: [0; 2],
            budgets: [64 << 20, one * 3 / 2, 0],
        };
        m.open();
        m
    }

    fn open(&mut self) {
        if self.s.doc().is_ok() {
            return;
        }
        let data = vectorcraft_format::base64_encode(&self.saved);
        let scales = self.scales;
        for tab in 0..2 {
            self.s.execute("document.open", &json!({"name": format!("model-{tab}.vectorcraft"), "dataBase64": data})).unwrap();
            self.scales = if tab == 0 { [0, 0] } else { scales };
            for i in 0..2 {
                self.place(i);
            }
        }
    }

    /// Image `i` placed side by side with the other, at its scale.
    fn place(&mut self, i: usize) {
        if self.s.doc().is_err() {
            return;
        }
        // Points per file pixel for the scale asked at 300 ppi.
        let k = MODEL_SCALES[self.scales[i]] * 72.0 / 300.0;
        let (id, x) = (self.ids[i], 20.0 + 260.0 * i as f64);
        self.s
            .edit("t", |d, _| {
                if let Some(NodeKind::Image(im)) = d.node_mut(id).map(|n| &mut n.kind) {
                    im.xf = craft_geom::Affine::translate((x, 20.0)) * craft_geom::Affine::scale(k);
                }
                Ok(())
            })
            .unwrap();
    }

    fn url(&self, i: usize) -> String {
        format!("model/{i}/v{}/{{width}}x{{height}}", self.version[i])
    }

    fn color(i: usize, version: u32) -> [u8; 3] {
        [10 + i as u8 * 100, (version % 250) as u8, 77]
    }

    /// Bytes from path `i`'s URL of version `version`, `w` × `h`.
    fn bytes(&mut self, i: usize, version: u32, w: u32, h: u32) -> Vec<u8> {
        let b = png(w, h, Self::color(i, version));
        self.made.insert(b.clone(), (i, version));
        b
    }

    /// The web shell's frame: what the engine asks for now is fetched.
    fn frame(&mut self) {
        for r in link_sources::requests(&self.s) {
            let Some(i) = self.paths.iter().position(|p| *p == r.path) else { continue };
            self.flying.push((r, self.epoch[i]));
        }
    }

    fn step(&mut self, e: &Event) {
        match *e {
            Event::Add(i, repoint) => {
                if repoint {
                    self.version[i] += 1;
                    self.widest[i] = 0;
                }
                let source = link_sources::LinkSource { url: self.url(i), sidecar: None };
                link_sources::add(vec![(self.paths[i].clone(), source)], None).unwrap();
                self.added[i] = true;
                self.epoch[i] += 1;
            }
            Event::Scale(i, k) => {
                self.scales[i] = k;
                self.place(i);
            }
            Event::Draw => {
                if let Ok(st) = self.s.doc() {
                    for i in 0..2 {
                        let x = 20.0 + 260.0 * i as f64 + 10.0;
                        let r = craft_geom::Rect::new(x, 25.0, x + 1.0, 26.0);
                        vectorcraft_render::Renderer::new().render_region(&link_sources::for_output(&st.doc), r, 8.0, true);
                    }
                }
            }
            Event::Reply(at, how) => {
                if self.flying.is_empty() {
                    return;
                }
                let (r, _) = self.flying.remove(at % self.flying.len());
                let i = self.paths.iter().position(|p| *p == r.path).unwrap();
                // The version of the URL it was asked from.
                let version = (0..=self.version[i]).rev().find(|v| r.url.starts_with(&format!("model/{i}/v{v}/"))).unwrap();
                let (w, h) = match how {
                    0 => (r.width, r.height),
                    1 => ((r.width / 2).max(1), (r.height / 2).max(1)),
                    2 => MODEL_FILE,
                    // A pixel short, as a host rounding the other side.
                    5 => (r.width.saturating_sub(1).max(1), (r.width.saturating_sub(1).max(1) * MODEL_FILE.1).div_ceil(MODEL_FILE.0)),
                    _ => (0, 0),
                };
                match how {
                    3 => {
                        let _ = link_sources::supply_fetched(&mut self.s, &r, b"no picture".to_vec());
                    }
                    4 => {
                        link_sources::fetch_failed(&r);
                    }
                    _ => {
                        let bytes = self.bytes(i, version, w, h);
                        let _ = link_sources::supply_fetched(&mut self.s, &r, bytes.clone());
                        self.note_kept(i, &bytes, w);
                    }
                }
            }
            Event::Budget(b) => link_sources::set_budget(self.budgets[b]),
            Event::Load => {
                self.load();
            }
            Event::Close => {
                while self.s.doc().is_ok() {
                    self.s.execute("file.close", &json!({})).unwrap();
                }
            }
            Event::Open => self.open(),
            Event::Hand(i, k) => {
                let w = (f64::from(MODEL_FILE.0) * MODEL_SCALES[k]).ceil() as u32;
                let h = (w * MODEL_FILE.1).div_ceil(MODEL_FILE.0);
                let bytes = self.bytes(i, self.version[i], w, h);
                let _ = link_sources::supply(&mut self.s, &self.paths[i].clone(), bytes.clone());
                self.note_kept(i, &bytes, w);
            }
        }
        self.frame();
    }

    /// Note `bytes`, `w` pixels wide, as supplied for path `i` when they were kept.
    fn note_kept(&mut self, i: usize, bytes: &[u8], w: u32) {
        if link_sources::kept(&self.paths[i]).is_some_and(|k| k.1.as_slice() == bytes) {
            self.widest[i] = self.widest[i].max(w);
        }
    }

    /// `links.loadSources`, its counts held to (d): each image with a source counted once.
    fn load(&mut self) -> Option<serde_json::Value> {
        let l = self.s.execute("links.loadSources", &json!({})).ok()?;
        let n = |k: &str| l[k].as_u64().unwrap();
        let sourced = self.added.iter().filter(|a| **a).count() as u64;
        assert_eq!(n("loaded") + n("loading") + n("failed"), sourced, "(d) each image counted once: {l}");
        assert!(n("overBudget") <= n("failed"), "{l}");
        Some(l)
    }

    /// Each path's failed or not, and its kept pixels' width, with its URL's version.
    fn standing(&self) -> [(bool, Option<u32>, u32); 2] {
        [0, 1].map(|i| (link_sources::is_failed(&self.paths[i]), link_sources::kept(&self.paths[i]).map(|k| k.0.0), self.version[i]))
    }

    /// The invariants across step `e`, from `before`: a failed path stays failed until its source is
    /// given again or a file supplied by hand; kept pixels never give way to fewer (but by a pixel)
    /// while the URL stays.
    fn check_after(&self, e: &Event, before: [(bool, Option<u32>, u32); 2]) {
        let now = self.standing();
        for i in 0..2 {
            let given = matches!(*e, Event::Add(p, _) | Event::Hand(p, _) if p == i);
            assert!(!before[i].0 || now[i].0 || given, "a failed path {i} stopped failing on {e:?}");
            // (The budget may drop them.)
            if let (Some(w), Some(n), true) = (before[i].1, now[i].1, before[i].2 == now[i].2) {
                assert!(n.saturating_add(1) >= w, "path {i}'s kept pixels shrank from {w} to {n} on {e:?}");
            }
        }
    }

    /// The invariants after every step.
    fn check(&self) {
        for i in 0..2 {
            // (a) The fetches under way for a path since its source was last given are few: one a
            // size it is asked for at, and one asked for again after the budget dropped it.
            let now = self.flying.iter().filter(|(r, e)| r.path == self.paths[i] && *e == self.epoch[i]).count();
            assert!(now <= MODEL_SCALES.len() + 1, "(a) {now} fetches under way for one path");
            let kept = link_sources::kept(&self.paths[i]);
            // (c) No pixels of an old URL are drawn or output.
            if let Some((size, bytes)) = &kept {
                let from = self.made.get(bytes.as_slice()).copied();
                assert_eq!(from, Some((i, self.version[i])), "(c) pixels kept for path {i} come from its URL now");
                // (e) They are no more than was supplied.
                assert!(size.0 <= self.widest[i], "(e) {} kept of the {} supplied", size.0, self.widest[i]);
            }
            if let Ok(st) = self.s.doc() {
                let out = link_sources::for_output(&st.doc);
                let blob = &out.images[&self.keys[i]];
                if !blob.is_proxy() {
                    assert_eq!(self.made.get(blob.bytes.as_slice()).copied(), Some((i, self.version[i])), "(c) output");
                }
            }
        }
    }

    /// (b) With nothing drawn, `links.loadSources` called a frame at a time, and every fetch
    /// answered, `loading` reaches 0 within a few rounds.
    fn settle(&mut self) {
        self.open();
        for _ in 0..12 {
            let l = self.load().unwrap();
            self.frame();
            self.check();
            if l["loading"] == 0 {
                return;
            }
            while !self.flying.is_empty() {
                self.step(&Event::Reply(0, 0));
                self.check();
            }
        }
        panic!("(b) loadSources still loading after 12 rounds: {}", self.load().unwrap());
    }
}

proptest::proptest! {
    /// The fetch machine driven by any sequence of events keeps its invariants: (a) the fetches
    /// under way are bounded; (b) `links.loadSources` stops loading once nothing more is drawn;
    /// (c) no pixels of an old URL are drawn or output after a re-point; (d) an image is never
    /// counted both loaded and failed; (e) the pixels kept never pass those
    /// supplied. No clock: the order of events is the model's.
    #[test]
    fn the_fetch_machine_keeps_its_invariants(events in proptest::collection::vec(event(), 1..40)) {
        static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let _held = hold();
        let old = link_sources::budget();
        let mut m = Model::new(RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for e in &events {
                let before = m.standing();
                m.step(e);
                m.check();
                m.check_after(e, before);
            }
            m.settle();
        }));
        link_sources::set_budget(old);
        if let Err(e) = outcome {
            std::panic::resume_unwind(e);
        }
    }
}

/// Another image that links the same path, opened after the path's pixels came, shows them without
/// a fetch: once, so pixels the budget drops don't come back by being drawn.
#[test]
fn pixels_kept_for_a_path_serve_an_image_opened_later() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-later", (640, 320), [61, 72, 83], 100.0);
    add_source(&mut s, &path, "later/{side}");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    // The same link of a file that has changed since: its image has another key.
    let mut doc = (*s.doc().unwrap().doc).clone();
    let other = format!("{key}-later");
    let blob = doc.images[&key].clone();
    doc.images.insert(other.clone(), blob);
    doc.images.remove(&key);
    if let Some(vectorcraft_doc::NodeKind::Image(im)) = doc.node_mut(id).map(|n| &mut n.kind) {
        im.key = other.clone();
    }
    let saved = vectorcraft_format::save(&doc, false);
    s.execute("document.open", &json!({"name": "later.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let other = image(&s, id).key;
    assert_ne!(other, key);
    centre_colour(&s.doc().unwrap().doc);
    assert_eq!(asked(&s, &path).len(), 0, "the pixels are here");
    assert!(near(centre_colour(&s.doc().unwrap().doc), SUPPLIED), "and drawn");
    assert_eq!(load(&mut s)["loaded"], 1);
    link_sources::drop_kept(&path);
    centre_colour(&s.doc().unwrap().doc);
    assert_eq!(asked(&s, &path).len(), 0, "dropped, they are not asked for again by being drawn");
    assert!(link_sources::kept(&path).is_none());
}

/// Pixels fewer than the preview's are refused: they would be shown, and output, in its place.
#[test]
fn pixels_fewer_than_the_preview_s_are_refused() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-coarse", (640, 320), [62, 73, 84], 100.0);
    add_source(&mut s, &path, "coarse/{side}");
    assert!(supply(&mut s, &path, &png(64, 32, SUPPLIED)).is_err());
    assert!(link_sources::kept(&path).is_none());
}

/// Pixels just as many as the preview's take its place everywhere: the canvas, output and an edit
/// made from them all show the one blob.
#[test]
fn pixels_as_many_as_the_preview_s_are_shown_output_and_edited_alike() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-even", (1280, 640), [66, 77, 88], 100.0);
    add_source(&mut s, &path, "even/{side}");
    let bytes = png(256, 128, [210, 40, 40]);
    supply(&mut s, &path, &bytes).unwrap();
    let st = s.doc().unwrap();
    let shown = link_sources::shown(&st.doc);
    assert_eq!(shown.images[&key].bytes.as_ref(), &bytes);
    assert!(std::sync::Arc::ptr_eq(&shown, &link_sources::shown(&st.doc)), "the same document while nothing changes");
    assert!(std::sync::Arc::ptr_eq(&shown.images[&key].bytes, &link_sources::for_output(&st.doc).images[&key].bytes));
    let doc = (*st.doc).clone();
    let edited = doc.picture(&key).unwrap().bytes.clone();
    assert!(std::sync::Arc::ptr_eq(&shown.images[&key].bytes, &edited));
    assert!(doc.images[&key].is_proxy(), "the stored preview is unchanged");
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let mut left = 0;
    s.doc().unwrap().doc.visit_images(|_, im| left += usize::from(im.link.is_some()));
    assert_eq!(left, 0, "expanded from the supplied pixels");
}

/// Two paths linked by images that share one key (the same bytes): giving one a new URL leaves the
/// other's file shown.
#[test]
fn a_moved_source_leaves_another_path_s_file_of_the_same_key() {
    let _held = hold();
    let (s, id, key, path) = opened_without_its_file("source-shared", (640, 320), [67, 78, 89], 100.0);
    let mut doc = (*s.doc().unwrap().doc).clone();
    let mut twin = doc.node(id).unwrap().clone();
    twin.id = doc.alloc_id();
    let other = format!("{path}.twin.png");
    let NodeKind::Image(im) = &mut twin.kind else { panic!("an image") };
    im.link = Some(vectorcraft_doc::LinkInfo::new(&other));
    doc.insert(Some(doc.layers[0].id), 0, twin).unwrap();
    let mut s = session();
    let saved = vectorcraft_format::save(&doc, false);
    s.execute("document.open", &json!({"name": "shared.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let bytes = png(640, 320, SUPPLIED);
    for p in [&path, &other] {
        add_source(&mut s, p, "shared/{side}");
        supply(&mut s, p, &bytes).unwrap();
    }
    add_source(&mut s, &path, "shared-moved/{side}");
    let shown = link_sources::shown(&s.doc().unwrap().doc);
    assert_eq!(shown.images[&key].bytes.as_ref(), &bytes);
}

/// Drawing a linked image counts its file as used even when only a reduced copy made earlier is
/// painted, so the budget drops the files of images off screen first.
#[test]
fn a_file_on_screen_outlives_those_off_screen() {
    let _held = hold();
    let mut docs = ["screen-on", "screen-off-1", "screen-off-2"].map(|n| opened_without_its_file(n, (640, 320), [68, 79, 90], 10.0));
    let files = [0, 1, 2].map(|i| noisy(640, 320, 9900 + i));
    let old = link_sources::budget();
    link_sources::set_budget(files[0].len() * 5 / 2);
    let mut r = vectorcraft_render::Renderer::new();
    let canvas = vectorcraft_render::RenderOptions { image_mips: true, ..Default::default() };
    for i in 0..3 {
        let (s, _, _, path) = &mut docs[i];
        add_source(s, path, "screen/{side}");
        supply(s, path, &files[i]).unwrap();
        r.render(&link_sources::shown(&docs[0].0.doc().unwrap().doc), 400, 300, craft_geom::Affine::IDENTITY, &canvas);
    }
    let kept = [0, 1, 2].map(|i| link_sources::kept(&docs[i].3).is_some());
    link_sources::set_budget(old);
    assert_eq!(kept, [true, false, true]);
}

/// Rasterize, which makes pixels from what the document shows, draws the supplied file.
#[test]
fn rasterize_draws_the_supplied_file() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-draws", (640, 320), [69, 80, 91], 100.0);
    add_source(&mut s, &path, "draws/{side}");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.rasterize", &json!({"ppi": 72})).unwrap();
    let mut made = None;
    let doc = &s.doc().unwrap().doc;
    doc.visit_images(|_, im| made = Some(im.key.clone()));
    let rgba = image::load_from_memory(&doc.images[&made.unwrap()].bytes).unwrap().to_rgba8();
    let [r, g, b, _] = rgba.get_pixel(rgba.width() / 2, rgba.height() / 2).0;
    assert!(near([r, g, b], SUPPLIED), "Rasterize draws the file: {:?}", [r, g, b]);
}

/// Print shows the pixels a host supplied, not the preview.
#[test]
fn a_sourced_link_prints_its_supplied_pixels() {
    let _held = hold();
    let (mut s, _, key, path) = opened_without_its_file("source-print", (640, 320), [63, 74, 85], 100.0);
    add_source(&mut s, &path, "print/{side}");
    let bytes = png(640, 320, SUPPLIED);
    supply(&mut s, &path, &bytes).unwrap();
    let art = crate::cmd::print::printed_art(s.doc().unwrap());
    assert_eq!(art.images[&key].bytes.as_ref(), &bytes);
}

/// A linked image in a symbol shown as a graphic in type is asked for at the size the type shows
/// it; one in a symbol nothing places needs nothing.
#[test]
fn a_linked_image_in_type_is_asked_for_and_an_unplaced_one_is_not() {
    let _held = hold();
    let (s, id, _, path) = opened_without_its_file("source-inline", (640, 320), [64, 75, 86], 100.0);
    let mut doc = (*s.doc().unwrap().doc).clone();
    let art = doc.node(id).unwrap().clone();
    doc.remove(id).unwrap();
    doc.symbols.push(vectorcraft_doc::Symbol { name: "Mark".into(), art: std::sync::Arc::new(art), dynamic: false });
    let open = |doc: &vectorcraft_doc::Document| {
        let mut s = session();
        let saved = vectorcraft_format::save(doc, false);
        s.execute("document.open", &json!({"name": "inline.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
        s
    };
    let mut unplaced = open(&doc);
    add_source(&mut unplaced, &path, "inline/{side}");
    assert_eq!(load(&mut unplaced), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}));
    assert_eq!(asked(&unplaced, &path).len(), 0);

    let mut s = open(&doc);
    let made = s.execute("text.create", &json!({"x": 100.0, "y": 100.0, "text": "a", "size": 40.0})).unwrap();
    s.execute("text.insertInline", &json!({"id": made["id"], "at": 1, "symbol": "Mark", "scale": 1.0})).unwrap();
    assert_eq!(load(&mut s)["loading"], 1);
    let asked = asked(&s, &path);
    // 40 pt tall at 300 ppi is 167 of its 320 pixels: the next step, 1/√2 of the file, not all of it.
    assert_eq!(asked.iter().map(|r| (r.width, r.height)).collect::<Vec<_>>(), [(453, 227)]);
}

/// Symbols nested so that each shows the one before twice, at sizes of its own, draw it more times than can be
/// counted out: what the document needs, and what Expand Appearance would refuse, are found all the same.
#[test]
fn symbols_nested_past_counting_are_looked_in() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-nested", (640, 320), [65, 76, 87], 100.0);
    add_source(&mut s, &path, "nested/{side}");
    let nested = |apart: bool| {
        let mut doc = (*s.doc().unwrap().doc).clone();
        let mut art = doc.node(id).unwrap().clone();
        for level in 0..40 {
            let name = format!("Level {level}");
            doc.symbols.push(vectorcraft_doc::Symbol { name: name.clone(), art: std::sync::Arc::new(art), dynamic: false });
            let mut shown = |scale: f64| {
                let kind = vectorcraft_doc::NodeKind::SymbolInstance { symbol: name.clone(), xf: craft_geom::Affine::scale(scale) };
                std::sync::Arc::new(vectorcraft_doc::Node::new(doc.alloc_id(), kind))
            };
            let other = if apart { 0.4 + 0.002 * f64::from(level) } else { 0.5 };
            let children = vec![shown(0.5), shown(other)];
            art = vectorcraft_doc::Node::new(doc.alloc_id(), vectorcraft_doc::NodeKind::Group { children, clip: false });
        }
        doc.remove(id).unwrap();
        doc.insert(Some(doc.layers[0].id), 0, art).unwrap();
        doc
    };
    // Drawn at one size at each level: at 2⁻⁴⁰ of its size, the preview's pixels are enough.
    let same = nested(false);
    assert_eq!(link_sources::needed_scale(&same, &key).map(|scale| scale < 1e-6), Some(true));
    // At more sizes than are looked at: the file whole.
    let apart = nested(true);
    assert_eq!(link_sources::needed_scale(&apart, &key), Some(1.0));
    let mut seen = Default::default();
    let root = &apart.layers[0];
    assert_eq!(crate::cmd::effectcmd::unloaded_adjusted_link(&apart, root, false, &mut seen), None, "nothing adjusts it");
    seen.clear();
    assert!(crate::cmd::effectcmd::unloaded_adjusted_link(&apart, root, true, &mut seen).is_some());
}

/// A symbol placed small that something else shows too (a 3D object's graphic, at a size of its own) needs its
/// file whole, and so does an image an effect enlarges; a small placement alone does not.
#[test]
fn a_file_shown_larger_than_its_placement_is_needed_whole() {
    use vectorcraft_doc::{Effect, NodeKind, Symbol};
    let _held = hold();
    let (s, id, key, _) = opened_without_its_file("source-shown-larger", (1280, 640), [31, 62, 93], 10.0);
    let base = (*s.doc().unwrap().doc).clone();
    let small = link_sources::needed_scale(&base, &key).unwrap();
    assert!(small < 0.5, "{small}");

    let effect = |id: &str, params: serde_json::Value| Effect { id: id.into(), params, visible: true };
    let mut enlarged = base.clone();
    enlarged.node_mut(id).unwrap().appearance.effects.push(effect("distort.transform", json!({"scaleH": 500, "scaleV": 500})));
    assert_eq!(link_sources::needed_scale(&enlarged, &key), Some(1.0), "enlarged by an effect");

    let mut doc = base;
    let art = doc.remove(id).unwrap();
    doc.symbols.push(Symbol { name: "Photo".into(), art, dynamic: false });
    let layer = doc.layers[0].id;
    let instance = vectorcraft_doc::Node::new(doc.alloc_id(), NodeKind::SymbolInstance { symbol: "Photo".into(), xf: craft_geom::Affine::IDENTITY });
    doc.insert(Some(layer), 0, instance).unwrap();
    assert_eq!(link_sources::needed_scale(&doc, &key), Some(small), "the instance alone");
    let solid = vectorcraft_doc::Node::new(doc.alloc_id(), NodeKind::Group { children: vec![], clip: false });
    let solid_id = solid.id;
    doc.insert(Some(layer), 0, solid).unwrap();
    let graphics = json!({"graphics": [{"symbol": "Photo", "scale": 900}]});
    doc.node_mut(solid_id).unwrap().appearance.effects.push(effect(vectorcraft_render::effects::EXTRUDE, graphics));
    assert_eq!(link_sources::needed_scale(&doc, &key), Some(1.0), "a 3D object's graphic shows it too");
}

/// A link with no preview of its file shows a small stand-in: its source is still asked for at least as many
/// pixels as a preview has, which it is then not refused for.
#[test]
fn a_link_showing_a_stand_in_asks_for_a_previews_pixels() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-stand-in", (2560, 1280), [41, 52, 63], 1.0);
    s.edit("t", |d, _| {
        let blob = d.images.get_mut(&key).unwrap();
        let stand_in = std::sync::Arc::new(png(64, 32, [41, 52, 63]));
        (blob.bytes, blob.proxy) = (stand_in.clone(), Some(stand_in));
        Ok(())
    })
    .unwrap();
    assert!(image(&s, id).link.is_some());
    add_source(&mut s, &path, "stand-in/{side}");
    load(&mut s);
    let list = asked(&s, &path);
    let sizes: Vec<_> = list.iter().map(|r| (r.width, r.height)).collect();
    assert_eq!(sizes, [(256, 128)]);
    link_sources::supply_fetched(&mut s, &list[0], png(256, 128, [41, 52, 63])).unwrap();
}

/// Save writes the pixels a host supplied into the formats other apps read, as Export does: into the art of an EPS
/// file and the pages of an `.ai` file, the old version 7 kind too. The document they carry to be opened again keeps
/// its preview, whose file is still to be read.
#[test]
fn a_save_for_other_apps_writes_the_supplied_pixels() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-saved", (1280, 640), [71, 82, 93], 100.0);
    add_source(&mut s, &path, "saved/{side}");
    // Noise, which no format makes small.
    let mut seed = 7_u32;
    let noise = image::RgbImage::from_fn(1280, 640, |_, _| {
        image::Rgb(std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        }))
    });
    let mut bytes = vec![];
    noise.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    supply(&mut s, &path, &bytes).unwrap();
    // Each with whether its art shows the picture whole, and whether it carries the document as it is.
    for (options, whole, reopens) in [
        (json!({"format": "eps", "previewFormat": "none", "thumbnails": false}), true, true),
        (json!({"format": "eps", "previewFormat": "none", "thumbnails": false, "includeLinkedFiles": true}), true, true),
        (json!({"format": "ai"}), true, true),
        (json!({"format": "ai", "pdfCompatible": false}), false, true),
        (json!({"format": "ai", "aiVersion": "7"}), true, false),
    ] {
        let saved = s.execute("file.saveCopy", &options).unwrap();
        let data = saved["dataBase64"].as_str().unwrap();
        assert_eq!(data.len() > 1_500_000, whole, "{options}: {} characters", data.len());
        if reopens {
            let mut t = session();
            t.execute("document.open", &json!({"name": saved["name"], "dataBase64": data})).unwrap();
            let doc = &t.doc().unwrap().doc;
            assert!(doc.images[&image(&t, id).key].is_proxy(), "{options}: its own document waits for the file");
        }
    }
}

/// A source is kept under the path the link names, a space at its ends included.
#[test]
fn a_path_with_spaces_at_its_ends_is_matched_as_it_is() {
    let _held = hold();
    let (mut s, id, _, _) = opened_without_its_file("source-spaced", (640, 320), [58, 69, 81], 100.0);
    let path = " photos/spaced.png ";
    s.edit("t", |d, _| {
        let Some(NodeKind::Image(im)) = d.node_mut(id).map(|n| &mut n.kind) else { panic!("an image") };
        im.link.as_mut().unwrap().path = path.into();
        Ok(())
    })
    .unwrap();
    add_source(&mut s, path, "spaced/{side}");
    supply(&mut s, path, &png(640, 320, SUPPLIED)).unwrap();
    assert!(near(centre_colour(&s.doc().unwrap().doc), SUPPLIED));
}

/// The commands that make art from an image's pixels make it from what the canvas shows, the file a host supplied:
/// Flatten Transparency, Image Trace and Create Object Mosaic.
#[test]
fn art_made_from_a_sourced_link_is_made_from_the_supplied_pixels() {
    let _held = hold();
    for (i, command) in ["object.flattenTransparency", "imageTrace.makeAndExpand", "object.createObjectMosaic"].into_iter().enumerate() {
        let (mut s, id, _, path) = opened_without_its_file(&format!("source-made-{i}"), (640, 320), [20, 70, 180 + i as u8], 100.0);
        add_source(&mut s, &path, "made/{side}");
        supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
        if i == 0 {
            s.edit("t", |d, _| {
                d.node_mut(id).unwrap().opacity = 0.5;
                Ok(())
            })
            .unwrap();
        }
        s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
        let params = [json!({}), json!({"params": {"mode": "color"}}), json!({"columns": 1, "rows": 1, "deleteRaster": true})];
        s.execute(command, &params[i]).unwrap();
        // What the document holds now, without the sources.
        let [r, _, b] = super::links::centre_colour(&s.doc().unwrap().doc);
        assert!(r > b, "{command} made it from the preview: {:?}", [r, b]);
    }
}

/// Embed takes a file whole, which a host's source doesn't bring: it says so rather than leave a link
/// the panel shows as found reported missing without a word.
#[test]
fn embedding_a_sourced_link_says_its_whole_file_is_not_here() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("embed-sourced", (640, 320), [31, 42, 53], 100.0);
    let gone = s.execute("links.embed", &json!({"ids": [id.0]})).unwrap();
    assert_eq!((&gone["missing"], &gone["warnings"]), (&json!([id.0]), &serde_json::Value::Null), "no source: missing alone");
    add_source(&mut s, &path, "pictures/embed-sourced.png?side={side}");
    let r = s.execute("links.embed", &json!({"ids": [id.0]})).unwrap();
    assert_eq!((&r["embedded"], &r["missing"]), (&json!([]), &json!([id.0])));
    let warnings = r["warnings"].as_array().expect("a warning");
    assert!(warnings.len() == 1 && warnings[0].as_str().unwrap().contains("embed-sourced.png"), "{warnings:?}");
    assert!(image(&s, id).link.is_some(), "still linked");
}

/// A link names its file by a relative path and by its path, and a host can give a source for each. One
/// whose fetch failed doesn't stand in the other's way, nor one without a sidecar in that of one with it.
#[test]
fn a_link_with_two_sources_is_served_by_either() {
    const RELATIVE: &str = "two/two-sources.png";
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("two-sources", (640, 320), [23, 34, 45], 100.0);
    s.edit("t", |d, _| {
        d.update_links(|l| l.relative = Some(RELATIVE.into()));
        Ok(())
    })
    .unwrap();
    assert_eq!(image(&s, id).link.unwrap().relative.as_deref(), Some(RELATIVE));
    add_source(&mut s, RELATIVE, "relative/{side}");
    assert!(supply(&mut s, RELATIVE, b"no picture").is_err());
    assert!(link_sources::is_failed(RELATIVE), "the relative path's source failed");

    let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"><Iptc4xmpExt:ImageRegion><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:RegionBoundary rdf:parseType="Resource"><Iptc4xmpExt:rbShape>rectangle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>relative</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>0.25</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>0.2</Iptc4xmpExt:rbY><Iptc4xmpExt:rbW>0.25</Iptc4xmpExt:rbW><Iptc4xmpExt:rbH>0.4</Iptc4xmpExt:rbH></Iptc4xmpExt:RegionBoundary><Iptc4xmpExt:rRole><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:Identifier><rdf:Bag><rdf:li>http://cv.iptc.org/newscodes/imageregionrole/mainSubjectArea</rdf:li></rdf:Bag></Iptc4xmpExt:Identifier></rdf:li></rdf:Bag></Iptc4xmpExt:rRole></rdf:li></rdf:Bag></Iptc4xmpExt:ImageRegion></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    s.execute("links.addSources", &json!({"sources": [{"path": path, "url": "whole/{side}", "sidecar": xmp}]})).unwrap();
    let link = image(&s, id).link.unwrap();
    assert!(link_sources::subject(&link, (640, 320)).is_some(), "the sidecar of the source that has one");
    assert_eq!(load(&mut s), json!({"loaded": 0, "loading": 1, "failed": 0, "overBudget": 0}), "asked for by its path");
    assert_eq!(asked(&s, &path).iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["whole/640"]);
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    assert!(near(centre_colour(&s.doc().unwrap().doc), SUPPLIED), "drawn");
    assert!(s.doc().unwrap().doc.picture(&key).is_some_and(|blob| !blob.is_proxy()));
}

/// The ink a plate has at a point is that of the file a host supplied, as the canvas shows its plates.
#[test]
fn a_plate_is_sampled_from_the_supplied_file() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("plate-sample", (640, 320), [250, 250, 250], 100.0);
    let at = s.doc().unwrap().doc.node(id).unwrap().geometric_bounds().unwrap().center();
    let black =
        |s: &mut Session| s.execute("color.samplePlate", &json!({"x": at.x, "y": at.y, "plate": "Black"})).unwrap()["percent"].as_f64().unwrap();
    let preview = black(&mut s);
    add_source(&mut s, &path, "plate/{side}");
    supply(&mut s, &path, &png(640, 320, [8, 8, 8])).unwrap();
    let supplied = black(&mut s);
    assert!(preview < 10.0 && supplied > 50.0, "{preview}% of the preview, {supplied}% of the file");
}

#[test]
fn a_bare_document_draws_supplied_pixels_without_changing_storage() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-bare", (640, 320), FILE, 100.0);
    let before = s.doc().unwrap().doc.clone();
    let saved = vectorcraft_format::save(&before, false);
    add_source(&mut s, &path, "bare/{side}");
    let pixels = png(320, 160, SUPPLIED);
    supply(&mut s, &path, &pixels).unwrap();
    let d = &s.doc().unwrap().doc;
    assert!(near(super::links::centre_colour(d), SUPPLIED));
    assert_eq!(d.image_blob(&image(&s, id)).unwrap().bytes.as_slice(), pixels);
    assert!(std::sync::Arc::ptr_eq(&before, d));
    assert!(d.images[&key].is_proxy());
    assert_eq!(vectorcraft_format::save(d, false), saved);
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 50, "sy": 50})).unwrap();
    link_sources::drop_kept(&path);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(near(super::links::centre_colour(&s.doc().unwrap().doc), FILE));
}

fn imported_tile(s: &mut Session, path: &str) {
    let id = placeholder_link(s, "stand-in", path);
    s.edit("Use the placeholder size", |d, _| {
        let NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("an image") };
        im.width = vectorcraft_doc::links::MISSING_SIDE;
        im.height = im.width;
        Ok(())
    })
    .unwrap();
    add_source(s, path, "missing/{side}");
}

#[test]
fn an_imported_stand_in_does_not_dictate_the_files_proportions() {
    let _held = hold();
    let mut s = session();
    let path = "unknown-size.png";
    imported_tile(&mut s, path);
    let pixels = png(640, 480, SUPPLIED);
    supply(&mut s, path, &pixels).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
    assert_eq!(link_sources::for_output(&s.doc().unwrap().doc).images["stand-in"].bytes.as_slice(), pixels);
}

#[test]
fn load_and_drawing_use_the_largest_answer_for_a_shared_picture() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-best", (640, 320), FILE, 100.0);
    let other = format!("{path}.other");
    s.edit("Link the same picture twice", |d, _| {
        let mut twin = d.node(id).unwrap().clone();
        twin.id = d.alloc_id();
        let NodeKind::Image(im) = &mut twin.kind else { panic!("image") };
        im.link = Some(vectorcraft_doc::LinkInfo::new(&other));
        d.insert(Some(d.layers[0].id), 0, twin)?;
        Ok(())
    })
    .unwrap();
    let mut paths = vec![];
    s.doc().unwrap().doc.visit_images(|_, im| paths.push(im.link.as_ref().unwrap().path.clone()));
    for (path, width) in paths.iter().zip([256, 640]) {
        add_source(&mut s, path, "shared-best/{side}");
        supply(&mut s, path, &png(width, width / 2, SUPPLIED)).unwrap();
    }
    assert_eq!(load(&mut s)["loaded"], 1);
    let view = link_sources::for_output(&s.doc().unwrap().doc);
    assert_eq!(view.images[&key].bytes.as_slice(), png(640, 320, SUPPLIED));
}

#[test]
fn a_tall_link_needs_its_long_side_even_when_the_width_rounds_to_one() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-strip", (2, 1024), FILE, 100.0);
    add_source(&mut s, &path, "strip/{side}");
    supply(&mut s, &path, &png(1, 512, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loading"], 1);
    let full = asked(&s, &path);
    assert!(full[0].height > 512);
    link_sources::supply_fetched(&mut s, &full[0], png(2, 1024, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

#[test]
fn a_portrait_answers_a_missing_tiles_size_in_its_own_proportions() {
    let _held = hold();
    let mut s = session();
    let path = "portrait-tile.png";
    imported_tile(&mut s, path);
    assert_eq!(load(&mut s)["loading"], 1);
    let req = asked(&s, path);
    let side = req[0].height;
    link_sources::supply_fetched(&mut s, &req[0], png(side / 2, side, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

/// The tile's own 64 pixels say nothing of the file's: it is asked for at the size it is placed,
/// and what the host sends for that is taken for the whole file.
#[test]
fn a_missing_tile_is_asked_for_at_the_size_it_is_placed() {
    let _held = hold();
    let mut s = session();
    let path = "placed-tile.png";
    imported_tile(&mut s, path);
    s.edit("Place it 480 pt wide", |d, _| {
        let id = d.layers[0].children().unwrap()[0].id;
        let NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("an image") };
        im.xf = craft_geom::Affine::scale(480.0 / 64.0);
        Ok(())
    })
    .unwrap();
    assert_eq!(load(&mut s)["loading"], 1);
    let req = asked(&s, path);
    // 480 pt at 300 ppi.
    assert!(req[0].width.max(req[0].height) >= 2000, "{req:?}");
    supply(&mut s, path, &png(300, 200, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loading"], 1, "given by hand, there may be more");
    // The host sends the file as it is when it has fewer: that is all there is.
    link_sources::supply_fetched(&mut s, &req[0], png(600, 400, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s), json!({"loaded": 1, "loading": 0, "failed": 0, "overBudget": 0}));
}

#[test]
fn a_missing_tile_in_a_symbol_under_an_effect_uses_the_largest_instance() {
    use vectorcraft_doc::{Effect, Node, Symbol};
    let _held = hold();
    let mut s = session();
    let path = "symbol-tile.png";
    imported_tile(&mut s, path);
    s.edit("Place the symbol twice", |d, _| {
        let layer = d.layers[0].id;
        let id = d.layers[0].children().unwrap()[0].id;
        let art = d.remove(id).unwrap();
        d.symbols.push(Symbol { name: "Photo".into(), art, dynamic: false });
        // The imported tile is 6.4 pt wide. Both instances have a live
        // transform, so a known-size picture would need its whole file.
        for scale in [1., 50.] {
            let mut n = Node::new(d.alloc_id(), NodeKind::SymbolInstance { symbol: "Photo".into(), xf: Affine::scale(scale) });
            n.appearance.effects.push(Effect { id: "distort.transform".into(), params: json!({"scaleH":110,"scaleV":110}), visible: true });
            d.insert(Some(layer), usize::MAX, n)?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(load(&mut s)["loading"], 1);
    let request = asked(&s, path);
    // Even before the effect, the larger instance spans 320 pt at 300 ppi.
    assert!(request[0].width >= 1333, "{request:?}");
}

#[test]
fn an_older_fetch_cannot_fail_a_larger_one_at_the_same_url() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("same-url", (1280, 640), FILE, 12.5);
    add_source(&mut s, &path, "original.png");
    load(&mut s);
    let first = asked(&s, &path);
    s.execute("select.set", &json!({"ids": [id.0]})).unwrap();
    s.execute("object.scale", &json!({"sx": 800, "sy": 800})).unwrap();
    load(&mut s);
    let next = asked(&s, &path);
    assert!(next[0].width > first[0].width);
    assert!(!link_sources::fetch_failed(&first[0]));
    assert!(!link_sources::awaits(&first[0]));
    assert!(link_sources::awaits(&next[0]));
    link_sources::supply_fetched(&mut s, &next[0], png(1280, 640, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

#[test]
fn a_replacement_only_needs_room_for_the_extra_bytes() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("replace-small", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "replace/{side}");
    let big = noisy(640, 320, 7198);
    let old = link_sources::budget();
    link_sources::set_budget(big.len() - 1);
    supply(&mut s, &path, &png(320, 160, SUPPLIED)).unwrap();
    assert!(supply(&mut s, &path, &big).is_err());
    let refused = load(&mut s);
    link_sources::set_budget(big.len());
    let retry = load(&mut s);
    let requests = asked(&s, &path);
    link_sources::set_budget(old);
    assert_eq!(refused["overBudget"], 1);
    assert_eq!(retry["loading"], 1, "{retry}");
    assert_eq!(requests.len(), 1);
}

#[test]
fn a_short_fetch_over_budget_stops_loading() {
    let _held = hold();
    let old = link_sources::budget();
    let bytes = png(32, 16, SUPPLIED);
    let mut states = vec![];
    for (path, fits) in [("refused-tile.png", false), ("evicted-tile.png", true)] {
        let mut s = session();
        imported_tile(&mut s, path);
        link_sources::set_budget(old);
        assert_eq!(load(&mut s)["loading"], 1);
        let req = asked(&s, path);
        if !fits {
            link_sources::set_budget(0);
        }
        let result = link_sources::supply_fetched(&mut s, &req[0], bytes.clone());
        assert_eq!(result.is_ok(), fits);
        // Both refusal on arrival and later eviction should remember what this fetch brought.
        link_sources::set_budget(0);
        states.push(load(&mut s));
    }
    link_sources::set_budget(old);
    for state in states {
        assert_eq!(state, json!({"loaded": 0, "loading": 0, "failed": 1, "overBudget": 1}));
    }
}

#[test]
fn a_link_stored_only_in_a_brush_loads_and_shows_its_source() {
    let _held = hold();
    let dir = Folder::new("source-brush");
    let pic = dir.file("brush.png");
    write(&pic, &png(640, 320, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let im = image(&s, id);
    let path = &im.link.as_ref().unwrap().path;
    s.execute("brush.new", &json!({"type": "scatter", "name": "Print", "ids": [id.0]})).unwrap();
    s.execute("edit.clear", &json!({"ids": [id.0]})).unwrap();
    let saved = vectorcraft_format::save(&s.doc().unwrap().doc, false);
    std::fs::remove_file(&pic).unwrap();
    let mut s = session();
    s.execute("document.open", &json!({"name": "brush.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let doc = s.doc().unwrap().doc.clone();
    assert!(doc.stored_picture(&im.key).unwrap().is_proxy());
    add_source(&mut s, path, "brush/{side}");
    assert_eq!(load(&mut s)["loading"], 1);
    let req = asked(&s, path);
    let bytes = png(640, 320, SUPPLIED);
    let (count, _) = link_sources::supply_fetched(&mut s, &req[0], bytes.clone()).unwrap();
    assert_eq!(count, 1);
    assert_eq!(load(&mut s)["loaded"], 1);
    assert_eq!(doc.image_blob(&im).unwrap().bytes.as_slice(), bytes);
    assert_eq!(link_sources::shown(&doc).images[&im.key].bytes.as_slice(), bytes);
}

#[test]
fn exporting_with_include_linked_keeps_a_host_rendition_out_of_the_editing_attachment() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-export-include", (1280, 640), FILE, 100.0);
    add_source(&mut s, &path, "export/{side}");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    let exported = s.execute("document.export", &json!({"format": "ai", "includeLinked": true})).unwrap();
    let mut t = session();
    t.execute("document.open", &json!({"name":"picture.ai","dataBase64":exported["dataBase64"]})).unwrap();
    let opened = &t.doc().unwrap().doc;
    assert!(opened.stored_picture(&image(&t, id).key).unwrap().is_proxy());
}

#[test]
fn returning_to_a_url_does_not_revive_its_canceled_fetch() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-returned", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "original/{side}");
    load(&mut s);
    let old = asked(&s, &path);
    add_source(&mut s, &path, "elsewhere/{side}");
    assert!(!link_sources::awaits(&old[0]));
    add_source(&mut s, &path, "original/{side}");
    load(&mut s);
    let retry = asked(&s, &path);
    assert_eq!(old[0].url, retry[0].url);
    assert!(!link_sources::fetch_failed(&old[0]), "the browser aborted the old request");
    assert!(link_sources::awaits(&retry[0]));
    link_sources::supply_fetched(&mut s, &retry[0], png(640, 320, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

/// Looking a picture up reads the stored brushes only when one of them shows it.
#[test]
fn a_lookup_leaves_brushes_that_show_other_pictures_alone() {
    let dir = Folder::new("source-other-brush");
    let pic = dir.file("brush.png");
    write(&pic, &png(640, 320, FILE));
    let mut s = session();
    let id = place(&mut s, &pic);
    let key = image(&s, id).key;
    s.execute("brush.new", &json!({"type": "scatter", "name": "Print", "ids": [id.0]})).unwrap();
    let file = s.doc().unwrap().doc.clone();
    let saved = vectorcraft_format::save(&file, false);
    std::fs::remove_file(&pic).unwrap();
    let mut s = session();
    s.execute("document.open", &json!({"name": "brush.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    let preview = &s.doc().unwrap().doc;
    let mounts = |d: &vectorcraft_doc::Document, key| !link_sources::with_brushes_showing(d, key).mounted_art.is_empty();
    assert!(mounts(preview, Some(&key)) && mounts(preview, None));
    assert!(!mounts(preview, Some("another")));
    assert!(!mounts(&file, None), "the file itself is there");
}

#[test]
fn an_idle_source_rejects_pixels_from_its_previous_url_assignment() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-returns-idle", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "original/{side}");
    load(&mut s);
    let old = asked(&s, &path);
    add_source(&mut s, &path, "elsewhere/{side}");
    add_source(&mut s, &path, "original/{side}");
    // The browser finished the first fetch before it saw the cancellation.
    let reply = link_sources::supply_fetched(&mut s, &old[0], png(640, 320, SUPPLIED));
    assert!(reply.is_err(), "{reply:?}");
    assert_eq!(load(&mut s)["loading"], 1);
}

#[test]
fn polling_load_sources_reserves_room_for_retries_in_flight() {
    let _held = hold();
    let mut s = session();
    let file = noisy(640, 640, 507);
    let old = link_sources::budget();
    link_sources::set_budget(file.len() - 1);
    for path in ["retry-a.png", "retry-b.png"] {
        placeholder_link(&mut s, path, path);
        add_source(&mut s, path, "retry/{side}");
        assert!(link_sources::supply(&mut s, path, file.clone()).is_err());
    }
    link_sources::set_budget(file.len());
    let first = load(&mut s);
    let requests = link_sources::requests(&s);
    let second = load(&mut s);
    let extra = link_sources::requests(&s);
    link_sources::set_budget(old);
    assert_eq!(first["overBudget"], 1);
    assert_eq!(requests.len(), 1);
    assert_eq!(second, first);
    assert!(extra.is_empty(), "{extra:?}");
}

#[test]
fn reading_previews_does_not_rescan_the_source_catalog() {
    let _held = hold();
    let (mut s, _, key, path) = opened_without_its_file("source-catalog", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "catalog/{side}");
    let doc = &s.doc().unwrap().doc;
    assert!(doc.picture(&key).is_some());
    link_sources::CATALOG_SCANS.set(0);
    for _ in 0..3 {
        assert!(doc.picture(&key).is_some());
        let _ = doc.drawing_snapshot();
        let _ = link_sources::shown(doc);
    }
    assert_eq!(link_sources::CATALOG_SCANS.get(), 0);
}

#[test]
fn drawing_a_failed_link_skips_measurement_until_a_source_is_given_again() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-measure", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "again/{side}");
    load(&mut s);
    let request = asked(&s, &path);
    assert!(link_sources::fetch_failed(&request[0]));
    centre_colour(&s.doc().unwrap().doc);
    link_sources::MEASURES.set(0);
    assert!(asked(&s, &path).is_empty());
    assert_eq!(link_sources::MEASURES.get(), 0);
    add_source(&mut s, &path, "again/{side}");
    assert_eq!(asked(&s, &path).len(), 1);
}

#[test]
fn a_picture_in_two_documents_loads_from_each_documents_own_path() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("source-two-docs", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "first/{side}");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();

    // A second package has its own copy of the same file.
    let other = format!("{path}.second.png");
    let mut doc = (*s.doc().unwrap().doc).clone();
    doc.update_links(|l| *l = vectorcraft_doc::LinkInfo::new(&other));
    let saved = vectorcraft_format::save(&doc, false);
    s.execute("document.open", &json!({"name":"second.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&saved)})).unwrap();
    assert_eq!(image(&s, id).key, key);
    add_source(&mut s, &other, "second/{side}");
    assert!(near(centre_colour(&s.doc().unwrap().doc), FILE));
    let requests = asked(&s, &other);
    assert_eq!(requests.len(), 1, "the first document's supply cannot draw this one");
    link_sources::supply_fetched(&mut s, &requests[0], png(640, 320, SUPPLIED)).unwrap();
    assert!(near(centre_colour(&s.doc().unwrap().doc), SUPPLIED));
}

#[test]
fn reducing_the_output_resolution_can_bring_a_fetch_within_budget() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("source-budget-smaller", (640, 320), FILE, 100.0);
    add_source(&mut s, &path, "sizes/{side}");
    let big = noisy(640, 320, 187);
    let old = link_sources::budget();
    link_sources::set_budget(big.len() / 2);
    load(&mut s);
    let first = asked(&s, &path);
    assert_eq!(first[0].width, 640);
    assert!(link_sources::supply_fetched(&mut s, &first[0], big).is_err());
    assert_eq!(load(&mut s)["overBudget"], 1);
    s.execute("links.addSources", &json!({"sources":[{"path":path,"url":"sizes/{side}"}],"resolution":36})).unwrap();
    let state = load(&mut s);
    let smaller = asked(&s, &path);
    if let Some(r) = smaller.first() {
        link_sources::supply_fetched(&mut s, r, noisy(r.width, r.height, 188)).unwrap();
    }
    link_sources::set_budget(old);
    assert_eq!(state["loading"], 1, "{state}");
    assert!(smaller[0].width < first[0].width);
    assert_eq!(load(&mut s)["loaded"], 1);
}

#[test]
fn a_missing_tile_is_fetched_on_the_first_draw_past_its_own_pixels() {
    let _held = hold();
    let mut s = session();
    let path = "first-tile.png";
    imported_tile(&mut s, path);
    s.edit("Place the tile 128 points wide", |d, _| {
        let id = d.layers[0].children().unwrap()[0].id;
        let NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("an image") };
        im.xf = craft_geom::Affine::scale(2.0);
        Ok(())
    })
    .unwrap();
    drawn_at(&s.doc().unwrap().doc, (64.0, 64.0));
    assert_eq!(asked(&s, path).len(), 1);
}

#[test]
fn drawing_a_preview_stretched_along_its_short_side_asks_for_the_file() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("source-stretch", (640, 160), [62, 109, 38], 100.0);
    add_source(&mut s, &path, "stretch/{side}");
    s.execute("select.set", &json!({"ids":[id.0]})).unwrap();
    // The 256 by 64 preview fits across 160 pixels, but not down 160.
    s.execute("object.scale", &json!({"sx":25, "sy":100})).unwrap();
    assert!(near(centre_colour(&s.doc().unwrap().doc), [62, 109, 38]));
    assert_eq!(asked(&s, &path).len(), 1);
}

#[test]
fn adding_an_alias_does_not_repeat_an_outstanding_fetch() {
    let _held = hold();
    let mut s = session();
    let path = "z-pending.png";
    let alias = "a-pending.png";
    placeholder_link(&mut s, path, path);
    s.edit("Give the link a relative path", |d, _| {
        d.update_links(|l| l.relative = Some(alias.into()));
        Ok(())
    })
    .unwrap();
    add_source(&mut s, path, "first/{side}");
    load(&mut s);
    let first = asked(&s, path);
    add_source(&mut s, alias, "second/{side}");
    assert_eq!(load(&mut s)["loading"], 1);
    drawn_at(&s.doc().unwrap().doc, (120.0, 120.0));
    assert!(asked(&s, alias).is_empty());
    assert!(link_sources::fetch_failed(&first[0]));
    assert_eq!(load(&mut s)["loading"], 1);
    assert_eq!(asked(&s, alias).len(), 1);
}

#[test]
fn a_smaller_encoding_can_serve_a_link_whose_first_source_exceeded_the_budget() {
    let _held = hold();
    let mut s = session();
    let path = "a-heavy.png";
    let alias = "b-light.jpg";
    placeholder_link(&mut s, path, path);
    s.edit("Give the link another source", |d, _| {
        d.update_links(|l| l.relative = Some(alias.into()));
        Ok(())
    })
    .unwrap();
    add_source(&mut s, path, "original.png");
    add_source(&mut s, alias, "small/{side}");
    let old = link_sources::budget();
    let big = noisy(640, 640, 791);
    link_sources::set_budget(big.len() / 2);
    load(&mut s);
    let first = asked(&s, path);
    assert!(link_sources::supply_fetched(&mut s, &first[0], big).is_err());
    let state = load(&mut s);
    let next = asked(&s, alias);
    link_sources::set_budget(old);
    assert_eq!(state["loading"], 1, "{state}");
    assert_eq!(next.len(), 1);
    link_sources::supply_fetched(&mut s, &next[0], png(640, 640, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

#[test]
fn drawing_a_link_whose_original_is_in_the_document_needs_no_fetch() {
    let _held = hold();
    let dir = Folder::new("source-local");
    let path = dir.file("original.png");
    write(&path, &png(640, 320, FILE));
    let mut s = session();
    let id = place(&mut s, &path);
    let path = image(&s, id).link.unwrap().path;
    add_source(&mut s, &path, "original/{side}");
    let doc = &s.doc().unwrap().doc;
    assert!(!doc.stored_picture(&image(&s, id).key).unwrap().is_proxy());
    vectorcraft_render::Renderer::new().render_region(doc, craft_geom::Rect::new(10.0, 10.0, 11.0, 11.0), 4.0, true);
    assert!(asked(&s, &path).is_empty());
}

#[test]
fn a_tile_and_a_known_placement_can_share_the_whole_file() {
    let _held = hold();
    let mut s = session();
    let path = "same-tile.png";
    imported_tile(&mut s, path);
    s.edit("Enlarge the imported picture", |d, _| {
        let id = d.layers[0].children().unwrap()[0].id;
        let NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("an image") };
        im.xf = craft_geom::Affine::scale(4.0);
        Ok(())
    })
    .unwrap();
    placeholder_link(&mut s, "known", path);
    assert_eq!(load(&mut s)["loading"], 2);
    let req = asked(&s, path);
    assert_eq!(req.len(), 1);
    assert!(req[0].width > 640);
    link_sources::supply_fetched(&mut s, &req[0], png(640, 640, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 2);
}

#[test]
fn a_tile_answer_cannot_replace_a_later_documents_finer_preview() {
    let _held = hold();
    let mut s = session();
    let path = "tile-then-file.png";
    imported_tile(&mut s, path);
    load(&mut s);
    let r = asked(&s, path);
    link_sources::supply_fetched(&mut s, &r[0], png(48, 48, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
    s.execute("file.new", &json!({"width":400, "height":300})).unwrap();
    placeholder_link(&mut s, "known", path);
    assert!(s.doc().unwrap().doc.picture("known").unwrap().is_proxy());
    assert_eq!(load(&mut s)["loading"], 1);
    let next = asked(&s, path);
    link_sources::supply_fetched(&mut s, &next[0], png(640, 640, SUPPLIED)).unwrap();
    assert_eq!(load(&mut s)["loaded"], 1);
}

#[test]
fn polling_ends_when_each_file_has_a_small_and_a_large_placement_under_different_keys() {
    let _held = hold();
    let mut s = session();
    for path in ["a.png", "b.png"] {
        placeholder_link(&mut s, &format!("{path}-small"), path);
        let large = placeholder_link(&mut s, &format!("{path}-wide"), path);
        s.edit("Enlarge the other placement", |d, _| {
            let NodeKind::Image(im) = &mut d.node_mut(large).unwrap().kind else { panic!("image") };
            im.xf = craft_geom::Affine::IDENTITY;
            Ok(())
        })
        .unwrap();
        add_source(&mut s, path, "sized/{side}");
    }
    let old = link_sources::budget();
    link_sources::set_budget(png(640, 640, SUPPLIED).len());
    let mut fetched = vec![];
    for _ in 0..8 {
        if load(&mut s)["loading"] == 0 {
            break;
        }
        for r in link_sources::requests(&s) {
            fetched.push((r.path.clone(), r.width));
            link_sources::supply_fetched(&mut s, &r, png(r.width, r.height, SUPPLIED)).unwrap();
        }
    }
    let state = load(&mut s);
    link_sources::set_budget(old);
    assert_eq!(state["loading"], 0, "{fetched:?}");
    assert_eq!(fetched.len(), 2, "{fetched:?}");
}

#[test]
fn drawing_while_loading_does_not_revive_larger_evicted_files_from_another_tab() {
    let _held = hold();
    let mut s = session();
    let mut ids = vec![];
    for path in ["first-tab.png", "second-tab.png"] {
        ids.push(placeholder_link(&mut s, path, path));
        add_source(&mut s, path, "photos/{side}");
    }
    let small = (*s.doc().unwrap().doc).clone();
    s.edit("Use larger pictures in the other tab", |d, _| {
        for id in ids {
            let NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("image") };
            im.xf = craft_geom::Affine::IDENTITY;
        }
        Ok(())
    })
    .unwrap();
    s.add_document(small, None);
    let old = link_sources::budget();
    link_sources::set_budget(png(640, 640, SUPPLIED).len());
    let mut fetched = vec![];
    for _ in 0..8 {
        let doc = &s.doc().unwrap().doc;
        vectorcraft_render::Renderer::new().render_region(doc, craft_geom::Rect::new(100.0, 100.0, 101.0, 101.0), 8.0, true);
        load(&mut s);
        for r in link_sources::requests(&s) {
            fetched.push((r.path.clone(), r.width));
            link_sources::supply_fetched(&mut s, &r, png(r.width, r.height, SUPPLIED)).unwrap();
        }
    }
    let state = load(&mut s);
    link_sources::set_budget(old);
    assert_eq!(state["loaded"], 2, "{fetched:?}");
    assert!(fetched.len() <= 4, "{fetched:?}");
}

#[test]
fn polling_ends_when_two_paths_share_a_large_picture_but_have_their_own_smaller_placements() {
    let _held = hold();
    let mut s = session();
    let (a, b) = ("images/photo.png", "photo.png");
    for path in [a, b] {
        placeholder_link(&mut s, path, path);
        add_source(&mut s, path, &format!("{path}?size={{side}}"));
    }
    let large = placeholder_link(&mut s, "shared", a);
    s.edit("The poster can use either path", |d, _| {
        let NodeKind::Image(im) = &mut d.node_mut(large).unwrap().kind else { panic!("image") };
        im.link.as_mut().unwrap().relative = Some(b.into());
        im.xf = craft_geom::Affine::IDENTITY;
        Ok(())
    })
    .unwrap();
    let old = link_sources::budget();
    link_sources::set_budget(png(640, 640, SUPPLIED).len() + png(320, 320, SUPPLIED).len() / 2);
    let mut fetched = vec![];
    for _ in 0..8 {
        if load(&mut s)["loading"] == 0 {
            break;
        }
        for r in link_sources::requests(&s) {
            fetched.push((r.path.clone(), r.width));
            link_sources::supply_fetched(&mut s, &r, png(r.width, r.height, SUPPLIED)).unwrap();
        }
    }
    let state = load(&mut s);
    link_sources::set_budget(old);
    assert_eq!(state["loading"], 0, "{fetched:?}");
    assert_eq!(state["overBudget"], 1, "{state}");
}

#[test]
fn a_smaller_placement_can_load_when_the_larger_size_of_the_same_path_is_over_budget() {
    let _held = hold();
    let mut s = session();
    let path = "poster.png";
    placeholder_link(&mut s, "thumbnail", path);
    let large = placeholder_link(&mut s, "poster", path);
    s.edit("Enlarge the poster", |d, _| {
        let NodeKind::Image(im) = &mut d.node_mut(large).unwrap().kind else { panic!("image") };
        im.xf = craft_geom::Affine::IDENTITY;
        Ok(())
    })
    .unwrap();
    add_source(&mut s, path, "poster/{side}");
    let old = link_sources::budget();
    link_sources::set_budget(png(320, 320, SUPPLIED).len());
    let mut fetched = vec![];
    for _ in 0..4 {
        if load(&mut s)["loading"] == 0 {
            break;
        }
        for r in asked(&s, path) {
            fetched.push(r.width);
            let result = link_sources::supply_fetched(&mut s, &r, png(r.width, r.height, SUPPLIED));
            assert_eq!(result.is_ok(), r.width < 640);
        }
    }
    let state = load(&mut s);
    link_sources::set_budget(old);
    assert_eq!(state, json!({"loaded":1,"loading":0,"failed":1,"overBudget":1}), "{fetched:?}");
    assert_eq!(fetched.len(), 2, "{fetched:?}");
}

mod jobs;

#[test]
fn seeded_tabs_share_pixels_but_never_save_them() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("shared-tabs", (320, 160), FILE, 100.);
    assert!(s.close_document(0));
    let save = |s: &Session| vectorcraft_format::save(&s.doc().unwrap().doc, false);
    let original = save(&s);
    let open = json!({"name":"other.vectorcraft","dataBase64":vectorcraft_format::base64_encode(&original)});
    let dir = Folder::new("replacement");
    let replacement = dir.file("other.png");
    let local = [40, 50, 60];
    write(&replacement, &png(320, 160, local));
    super::links::settle(&replacement);
    let relink = json!({"ids":[id.0],"path":replacement});
    s.execute("document.open", &open).unwrap();
    s.execute("links.relink", &relink).unwrap();
    let replaced = save(&s);
    let colors = [SUPPLIED, [20, 40, 230], [170, 30, 50]];
    let sizes = [(320, 160), (320, 160), (256, 128)];
    let files = [0, 1, 2].map(|i| std::sync::Arc::new(png(sizes[i].0, sizes[i].1, colors[i])));
    for seed in 0..32 {
        add_source(&mut s, &path, &format!("photo-{seed}"));
        let mut rng = vectorcraft_color::recolor::Rng::new(seed);
        let (mut kept, mut pending, mut failed, mut dropped) = (None, false, false, false);
        // The first tab always names the missing file. The second has
        // just one possible edit, relinking it to a local file.
        let (mut linked, mut redo) = (true, false);
        for step in 0..24 {
            let op = rng.next_u64() as usize % 12;
            match op {
                _ if step == 0 || op == 7 => {
                    assert!(s.close_document(1));
                    s.execute("document.open", &open).unwrap();
                    (linked, redo) = (true, false);
                }
                0 | 1 => {
                    supply(&mut s, &path, &files[op]).unwrap();
                    (kept, pending, failed) = (Some(op), false, false);
                }
                11 => {
                    let smaller = supply(&mut s, &path, &files[2]);
                    if kept.is_some_and(|i| i != 2) {
                        assert!(smaller.is_err());
                    } else {
                        smaller.unwrap();
                        kept = Some(2);
                        failed = false;
                    }
                }
                2 => {
                    assert!(supply(&mut s, &path, b"invalid").is_err());
                    (pending, failed) = (false, true);
                }
                3 => {
                    let budget = link_sources::budget();
                    link_sources::set_budget(0);
                    link_sources::set_budget(budget);
                    dropped |= kept.take().is_some_and(|i| i != 2);
                }
                4 if linked => {
                    s.execute("links.relink", &relink).unwrap();
                    (linked, redo) = (false, false);
                }
                5 if !linked => {
                    s.execute("edit.undo", &json!({})).unwrap();
                    (linked, redo) = (true, true);
                }
                6 if redo => {
                    s.execute("edit.redo", &json!({})).unwrap();
                    (linked, redo) = (false, false);
                }
                8 => {
                    load(&mut s);
                }
                9 => {
                    add_source(&mut s, &path, &format!("photo-{seed}"));
                    failed = false;
                }
                _ => {}
            }
            let color = kept.map_or(FILE, |i| colors[i]);
            let active = if linked { color } else { local };
            assert_eq!(s.documents().len(), 2);
            for (tab, rgb) in s.documents().iter().zip([color, active]) {
                assert!(near(drawn_at(&tab.doc, (200., 150.))[..3].try_into().unwrap(), rgb), "{seed}/{step}");
            }
            let ask = kept.is_none_or(|i| i == 2) && !failed && !pending && (!dropped || (op == 8 && linked && step != 0));
            let requests = asked(&s, &path);
            assert_eq!(requests.len(), usize::from(ask), "{seed}/{step} op {op}");
            if let Some(r) = requests.first() {
                assert_eq!((r.width, r.height), (320, 160));
            }
            pending |= ask;
            assert_eq!(link_sources::kept(&path), kept.map(|i| (sizes[i], files[i].clone())));
            let saved = save(&s);
            let baseline = if linked { &original } else { &replaced };
            assert!(&saved == baseline, "{seed}/{step}");
            if op == 10 {
                let out = s.execute("document.export", &json!({"format":"png","scale":0.25})).unwrap();
                let bytes = vectorcraft_format::base64_decode(out["dataBase64"].as_str().unwrap()).unwrap();
                let image = craft_image_codecs::decode(&bytes).unwrap();
                let (w, h) = image.dimensions();
                let pixels = image.into_data();
                let at = (h / 2 * w + w / 2) as usize * (pixels.len() / (w * h) as usize);
                assert!(near(pixels[at..at + 3].try_into().unwrap(), active), "{seed}/{step}");
            }
        }
    }
}

#[test]
fn a_placed_document_uses_its_own_pictures_even_in_a_symbol() {
    let _held = hold();
    let (mut s, id, _, path) = opened_without_its_file("placed-symbol-link", (640, 320), FILE, 100.);
    s.execute("symbol.new", &json!({"name":"Photo","ids":[id]})).unwrap();
    let dir = Folder::new("placed-symbol");
    let child = dir.file("child.vectorcraft");
    write(&child, &vectorcraft_format::save(&s.doc().unwrap().doc, false));
    add_source(&mut s, &path, "photo");
    s.execute("file.new", &json!({"width":400,"height":300})).unwrap();
    let placed = place(&mut s, &child);
    let color = |s: &Session| {
        let doc = &s.doc().unwrap().doc;
        let vectorcraft_doc::NodeKind::PlacedDocument(p) = &doc.node(placed).unwrap().kind else { panic!("expected a placed file") };
        let blob = doc.stored_picture(&p.key).unwrap();
        let read = vectorcraft_doc::placed_document::read(p, &blob.bytes).unwrap();
        let img = vectorcraft_render::placed_document::render_inside(
            &mut vectorcraft_render::Renderer::new(),
            &read.doc,
            &read.art,
            400,
            300,
            craft_geom::Affine::IDENTITY,
        )
        .unwrap();
        let [r, g, b, _] = img.pixel(200, 150);
        [r, g, b]
    };
    let before = color(&s);
    assert!(near(before, FILE), "{before:?}");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    let after = color(&s);
    let mounted = s.doc().unwrap().doc.with_placed_art();
    mounted.visit_images(|_, im| {
        assert!(mounted.picture(&im.key).unwrap().is_proxy(), "mounted {}", im.key);
    });
    assert_eq!(before, after);
    let out = s.execute("document.export", &json!({"format":"png","scale":0.25})).unwrap();
    let bytes = vectorcraft_format::base64_decode(out["dataBase64"].as_str().unwrap()).unwrap();
    let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
    let exported = img.get_pixel(img.width() / 2, img.height() / 2).0;
    assert!(near(exported, FILE), "{exported:?}");
}

#[test]
fn a_print_preview_keeps_its_picture_until_a_new_preview_is_prepared() {
    use cmd::print::{PreviewArtCache, preview_with_art};
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("print-snapshot", (640, 320), FILE, 100.);
    add_source(&mut s, &path, "print");
    let mut cache = PreviewArtCache::default();
    let preview = |s: &Session, cache: &mut PreviewArtCache| preview_with_art(s, &json!({}), cache).unwrap().1;
    let first = preview(&s, &mut cache);
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    assert!(cache.sources_changed());
    let second = preview(&s, &mut cache);
    assert!(!cache.sources_changed());
    supply(&mut s, &path, &png(640, 320, FILE)).unwrap();
    let last = preview(&s, &mut cache);
    let colors = [first, second, last].map(|art| centre_colour(&art));
    assert!(near(colors[0], FILE) && near(colors[1], SUPPLIED) && near(colors[2], FILE), "{colors:?}");
}

#[test]
fn pictures_arriving_for_another_document_do_not_interrupt_print_confirmation() {
    use cmd::print::{PreviewArtCache, preview_with_art};
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("print-one", (640, 320), FILE, 100.);
    let (mut other, _, _, elsewhere) = opened_without_its_file("print-elsewhere", (640, 320), FILE, 100.);
    add_source(&mut s, &path, "one");
    add_source(&mut other, &elsewhere, "other");
    let mut cache = PreviewArtCache::default();
    for color in [FILE, SUPPLIED] {
        let first = preview_with_art(&s, &json!({}), &mut cache).unwrap().1;
        supply(&mut other, &elsewhere, &png(640, 320, color)).unwrap();
        assert!(!cache.invalidate_changed_links(s.active()), "the Print button should still accept this sheet");
        let again = preview_with_art(&s, &json!({}), &mut cache).unwrap().1;
        assert!(std::sync::Arc::ptr_eq(&first, &again));
        supply(&mut s, &path, &png(640, 320, color)).unwrap();
        assert!(cache.invalidate_changed_links(s.active()), "the printed picture changed");
    }
}

#[test]
fn saving_in_another_folder_draws_the_picture_supplied_for_the_original_relative_path() {
    use cmd::fileio::{SaveMode, save_job, save_plan};
    let _held = hold();
    let (mut s, _, _, _) = opened_without_its_file("save-rebased", (640, 320), FILE, 100.);
    let relative = "photos/print.png";
    s.edit("Relative link", |d, _| {
        d.update_images(|_| true, |im| im.link.as_mut().unwrap().relative = Some(relative.into()));
        Ok(())
    })
    .unwrap();
    add_source(&mut s, relative, "photo");
    let dir = Folder::new("save-elsewhere");
    let write_copy = |s: &mut Session, ext: &str| {
        let path = dir.file(&format!("copy.{ext}"));
        let mut options = json!({"path":path,"format":ext});
        if ext == "eps" {
            options["previewFormat"] = json!("none");
            options["thumbnails"] = json!(false);
        }
        let plan = save_plan(s, SaveMode::Copy, &options).unwrap();
        let job = save_job(s, plan).unwrap();
        let mut size = 0;
        job.write(|_, data| {
            size += data.len();
            Ok(())
        })
        .unwrap();
        size
    };
    let preview = ["eps", "ai"].map(|ext| write_copy(&mut s, ext));
    supply(&mut s, relative, &noise_png(640, 320, 15)).unwrap();
    let full = ["eps", "ai"].map(|ext| write_copy(&mut s, ext));
    // test-lint: allow all-unguarded full holds the sizes of the 2 files above
    assert!(full.iter().zip(preview).all(|(a, b)| *a > 2 * b), "EPS and AI: {full:?} versus {preview:?}");
}

#[test]
fn native_thumbnails_and_pdf_pages_keep_the_saved_pictures() {
    let _held = hold();
    let (mut s, _, _, path) = opened_without_its_file("native-extras", (640, 320), FILE, 100.);
    add_source(&mut s, &path, "photo");
    // A PDF with undated art falls back to the time of writing.
    let mut doc = (*s.doc().unwrap().doc).clone();
    doc.metadata.created = Some(1_700_000_000);
    let save = || {
        let files = cmd::fileio::encode_all(&doc, "vectorcraft", &json!({})).unwrap().files;
        let file = &files[0].1;
        (vectorcraft_format::preview(file).unwrap(), vectorcraft_format::pdf_content(file).unwrap())
    };
    let before = save();
    supply(&mut s, &path, &noise_png(640, 320, 25)).unwrap();
    let after = save();
    assert_eq!((before.0 == after.0, before.1 == after.1), (true, true), "PNG, PDF");
}

#[test]
fn svg_preserve_editing_draws_the_supply_and_reopens_the_stored_link() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("svg-preserve", (1280, 640), FILE, 100.);
    let stored = s.doc().unwrap().doc.stored_picture(&key).unwrap().bytes.clone();
    let file = png(640, 320, SUPPLIED);
    add_source(&mut s, &path, "first");
    supply(&mut s, &path, &file).unwrap();
    let out = s.execute("document.export", &json!({"format":"svg", "preserveEditing":true})).unwrap();
    let bytes = vectorcraft_format::base64_decode(out["dataBase64"].as_str().unwrap()).unwrap();
    let svg = String::from_utf8(bytes).unwrap();
    assert!(svg.contains(&format!("data:image/png;base64,{}", vectorcraft_format::base64_encode(&file))));

    add_source(&mut s, &path, "next");
    let mut opened = session();
    opened.execute("document.open", &json!({"name":"picture.svg", "dataBase64":out["dataBase64"]})).unwrap();
    let im = image(&opened, id);
    assert_eq!(im.key, key);
    assert_eq!((im.width, im.height), (1280, 640));
    assert_eq!(im.link.unwrap().path, path);
    let saved = opened.doc().unwrap().doc.stored_picture(&key).unwrap();
    assert!(saved.is_proxy() && saved.bytes == stored);
}

/// Two paths name one picture. Only the unselected placement has a source.
fn shared_picture(name: &str) -> (Session, NodeId) {
    let (mut s, id, _, path) = opened_without_its_file(name, (640, 320), FILE, 100.);
    let mut twin = s.doc().unwrap().doc.node(id).unwrap().clone();
    let NodeKind::Image(im) = &mut twin.kind else { panic!("expected an image") };
    im.link = Some(vectorcraft_doc::LinkInfo::new("other.png"));
    let mut selected = id;
    s.edit("Place another copy", |d, _| {
        selected = d.alloc_id();
        twin.id = selected;
        d.insert(Some(d.layers[0].id), 0, twin)?;
        Ok(())
    })
    .unwrap();
    add_source(&mut s, &path, "photo");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    s.execute("select.set", &json!({"ids":[selected]})).unwrap();
    (s, id)
}

#[test]
fn save_for_web_previews_the_same_picture_even_when_a_template_supplies_it() {
    let _held = hold();
    let (mut s, id) = shared_picture("web-template");
    // A layer effect reads its children, so the template is emptied before rendering.
    let layer = s.doc().unwrap().doc.layers[0].id;
    let guide = s.execute("layer.collectInNew", &json!({"ids":[id]})).unwrap();
    s.execute("layer.setProps", &json!({"id":guide["id"], "template":true})).unwrap();
    s.execute("effect.apply", &json!({"ids":[layer], "effect":"distort.transform", "params":{"moveH":5}})).unwrap();
    let saved = s.execute("document.exportForWeb", &json!({"format":"png24"})).unwrap();
    let preview = s.execute("document.exportForWeb.preview", &json!({"format":"png24", "image":true})).unwrap();
    for (name, part) in [("file", &saved["files"][0]), ("preview", &preview)] {
        let png = vectorcraft_format::base64_decode(part["dataBase64"].as_str().unwrap()).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgb8();
        let color = img.get_pixel(img.width() / 2, img.height() / 2).0;
        assert!(near(color, SUPPLIED), "{name} {color:?}");
    }
}

#[test]
fn css_pictures_take_their_pixels_before_cropping_to_one_object() {
    let _held = hold();
    let (mut s, _) = shared_picture("css-crop");
    let out = s.execute("css.export", &json!({"rasterize":true})).unwrap();
    let png = vectorcraft_format::base64_decode(out["images"][0]["dataBase64"].as_str().unwrap()).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgb8();
    let color = img.get_pixel(img.width() / 2, img.height() / 2).0;
    assert!(near(color, SUPPLIED), "{color:?}");
}

#[test]
fn the_public_encoder_takes_its_pixels_before_cropping_to_one_artboard() {
    let _held = hold();
    let (s, id) = shared_picture("ai-crop");
    let mut doc = (*s.doc().unwrap().doc).clone();
    let NodeKind::Image(im) = &mut doc.node_mut(id).unwrap().kind else { panic!("expected an image") };
    im.xf = craft_geom::Affine::translate((2000., 0.)) * im.xf;
    let out = cmd::fileio::encode_all(&doc, "ai", &json!({"aiVersion":"7"})).unwrap();
    let ai = String::from_utf8_lossy(&out.files[0].1);
    let rgb = SUPPLIED.map(|v| format!("{v:02X}")).concat();
    assert!(ai.contains(&format!(" XI\n%{rgb}")), "{:?}", out.notes());
}

#[test]
fn exporting_a_selection_keeps_the_picture_shown_through_another_link() {
    let _held = hold();
    let (mut s, _) = shared_picture("selection-source");
    let exported = ["document.exportSelection", "document.export"].map(|cmd| {
        let out = s.execute(cmd, &json!({"format":"png","selectedOnly":true})).unwrap();
        let bytes = vectorcraft_format::base64_decode(out["dataBase64"].as_str().unwrap()).unwrap();
        let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
        img.get_pixel(img.width() / 2, img.height() / 2).0
    });
    assert!(exported.iter().all(|color| near(*color, SUPPLIED)), "{exported:?}");
    s.execute("edit.copy", &json!({})).unwrap();
    let parts = s.clipboard.flavours(true, true, false);
    let png = &parts.iter().find(|p| p.mime == cmd::clipboard::PNG).unwrap().data;
    let img = image::load_from_memory(png).unwrap().to_rgb8();
    let copied = img.get_pixel(img.width() / 2, img.height() / 2).0;
    assert!(near(copied, SUPPLIED), "clipboard {copied:?}");
}

#[test]
fn a_placed_symbol_sharing_an_outer_picture_key_uses_the_outer_supply_only_after_expansion() {
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("private-symbol", (640, 320), FILE, 100.);
    s.execute("symbol.new", &json!({"name":"Photo","ids":[id]})).unwrap();
    let dir = Folder::new("private-symbol");
    let child = dir.file("child.vectorcraft");
    write(&child, &vectorcraft_format::save(&s.doc().unwrap().doc, false));
    s.execute("edit.undo", &json!({})).unwrap();
    let placed = place(&mut s, &child);
    add_source(&mut s, &path, "photo");
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    {
        let mounted = s.doc().unwrap().doc.with_placed_art();
        let mut inner = false;
        mounted.visit_images(|_, im| {
            let private = im.key != key;
            inner |= private;
            assert_eq!(mounted.picture(&im.key).unwrap().is_proxy(), private);
        });
        assert!(inner && !mounted.picture(&key).unwrap().is_proxy());
    }
    s.select(|_, sel| sel.set([placed])).unwrap();
    for cmd in ["links.embed", "object.expand"] {
        s.execute(cmd, &json!({})).unwrap();
        let doc = &s.doc().unwrap().doc;
        assert!(!doc.symbols.is_empty(), "{cmd}");
        doc.visit_images(|_, im| assert!(!doc.picture(&im.key).unwrap().is_proxy(), "{cmd} {}", im.key));
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

#[test]
fn outputs_choose_their_pictures_when_prepared() {
    use cmd::fileio::{self, SaveMode};
    use cmd::print::{PreviewArtCache, preview_with_art};
    let _held = hold();
    let (mut s, id, key, path) = opened_without_its_file("output-choices", (640, 320), FILE, 100.);
    let dir = Folder::new("output-choices");
    s.doc_mut().unwrap().path = Some(dir.file("drawing.vectorcraft"));
    s.execute("select.set", &json!({"ids":[id]})).unwrap();
    s.execute("assets.add", &json!({"ids":[id],"name":"Photo"})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    add_source(&mut s, &path, "picture");
    let mut mesh = session();
    mesh.add_document((*s.doc().unwrap().doc).clone(), None);
    mesh.execute("object.pattern.make", &json!({"name":"Photo","ids":[id],"edit":false})).unwrap();
    mesh.paint.stroke = vectorcraft_color::Paint::None;
    let face = mesh.execute("shape.rectangle", &json!({"x":0,"y":0,"width":100,"height":100})).unwrap()["id"].clone();
    mesh.edit("Pattern", |d, _| {
        d.node_mut(NodeId(face.as_u64().unwrap())).unwrap().appearance.set_fill(vectorcraft_doc::pattern::pattern_paint("Photo"));
        Ok(())
    })
    .unwrap();
    mesh.execute("select.set", &json!({"ids":[face]})).unwrap();
    mesh.execute("effect.apply", &json!({"effect":"threeD.extrude","params":{"depth":20}})).unwrap();
    mesh.execute("assets.add3D", &json!({"ids":[face],"format":"obj"})).unwrap();
    type Row = (&'static str, bool, Box<dyn FnOnce() -> usize>);
    // A noisy answer makes a much larger compressed image than the flat preview.
    // Every deferred row is written both immediately and after changing the store.
    let prepare = |s: &mut Session, mesh: &mut Session| {
        let mut rows: Vec<Row> = vec![];
        let job = mesh.prepare_mesh_export(&json!({"textureSize":128})).unwrap();
        rows.push((
            "mesh",
            true,
            Box::new(move || {
                let mut size = 0;
                job.write(&mut |name, bytes| {
                    if name.ends_with(".png") {
                        size += bytes.len();
                    }
                    Ok(())
                })
                .unwrap();
                assert_ne!(size, 0);
                size
            }),
        ));
        for &format in fileio::SAVE_FORMATS.iter().chain(["ait"].iter()) {
            let mode = if fileio::TEMPLATE_FORMATS.contains(&format) { SaveMode::Template } else { SaveMode::Copy };
            let mut options = json!({"format":format});
            if format == "eps" {
                options["previewFormat"] = json!("none");
                options["thumbnails"] = json!(false);
            }
            let plan = fileio::save_plan(s, mode, &options).unwrap();
            let job = fileio::save_job(s, plan).unwrap();
            rows.push((format, !matches!(format, "vectorcraft" | "template"), Box::new(move || job.encode().unwrap().files[0].1.len())));
        }
        for command in ["document.exportForScreens", "assets.export"] {
            let job = s.prepare_screen_export(command, &json!({"folder":dir.file("pictures"),"formats":[{"format":"png"}]})).unwrap();
            rows.push((
                command,
                true,
                Box::new(move || {
                    let mut size = 0;
                    job.write(&mut |_, b| {
                        size += b.len();
                        Ok(())
                    })
                    .unwrap();
                    size
                }),
            ));
        }
        let job = s.prepare_package(&json!({"folder":dir.file("package"),"report":false})).unwrap();
        rows.push((
            "package",
            false,
            Box::new(move || {
                let mut size = 0;
                let r = job
                    .write(&mut |_, b| {
                        size += b.len();
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(r["links"], 0);
                size
            }),
        ));
        let preview = preview_with_art(s, &json!({}), &mut PreviewArtCache::default()).unwrap();
        for (name, proof) in [("print", None), ("print preview", Some(&preview))] {
            let print = s.prepare_print(&json!({}), proof).unwrap().0;
            rows.push((name, true, Box::new(move || print.compose().unwrap().bytes.unwrap().len())));
        }
        let preview_key = key.clone();
        rows.push(("proof", true, Box::new(move || preview.1.picture(&preview_key).unwrap().bytes.len())));
        let summary = fileio::pdf::document_check(s, "document.pdfSettings", &json!({})).unwrap();
        rows.push((
            "summary",
            true,
            Box::new(move || usize::from(!summary.warnings().unwrap().iter().any(|w| w.contains("linked image output as its preview")))),
        ));
        let web = s.prepare_web_export(&json!({"path":dir.file("photo.png"),"format":"png24"})).unwrap();
        rows.push(("web", true, Box::new(move || web.files[0].1.len())));
        for (command, options) in [
            ("document.export", json!({"format":"png"})),
            ("document.exportSelection", json!({"format":"png"})),
            ("document.serialize", json!({"format":"png"})),
            ("document.exportPdf", json!({})),
        ] {
            let r = s.execute(command, &options).unwrap();
            if command == "document.exportPdf" {
                let warns = r["warnings"].as_array().is_some_and(|v| v.iter().any(|w| w.to_string().contains("linked image output as its preview")));
                rows.push(("PDF warnings", true, Box::new(move || usize::from(!warns))));
            }
            let size = r["dataBase64"].as_str().unwrap().len();
            rows.push((command, true, Box::new(move || size)));
        }
        use cmd::clipboard::{EMF, PDF, PNG, SVG, TEXT};
        let clip = s.clipboard.for_output().into_owned();
        let private = s.clipboard.clone();
        rows.push(("private", false, Box::new(move || private.to_private().len())));
        #[cfg(feature = "craft-objects")]
        {
            let objects = clip.clone();
            rows.push(("editable objects", false, Box::new(move || objects.to_objects_bundle().unwrap().len())));
        }
        let flavours = std::rc::Rc::new(std::cell::LazyCell::new(move || clip.flavours(true, true, true)));
        for mime in [SVG, PDF, PNG, EMF, TEXT] {
            let all = flavours.clone();
            rows.push((mime, true, Box::new(move || all.iter().find(|f| f.mime == mime).unwrap().data.len())));
        }
        move || rows.into_iter().map(|(name, display, read)| (name, display, read())).collect::<Vec<_>>()
    };
    let flat = prepare(&mut s, &mut mesh)();
    let waiting = prepare(&mut s, &mut mesh);
    supply(&mut s, &path, &noise_png(640, 320, 78)).unwrap();
    let early = waiting();
    let full = prepare(&mut s, &mut mesh)();
    let prepared = prepare(&mut s, &mut mesh);
    supply(&mut s, &path, &png(640, 320, SUPPLIED)).unwrap();
    let late = prepared();
    assert_eq!((flat.len(), flat.len(), flat.len()), (early.len(), full.len(), late.len()));
    for (i, &(name, display, a)) in flat.iter().enumerate() {
        let [b, c, d] = [&early, &full, &late].map(|rows| {
            assert_eq!(rows[i].0, name);
            rows[i].2
        });
        if !display {
            assert_eq!([a, a, a], [b, c, d], "{name}");
        }
        assert_eq!([b > 2 * a, c > 2 * a, d > 2 * a], [false, display, display], "{name} {a} {b} {c} {d}");
    }
}
