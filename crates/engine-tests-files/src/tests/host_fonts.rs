//! Fonts a build's host supplies (RFC-0034): the families of its font indexes listed, their faces
//! asked for by the type set in them, and that type laid out again as they arrive.

use serde_json::{Value, json};
use vectorcraft_doc::{NodeId, NodeKind};
use vectorcraft_engine::Session;
use vectorcraft_engine_test_support::adding_fonts;
use vectorcraft_text::test_fonts::{IndexFile, add_host_index, host_index};

/// A host's index of `family` with a Regular and a Bold file (Source Sans 3's, renamed
/// `family`, 13 bytes long), and the Regular file's bytes.
fn two_styles(family: &str) -> (Vec<u8>, Vec<u8>) {
    let regular = vectorcraft_testkit::fonts::renamed(family);
    let bold = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/SourceSans3-Bold.ttf")).unwrap();
    let index = host_index(&[(
        family,
        &[
            IndexFile { path: "f/Regular.ttf", bytes: &regular, italic: false, weight: 400 },
            IndexFile { path: "f/Bold.ttf", bytes: &bold, italic: false, weight: 700 },
        ],
    )]);
    (index, regular)
}

/// The id of the first run's style of text `id`: (family, style).
fn run_font(s: &Session, id: u64) -> (String, String) {
    match &s.doc().unwrap().doc.node(NodeId(id)).unwrap().kind {
        NodeKind::Text(t) => (t.runs[0].style.font_family.clone(), t.runs[0].style.font_style.clone()),
        other => panic!("not text: {other:?}"),
    }
}

/// RFC-0034 acceptance tests 2 and 4: a family of a host's index is listed at once and listing
/// it fetches nothing; type set in it asks for its face once; the face's arrival draws the type
/// in it, leaves the document unmodified and adds no undo step.
#[test]
fn a_host_family_is_listed_fetched_for_type_and_drawn_once_it_arrives() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Host Family 1";
    let (index, regular) = two_styles(FAMILY);
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    let db = vectorcraft_text::FontDb::global();
    // Taken away again when the test ends, also when a check below fails.
    let _index = vectorcraft_text::test_fonts::HostIndexRemoved("engine-test-1".into());
    assert_eq!(
        vectorcraft_engine::cmd::fontfiles::set_host_indexes(&mut s, vec![("engine-test-1".into(), index)]).unwrap()["families"],
        json!([FAMILY])
    );
    let list = s.execute("text.fontList", &json!({})).unwrap();
    assert!(list["families"].as_array().unwrap().iter().any(|f| f == FAMILY), "listed before it is loaded");
    assert_eq!(s.execute("text.fontList", &json!({"family": FAMILY})).unwrap()["styles"], json!(["Regular", "Bold"]));
    assert!(db.take_face_requests_of(FAMILY).is_empty(), "listing a family fetches nothing");

    s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Hosted", "font": FAMILY})).unwrap();
    s.execute("text.fonts", &json!({})).unwrap();
    let asked: Vec<_> = db.take_face_requests_of(FAMILY);
    assert_eq!(asked.len(), 1, "asked for once type names it");
    assert_eq!(asked[0].urls, ["https://fonts.test/f/Regular.ttf"]);
    let status = |s: &mut Session| s.execute("text.fonts", &json!({})).unwrap()[0]["status"].clone();
    assert_eq!(status(&mut s), "missing", "drawn in the fallback face until it arrives");
    assert_eq!(s.execute("text.fonts", &json!({})).unwrap()[0]["activation"], "pending", "on its way");

    s.doc_mut().unwrap().mark_saved();
    let undo = s.doc().unwrap().history.undo.len();
    assert!(matches!(db.settle(&asked[0], Ok(regular)), vectorcraft_text::Settled::Added(_)));
    vectorcraft_engine::cmd::fontfiles::relayout_type(&mut s);
    assert_eq!(status(&mut s), "exact", "drawn in it once it arrives");
    assert!(s.execute("text.fonts", &json!({})).unwrap()[0].get("activation").is_none(), "loaded");
    assert!(!s.doc().unwrap().is_dirty(), "its arrival is no edit");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo, "and adds no undo step");
}

