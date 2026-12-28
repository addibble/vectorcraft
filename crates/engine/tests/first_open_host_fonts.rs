//! A document opened before a face its host supplies has arrived (RFC-0034), while the first scan of
//! the installed fonts still runs: it opens at once, asks for the face when the scan has ended, and
//! its type is laid out again when the face arrives. A binary of its own, with one test: it holds
//! the scan, and there is one per process.
// Integration tests: unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;
use vectorcraft_doc::{CharStyle, Document, Node, NodeKind, TextObject};
use vectorcraft_engine::{Session, cmd::fontfiles};
use vectorcraft_text::test_fonts::{IndexFile, hold_global_scan, host_face, host_index};
use vectorcraft_text::{FontDb, FontWait, Settled, for_each_text};

const FAMILY: &str = "First Open Host";

/// A native file with one line of type in [`FAMILY`]'s Regular.
fn type_file() -> Vec<u8> {
    let mut doc = Document::new(300.0, 200.0);
    let layer = doc.layers[0].id;
    let text = TextObject::point(craft_geom::Point::ZERO, "Wide words", CharStyle { font_family: FAMILY.into(), ..Default::default() });
    let id = doc.alloc_id();
    doc.insert(Some(layer), usize::MAX, Node::new(id, NodeKind::Text(Box::new(text)))).unwrap();
    vectorcraft_format::save_file(&doc)
}

/// The generation the document's one text was last measured in, and the family its glyphs are drawn in.
fn drawn(s: &Session) -> (u64, String) {
    let st = s.doc().unwrap();
    let mut families = vec![];
    for_each_text(&st.doc, |t| families.extend(FontDb::global().style_face(&t.runs[0].style).map(|f| f.family.clone())));
    (st.doc.type_measured.get(), families.remove(0))
}

#[test]
fn a_document_opened_before_its_host_face_arrives_is_laid_out_again_when_it_does() {
    let dir = vectorcraft_testkit::TempDir::new("first-open-host-fonts");
    let held = hold_global_scan(vec![dir.to_path_buf()]).expect("no font has been looked up yet");
    let db = FontDb::global();
    let _window = FontWait::default().not_waiting().enter();
    let bytes = host_face(FAMILY, "Regular", 400).unwrap();
    let index = host_index(&[(FAMILY, &[IndexFile { path: "f/Regular.ttf", bytes: &bytes, italic: false, weight: 400 }])]);
    let mut s = Session::new();
    fontfiles::set_host_indexes(&mut s, vec![("page".into(), index)]).unwrap();
    s.execute("document.open", &json!({"name": "a.vectorcraft", "dataBase64": vectorcraft_format::base64_encode(&type_file())})).unwrap();
    assert!(!db.installed_fonts_ready(), "it opened without waiting for the scan");
    assert!(!db.has_face_requests(), "an installed font may still have the face");

    drop(held);
    db.wait_for_installed();
    assert!(db.installed_fonts_ready());
    s.poll_fonts();
    let asked = db.take_face_requests(usize::MAX);
    assert_eq!(asked.iter().map(|r| r.family.as_str()).collect::<Vec<_>>(), [FAMILY], "asked for once no installed font has it");
    let (before, stand_in) = drawn(&s);
    assert_ne!(stand_in, FAMILY);

    let steps = s.doc().unwrap().history.undo.len();
    assert!(matches!(db.settle(&asked[0], Ok(bytes)), Settled::Added(n) if n > 0));
    fontfiles::relayout_type(&mut s);
    let (after, family) = drawn(&s);
    assert_ne!(after, before, "laid out again");
    assert_eq!(family, FAMILY, "in the face that arrived");
    assert!(!s.type_out_of_date(), "in the fonts there are now");
    let st = s.doc().unwrap();
    assert!(!st.is_dirty() && st.history.undo.len() == steps, "its arrival is no edit");
}