/// RFC-0034 acceptance test 5: a face that fails is drawn in the fallback and reported missing;
/// `text.activateFont` (Missing Fonts' Activate) asks for it again, and refuses a face that
/// didn't fail.
#[test]
fn a_failed_face_is_missing_and_activate_asks_again() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Failed Face 1";
    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-2", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fails", "font": FAMILY})).unwrap();
    s.execute("text.fonts", &json!({})).unwrap();
    let src = db.take_face_requests_of(FAMILY).remove(0);
    assert!(matches!(db.settle(&src, Ok(b"not a font".to_vec())), vectorcraft_text::Settled::Refused(_)));
    assert_eq!(s.execute("text.fonts", &json!({})).unwrap()[0]["status"], "missing");
    let missing = s.execute("text.missingFonts", &json!({})).unwrap();
    let row = missing["fonts"].as_array().unwrap().iter().find(|f| f["family"] == FAMILY).cloned().expect("reported missing");
    assert_eq!(row["activation"], "failed", "with Activate");
    assert_eq!(s.execute("text.activateFont", &json!({"family": FAMILY})).unwrap(), json!({"activating": true}));
    assert_eq!(db.take_face_requests_of(FAMILY).len(), 1, "fetched again");
    assert!(s.execute("text.activateFont", &json!({"family": FAMILY})).is_err(), "it is on its way, not failed");
    assert!(s.execute("text.activateFont", &json!({"family": FAMILY, "style": "Bold"})).is_err(), "Bold never failed");
}

/// Replace Font to a host family not loaded yet takes it by name in a style its index lists,
/// and refuses one it doesn't list without fetching anything (RFC-0034 sections 2.2 and 5.1).
#[test]
fn replacing_with_a_host_family_takes_its_name_and_listed_styles() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Replace Hst 1";
    let (index, regular) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-3", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    let id = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Swap", "font": "Source Sans 3", "style": "Bold"})).unwrap()["id"]
        .as_u64()
        .unwrap();
    db.take_face_requests_of(FAMILY);
    // A bundled family an index lists too keeps a style given as given, as any installed one.
    let _bundled = add_host_index(
        "engine-test-3b",
        host_index(&[("Source Sans 3", &[IndexFile { path: "s/Thin.ttf", bytes: b"thin", italic: false, weight: 100 }])]),
    )
    .unwrap();
    let to = json!({"family": "Source Sans 3", "style": "Book"});
    s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": to})).unwrap();
    assert_eq!(run_font(&s, id), ("Source Sans 3".to_string(), "Book".to_string()), "an installed family's style, as given");
    s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Source Sans 3", "style": "Bold"}})).unwrap();
    let to = json!({"family": FAMILY, "style": "Thin"});
    let e = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": to})).unwrap_err().to_string();
    assert!(e.contains("no style"), "{e}");
    assert!(db.take_face_requests_of(FAMILY).is_empty(), "a refused replacement fetches nothing");
    s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": FAMILY.to_uppercase()}})).unwrap();
    assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "the index lists Bold: kept");
    // A style by another name its face is found by is taken, as the index names it.
    let to = json!({"family": FAMILY, "style": "400"});
    s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap();
    assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Regular".to_string()), "400 is the index's Regular");
    // The same once a face of the family has loaded.
    s.execute("text.fonts", &json!({})).unwrap();
    let src = db.take_face_requests_of(FAMILY).into_iter().find(|r| r.file.weight == 400).expect("Regular asked for");
    assert!(matches!(db.settle(&src, Ok(regular)), vectorcraft_text::Settled::Added(_)));
    let to = json!({"family": FAMILY, "style": "700"});
    s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap();
    assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "700 is Bold, loaded or not");
    let to = json!({"family": FAMILY, "style": "Thin"});
    let e = s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap_err().to_string();
    assert!(e.contains("no style"), "an unlisted style is refused once a face has loaded too: {e}");
}

/// Type set in a host family takes the style the index lists closest to its own, whatever of
/// the family has loaded: the document saved doesn't depend on which faces arrived first. Only that style is fetched, never a stand-in for it (RFC-0034
/// section 5.4).
#[test]
fn setting_a_host_family_takes_its_index_s_closest_style() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Style Kept 01";
    let (index, regular) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-4", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    let semibold = |s: &mut Session| {
        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fit", "font": "Source Sans 3", "style": "Semibold"})).unwrap()["id"]
            .as_u64()
            .unwrap()
    };
    let id = semibold(&mut s);
    db.take_face_requests_of(FAMILY);
    s.execute("text.setStyle", &json!({"ids": [id], "font": FAMILY})).unwrap();
    s.execute("text.fonts", &json!({})).unwrap();
    assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "600 is nearer Bold's 700 than Regular's 400");
    let asked: Vec<_> = db.take_face_requests_of(FAMILY);
    assert_eq!(asked.iter().map(|r| r.file.weight).collect::<Vec<_>>(), [700], "only Bold is fetched");
    // With the Regular face arrived, the same type takes the same style.
    assert!(db.add_font(regular) > 0);
    let again = semibold(&mut s);
    s.execute("text.setStyle", &json!({"ids": [again], "font": FAMILY})).unwrap();
    assert_eq!(run_font(&s, again), (FAMILY.to_string(), "Bold".to_string()), "what has loaded doesn't decide it");
}

/// RFC-0034 acceptance test 6: a document's composite font that shares a host family's name
/// wins in that document, and its type asks for nothing from the index.
#[test]
fn a_composite_font_wins_over_a_host_family_of_its_name() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Shared Name 1";
    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-5", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    let part = json!({"font": "Source Sans 3"});
    let fonts = json!([{"name": FAMILY, "parts": {"kanji": part}}]);
    s.execute("type.compositeFonts.set", &json!({ "fonts": fonts })).unwrap();
    db.take_face_requests_of(FAMILY);
    let id = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Own", "font": FAMILY})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.fonts", &json!({})).unwrap();
    assert!(db.take_face_requests_of(FAMILY).is_empty(), "the composite font draws it");
    assert_eq!(run_font(&s, id).0, FAMILY);
    let listed = s.execute("type.compositeFonts.list", &json!({})).unwrap();
    assert_eq!(listed["fonts"][0]["name"], FAMILY, "its definition is kept");
    // Type fitted to it keeps its style, which the index doesn't list, and
    // asks the index for nothing.
    let other = s.execute("text.create", &json!({"x": 10, "y": 80, "text": "Fit", "font": "Source Sans 3", "style": "Semibold"})).unwrap()["id"]
        .as_u64()
        .unwrap();
    s.execute("text.setStyle", &json!({"ids": [other], "font": FAMILY})).unwrap();
    s.execute("text.fonts", &json!({})).unwrap();
    assert_eq!(run_font(&s, other), (FAMILY.to_string(), "Semibold".to_string()), "the composite font keeps the style");
    assert!(db.take_face_requests_of(FAMILY).is_empty(), "and asks for nothing");
    // Listed once, as the composite font, with none of the index's styles.
    let families = s.execute("text.fontList", &json!({})).unwrap()["families"].clone();
    let named: Vec<&Value> = families.as_array().unwrap().iter().filter(|f| *f == FAMILY).collect();
    assert_eq!(named.len(), 1, "{families}");
    assert!(!db.styles(FAMILY).iter().any(|s| s == "Bold"), "{:?}", db.styles(FAMILY));
}

/// A fresh folder of this test's own, under the testkit's private temporary root.
fn folder(tag: &str) -> std::path::PathBuf {
    vectorcraft_testkit::temp_dir(&format!("host-fonts-{tag}"))
}

/// RFC-0034 acceptance test 2: opening a document whose type uses a host family asks for only
/// the faces its type uses, as the index lists them; a style the index doesn't list asks for
/// nothing, and the index's other faces aren't fetched.
#[test]
fn opening_a_document_fetches_only_the_listed_faces_its_type_uses() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Opened Font 1";
    let dir = folder("open");
    let path = dir.join("hosted.vectorcraft");
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    s.execute("text.create", &json!({"x": 10, "y": 40, "text": "Listed", "font": FAMILY, "style": "Bold"})).unwrap();
    // Light: the index's nearest is Regular, which no type uses, so nothing may fetch it.
    s.execute("text.create", &json!({"x": 10, "y": 80, "text": "Unlisted", "font": FAMILY, "style": "Light"})).unwrap();
    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-6", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    db.take_face_requests_of(FAMILY);
    let mut opened = Session::new();
    opened.execute("document.open", &json!({"path": path.to_string_lossy()})).unwrap();
    opened.execute("text.fonts", &json!({})).unwrap();
    let asked: Vec<_> = db.take_face_requests_of(FAMILY);
    assert_eq!(asked.iter().map(|r| (r.style.as_str(), r.file.weight)).collect::<Vec<_>>(), [("Bold", 700)], "only Bold: {asked:?}");
    let fonts = opened.execute("text.fonts", &json!({})).unwrap();
    assert!(!fonts.as_array().unwrap().is_empty(), "the document's type names the family: {fonts}");
    assert!(fonts.as_array().unwrap().iter().all(|f| f["status"] == "missing"), "both draw in the fallback meanwhile: {fonts}");
}

/// RFC-0034 acceptance test 6: a document's composite font that shares a host family's name
/// keeps its definition through save, reopen, an edit and save again, and its type never asks
/// the index for that family.
#[test]
fn a_composite_font_of_a_host_family_s_name_survives_save_and_reopen() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Kept Compos 1";
    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-7", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    let dir = folder("composite");
    let path = dir.join("composite.vectorcraft");
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    let fonts = json!([{"name": FAMILY, "parts": {"kanji": {"font": "Source Sans 3"}}}]);
    s.execute("type.compositeFonts.set", &json!({ "fonts": fonts })).unwrap();
    s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Own", "font": FAMILY})).unwrap();
    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    db.take_face_requests_of(FAMILY);
    for round in ["reopened", "edited and saved again"] {
        let mut t = Session::new();
        t.execute("document.open", &json!({"path": path.to_string_lossy()})).unwrap();
        t.execute("text.fonts", &json!({})).unwrap();
        let listed = t.execute("type.compositeFonts.list", &json!({})).unwrap();
        assert_eq!(listed["fonts"].as_array().map(Vec::len), Some(1), "{round}: {listed}");
        assert_eq!(listed["fonts"][0]["name"], FAMILY, "{round}");
        assert_eq!(listed["fonts"][0]["parts"]["kanji"]["font"], "Source Sans 3", "{round}");
        assert!(db.take_face_requests_of(FAMILY).is_empty(), "{round}: the composite font draws it");
        t.execute("text.create", &json!({"x": 10, "y": 80, "text": "More", "font": FAMILY})).unwrap();
        t.execute("document.save", &json!({})).unwrap();
    }
}

/// `text.fontList {family, style}` of a host's family tells no axes for a style whose face isn't
/// loaded: not those of another face standing in for it.
#[test]
fn a_host_style_not_loaded_lists_no_axes() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Axes Host Fm1";
    let regular = vectorcraft_text::test_fonts::variable_font().unwrap();
    let regular = vectorcraft_text::test_fonts::restyled_font(&regular, FAMILY, "Regular", 400, "AxesHostFm1-Regular").unwrap();
    let bold = vectorcraft_text::test_fonts::host_face(FAMILY, "Bold", 700).unwrap();
    let index = host_index(&[(FAMILY, &[IndexFile { path: "f/Bold.ttf", bytes: &bold, italic: false, weight: 700 }])]);
    let _index = add_host_index("engine-test-axes", index).unwrap();
    let db = vectorcraft_text::FontDb::global();
    assert!(db.add_font(regular) > 0);
    let mut s = Session::new();
    let axes = |s: &mut Session, style: &str| s.execute("text.fontList", &json!({"family": FAMILY, "style": style})).unwrap()["axes"].clone();
    assert!(axes(&mut s, "Regular").as_array().is_some_and(|a| !a.is_empty()), "the loaded variable face's axes");
    assert_eq!(axes(&mut s, "Bold"), json!([]), "Bold isn't loaded: no axes of the Regular standing in for it");
    assert_eq!(axes(&mut s, "Black"), json!([]), "a style the index doesn't list: none either");
    s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
    s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fails", "font": FAMILY, "style": "Bold"})).unwrap();
    let src = db.take_face_requests_of(FAMILY).remove(0);
    assert!(matches!(db.settle(&src, Err("HTTP 503".into())), vectorcraft_text::Settled::Refused(_)));
    assert_eq!(axes(&mut s, "Bold"), json!([]), "nor once Bold failed");
}

/// A host's family no face of which has arrived is listed by `text.fontList`, as the font
/// pickers list it, and `text.similarFonts` says it isn't loaded yet: it has no face to compare.
#[test]
fn an_unloaded_host_family_is_listed_and_similar_fonts_says_it_isnt_loaded() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Listed Sim 01";
    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("engine-test-similar", index).unwrap();
    let mut s = Session::new();
    let listed = s.execute("text.fontList", &json!({})).unwrap();
    assert!(listed["families"].as_array().unwrap().iter().any(|f| f == FAMILY), "listed");
    let e = s.execute("text.similarFonts", &json!({"family": FAMILY})).unwrap_err().to_string();
    assert!(e.contains("isn't loaded yet"), "{e}");
    // By any spelling the index takes, as type set in it would.
    let squeezed = FAMILY.replace(' ', "");
    let e = s.execute("text.similarFonts", &json!({"family": squeezed})).unwrap_err().to_string();
    assert!(e.contains("isn't loaded yet"), "{e}");
    let one = s.execute("text.fontList", &json!({"family": squeezed})).unwrap();
    assert_eq!(one["family"], FAMILY, "spelled as the index does");
}

#[test]
fn similar_fonts_includes_unloaded_candidates_without_fetching_them() {
    let _fonts = adding_fonts();
    const FAMILY: &str = "Listed Sim 02";
    let (index, _) = two_styles(FAMILY);
    let _index = add_host_index("similar-candidates", index).unwrap();
    let mut s = Session::new();
    let candidates = s.execute("text.similarFonts", &json!({"family": "Source Sans 3"})).unwrap();
    let names = candidates["families"].as_array().unwrap();
    assert_eq!(names.first(), Some(&json!("Source Sans 3")));
    assert!(names.iter().any(|name| name == FAMILY), "unloaded candidate omitted");
    assert!(vectorcraft_text::FontDb::global().take_face_requests_of(FAMILY).is_empty());
}
