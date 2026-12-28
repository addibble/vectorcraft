use super::*;
use crate::test_fonts::{IndexFile, host_face, host_index};

/// A database with the bundled fonts only, none installed: what a host's index adds is its own.
fn db() -> FontDb {
    FontDb::with_font_dirs(vec![])
}

/// Type set in `family` and `style` takes its face, as layout does ([`FontDb::style_face`]).
fn draw(db: &FontDb, family: &str, style: &str) -> Option<Arc<FontFace>> {
    db.style_face(&vectorcraft_doc::CharStyle { font_family: family.into(), font_style: style.into(), ..Default::default() })
}

/// A face of `family` as a host's index lists it.
fn face(family: &str, style: &str, weight: u16) -> Vec<u8> {
    host_face(family, style, weight).unwrap()
}

/// An index of `family` with a Regular and a Bold file, and their bytes.
fn two_styles(family: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (regular, bold) = (face(family, "Regular", 400), face(family, "Bold", 700));
    let index = host_index(&[(
        family,
        &[
            IndexFile { path: "f/Regular.ttf", bytes: &regular, italic: false, weight: 400 },
            IndexFile { path: "f/Bold.ttf", bytes: &bold, italic: false, weight: 700 },
        ],
    )]);
    (index, regular, bold)
}

/// `index` with `extra` (JSON fields) added to the entry of the file at `path`.
fn with_fields(index: Vec<u8>, path: &str, extra: &str) -> Vec<u8> {
    let s = String::from_utf8(index).unwrap();
    let at = s.find(&format!(r#""path": "{path}""#)).unwrap();
    let end = at + s[at..].find('}').unwrap();
    format!("{}, {extra}{}", &s[..end], &s[end..]).into_bytes()
}

/// A host family is listed with its styles at once, by the font pickers, but it is no available
/// family until a face arrives (RFC-0034 section 5.1): the available families, which importers ask
/// to tell what a file must keep of its own fonts, leave it out. Listing it asks for nothing.
#[test]
fn a_host_family_is_listed_not_installed() {
    let db = db();
    let (index, ..) = two_styles("Listed Fam 01");
    assert_eq!(db.set_host_indexes(vec![("page".into(), index)]).ok(), Some(vec!["Listed Fam 01".to_string()]));
    assert!(db.served_families().iter().any(|f| f == "Listed Fam 01"), "for the font pickers");
    assert!(!db.family_list().iter().any(|f| f == "Listed Fam 01"), "not available");
    assert_eq!(db.find_family("ListedFam01"), None, "nor found by a PostScript name's family");
    assert_eq!(db.styles("Listed Fam 01"), ["Regular", "Bold"]);
    assert!(!db.has_installed_family("Listed Fam 01") && !db.has_family("Listed Fam 01"));
    assert!(db.take_face_requests(usize::MAX).is_empty(), "listing fetches nothing");
}

/// Every lookup but the one where type takes its face asks for nothing (RFC-0034 section 2.3):
/// resolving, faces looked up, PostScript names, styles, fitting and describing a face's source.
#[test]
fn only_type_set_in_a_host_family_asks_for_its_face() {
    let db = db();
    let (index, ..) = two_styles("Checked Fam 1");
    let index = with_fields(index, "f/Bold.ttf", r#""postscript": ["CheckedFam1-Bold"]"#);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert!(db.resolve("Checked Fam 1", "Regular").is_some_and(|(_, m)| m == crate::FontMatch::Missing));
    assert!(db.face("Checked Fam 1", "Bold").is_some(), "the fallback face");
    assert!(db.stored_family("Checked Fam 1", "Regular").is_none());
    assert!(db.find_postscript("CheckedFam1-Bold").is_none());
    assert_eq!(db.by_postscript_name("CheckedFam1-Bold"), Some(("Checked Fam 1".into(), "Bold".into())));
    assert!(db.listed_style("Checked Fam 1", "Semibold", Fit::Closest).is_some());
    assert!(db.is_unloaded_host_style("Checked Fam 1", "Bold"));
    assert_eq!(db.host_source("Checked Fam 1", "Bold").map(|s| s.file.weight), Some(700));
    assert!(db.take_face_requests(usize::MAX).is_empty(), "nothing asked");
    draw(&db, "Checked Fam 1", "Regular");
    assert_eq!(db.take_face_requests(usize::MAX).len(), 1, "type set in it asks");
}

/// A fetched face must be what the index says (RFC-0034 section 3): bytes of another family, or
/// another weight, are refused and add nothing; a refused face is asked for again only by
/// Activate; the right file loads, into the faces type draws in and the catalog the pickers list.
#[test]
fn a_fetched_face_must_be_what_the_index_says() {
    let db = db();
    let other = face("Other Fam 001", "Regular", 400);
    let bold = face("Right Fam 001", "Bold", 700);
    let index = host_index(&[(
        "Right Fam 001",
        &[
            IndexFile { path: "r/Regular.ttf", bytes: &other, italic: false, weight: 400 },
            IndexFile { path: "r/Light.ttf", bytes: &bold, italic: false, weight: 300 },
        ],
    )]);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    for (style, bytes) in [("Regular", other.clone()), ("Light", bold.clone())] {
        draw(&db, "Right Fam 001", style);
        let src = db.take_face_requests(usize::MAX).remove(0);
        assert!(matches!(db.settle(&src, Ok(bytes)), Settled::Refused(_)), "{style}");
        assert!(!db.has_family("Other Fam 001") && !db.has_family("Right Fam 001"), "{style}: nothing added");
        assert_eq!(db.host_face_state("Right Fam 001", style), Some(SourceState::Failed), "{style}");
    }
    draw(&db, "Right Fam 001", "Regular");
    assert!(db.take_face_requests(usize::MAX).is_empty(), "not asked for again by itself");
    assert!(db.activate_source("Right Fam 001", "Regular"), "Activate asks again");
    assert!(!db.activate_source("Right Fam 001", "Regular"), "once: it is on its way");
    assert_eq!(db.host_face_state("Right Fam 001", "Regular").map(|s| s == SourceState::Failed), Some(false));
    assert_eq!(db.take_face_requests(usize::MAX).len(), 1);

    let regular = face("Right Fam 001", "Regular", 400);
    let index = host_index(&[("Right Fam 001", &[IndexFile { path: "r/Regular.ttf", bytes: &regular, italic: false, weight: 400 }])]);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Right Fam 001", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Ok(regular)), Settled::Added(n) if n > 0));
    assert!(db.has_family("Right Fam 001") && !db.is_pending_source("Right Fam 001", "Regular"));
    assert!(db.catalog().families().iter().any(|f| f == "Right Fam 001"), "the pickers list it with its sample");
    assert_eq!(db.host_face_state("Right Fam 001", "Regular"), None, "loaded");
}

/// A fetch that ends after its face was dropped and asked for again is stale: its late failure
/// neither fails the face nor keeps the retry from settling.
#[test]
fn a_late_failure_of_a_face_asked_for_again_is_stale() {
    let db = db();
    let ((a, ..), (b, b_regular, _)) = (two_styles("Retry Fam 0A1"), two_styles("Retry Fam 0B1"));
    db.set_host_indexes(vec![("page".into(), a.clone()), ("page-2".into(), b.clone())]).unwrap();
    draw(&db, "Retry Fam 0B1", "Regular");
    let old = db.take_face_requests(usize::MAX).remove(0);
    db.set_host_indexes(vec![("page".into(), a.clone())]).unwrap();
    db.set_host_indexes(vec![("page".into(), a), ("page-2".into(), b)]).unwrap();
    draw(&db, "Retry Fam 0B1", "Regular");
    let retry = db.take_face_requests(usize::MAX).remove(0);
    assert_eq!(retry.key(), old.key(), "the same face");
    assert_eq!(db.settle(&old, Err("HTTP 503".into())), Settled::Stale);
    assert!(db.failed_source("Retry Fam 0B1", "Regular").is_none(), "not failed");
    assert!(matches!(db.settle(&retry, Ok(b_regular)), Settled::Added(_)), "the retry's bytes are added");
}

/// Type asks at every layout whether its face is to be fetched: a style the index doesn't list, a
/// face loaded or a face asked for already is answered without listing the family's styles.
#[test]
fn a_layout_asks_cheaply_whether_a_face_is_to_be_fetched() {
    let db = db();
    let (index, regular, _) = two_styles("Cheap Ask 001");
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Cheap Ask 001", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Ok(regular)), Settled::Added(_)));
    let builds = || ROW_BUILDS.with(std::cell::Cell::get);
    let before = builds();
    assert!(!db.is_pending_source("Cheap Ask 001", "Black"), "a style the index doesn't list");
    assert!(!db.is_pending_source("Cheap Ask 001", "Regular"), "a face loaded");
    assert_eq!(builds(), before, "no styles listed for a style unlisted or loaded");
    draw(&db, "Cheap Ask 001", "Bold");
    let queued = builds();
    assert!(db.is_pending_source("Cheap Ask 001", "Bold"), "a face queued");
    assert_eq!(builds(), queued, "nor for a face asked for already");
}

/// A new set forgets the queue: type asks again, and only for faces it still lists, built from the
/// set as it is now.
#[test]
fn a_new_set_prunes_the_queue() {
    let db = db();
    let ((a, a_regular, _), (b, ..)) = (two_styles("Queue Fam 0A1"), two_styles("Queue Fam 0B1"));
    db.set_host_indexes(vec![("page".into(), a), ("page-2".into(), b)]).unwrap();
    draw(&db, "Queue Fam 0A1", "Regular");
    draw(&db, "Queue Fam 0B1", "Regular");
    let moved = host_index(&[("Queue Fam 0A1", &[IndexFile { path: "moved/Regular.ttf", bytes: &a_regular, italic: false, weight: 400 }])]);
    db.set_host_indexes(vec![("page".into(), moved)]).unwrap();
    assert!(db.take_face_requests(usize::MAX).is_empty(), "asked for again by type, not kept");
    draw(&db, "Queue Fam 0A1", "Regular");
    draw(&db, "Queue Fam 0B1", "Regular");
    let taken: Vec<(String, String)> = db.take_face_requests(usize::MAX).into_iter().map(|s| (s.family, s.urls[0].clone())).collect();
    assert_eq!(taken, [("Queue Fam 0A1".to_string(), "https://fonts.test/moved/Regular.ttf".to_string())]);
}

/// Each set replaces the one before (section 1.3): a face that failed is asked for again in a set
/// that still lists it; an index left out is gone, with what was asked of it.
#[test]
fn a_set_of_indexes_replaces_the_one_before() {
    let db = db();
    let ((one, ..), (two, ..)) = (two_styles("Set One Fam01"), two_styles("Set Two Fam01"));
    assert_eq!(
        db.set_host_indexes(vec![("page".into(), one.clone()), ("page-2".into(), two)]).ok(),
        Some(vec!["Set One Fam01".to_string(), "Set Two Fam01".to_string()])
    );
    draw(&db, "Set One Fam01", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Err("HTTP 503".into())), Settled::Refused(_)));
    draw(&db, "Set Two Fam01", "Regular");
    assert_eq!(db.set_host_indexes(vec![("page".into(), one)]).ok(), Some(vec!["Set One Fam01".to_string()]));
    assert!(!db.is_source("Set Two Fam01") && !db.family_list().iter().any(|f| f == "Set Two Fam01"), "left out: gone");
    assert_eq!(db.source_count(), 2, "one index's two files");
    let asked: Vec<String> = db.take_face_requests(usize::MAX).into_iter().map(|s| s.family).collect();
    assert!(asked.is_empty(), "the left-out family's request is gone: {asked:?}");
    draw(&db, "Set One Fam01", "Regular");
    assert_eq!(db.take_face_requests(usize::MAX).len(), 1, "the failed face is asked for again");
}

/// A set is taken whole or not at all; the indexes have a ceiling in files.
#[test]
fn a_bad_or_too_large_set_changes_nothing() {
    let db = db();
    let (good, ..) = two_styles("Whole Fam 001");
    let bad = String::from_utf8(two_styles("Whole Fam 002").0).unwrap().replace("https://", "http://").into_bytes();
    assert!(db.set_host_indexes(vec![("a".into(), good.clone()), ("b".into(), bad)]).is_err());
    assert!(db.set_host_indexes(vec![("bad id/".into(), good)]).is_err(), "an ID the font store refuses");
    assert!(!db.is_source("Whole Fam 001") && db.source_count() == 0);
    // Never fetched: tiny bytes, hashed once per file listed.
    let bytes = b"many".to_vec();
    let many = |n: usize| {
        let paths: Vec<String> = (0..n).map(|i| format!("m{}/{i}.ttf", i / 2000)).collect();
        let files: Vec<IndexFile<'_>> = paths.iter().map(|p| IndexFile { path: p, bytes: &bytes, italic: false, weight: 400 }).collect();
        let names: Vec<String> = (0..n.div_ceil(2000)).map(|i| format!("Many Fam {i}")).collect();
        let families: Vec<(&str, &[IndexFile<'_>])> = names.iter().zip(files.chunks(2000)).map(|(n, f)| (n.as_str(), f)).collect();
        host_index(&families)
    };
    assert!(db.set_host_indexes(vec![("a".into(), many(FontDb::MAX_SOURCES))]).is_ok());
    assert!(db.add_host_indexes(vec![("b".into(), many(1))]).is_err(), "one more file is refused");
    assert_eq!(db.source_count(), FontDb::MAX_SOURCES, "unchanged");
}

/// Every style a family lists is listed once by its letters and digits, and matching it exactly
/// gives back that name and the file its name finds.
#[test]
fn every_listed_style_finds_itself_and_its_file() {
    let db = db();
    let index = host_index(&[(
        "Every Fam 001",
        &[
            IndexFile { path: "e/A-Var.ttf", bytes: b"variable", italic: false, weight: 400 },
            IndexFile { path: "e/Bold.ttf", bytes: b"bold", italic: false, weight: 700 },
            IndexFile { path: "e/Italic.ttf", bytes: b"italic", italic: true, weight: 400 },
            IndexFile { path: "e/W6.ttf", bytes: b"w6", italic: false, weight: 650 },
        ],
    )]);
    let index = with_fields(index, "e/A-Var.ttf", r#""axes": [{"tag": "wght", "min": 300, "max": 500}]"#);
    let index = with_fields(index, "e/W6.ttf", r#""postscript": ["EveryFam001-W6"]"#);
    let family = craft_font_store::Index::from_host_bytes(&index, "page").unwrap().family("Every Fam 001").unwrap().clone();
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    let rows = db.style_rows("Every Fam 001");
    let mut names: Vec<String> = rows.iter().map(|r| norm(&r.name)).collect();
    let listed = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), listed, "{:?}", db.styles("Every Fam 001"));
    for r in &rows {
        let l = db.listed_style("Every Fam 001", &r.name, Fit::Exact).unwrap_or_else(|| panic!("{}", r.name));
        assert_eq!((l.style.as_str(), Some(l.origin)), (r.name.as_str(), r.file.clone().map(Origin::Host)));
        let found = family.face(&r.name).unwrap_or_else(|e| panic!("{}: {e}", r.name));
        assert_eq!(r.file.as_ref().map(|k| k.sha256.as_str()), Some(found.sha256.as_str()), "{}", r.name);
    }
}

/// A weight a variable file reaches without a row (`550`) is no style exactly, but type at it asks
/// for that file; the closest style to a CSS weight is by that weight.
#[test]
fn an_unnamed_weight_of_a_variable_file_fits_by_weight_and_fetches_its_file() {
    let db = db();
    let index = host_index(&[("Var Exact 001", &[IndexFile { path: "v/Var.ttf", bytes: b"variable", italic: false, weight: 400 }])]);
    let index = with_fields(index, "v/Var.ttf", r#""axes": [{"tag": "wght", "min": 300, "max": 700}]"#);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert_eq!(db.listed_style("Var Exact 001", "550", Fit::Exact), None);
    assert_eq!(db.listed_style("Var Exact 001", "600", Fit::Exact).map(|l| l.style).as_deref(), Some("SemiBold"));
    assert_eq!(db.listed_style("Var Exact 001", "580", Fit::Closest).map(|l| l.style).as_deref(), Some("SemiBold"));
    assert!(db.take_face_requests(usize::MAX).is_empty(), "fitting fetches nothing");
    draw(&db, "Var Exact 001", "550");
    assert_eq!(db.take_face_requests(usize::MAX).iter().map(|s| s.file.path.as_str()).collect::<Vec<_>>(), ["v/Var.ttf"]);
}

/// The closest style weighs slant as find() does: Bold Italic of a family with Bold and Italic is
/// Bold; ties go to the listed order, whatever loaded first.
#[test]
fn the_closest_style_weighs_slant_and_breaks_ties_in_the_listed_order() {
    let db = db();
    let index = host_index(&[(
        "Closest Fam 1",
        &[
            IndexFile { path: "c/Bold.ttf", bytes: b"bold", italic: false, weight: 700 },
            IndexFile { path: "c/Italic.ttf", bytes: b"italic", italic: true, weight: 400 },
        ],
    )]);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert_eq!(db.listed_style("Closest Fam 1", "Bold Italic", Fit::Closest).map(|l| l.style).as_deref(), Some("Bold"));
    assert_eq!(db.listed_style("Closest Fam 1", "Bold Italic", Fit::Exact), None);
    assert!(db.add_font(face("Tie Order 001", "Semibold", 600)) > 0);
    assert!(db.add_font(face("Tie Order 001", "Regular", 400)) > 0);
    assert_eq!(db.listed_style("Tie Order 001", "Medium", Fit::Closest).map(|l| l.style).as_deref(), Some("Regular"));
}

/// A tie in weight and slant goes to the style named by them alone: Book of a family with Condensed
/// and Regular at 400 is Regular, though Condensed sorts first.
#[test]
fn a_tie_goes_to_the_style_of_normal_width() {
    let db = db();
    assert!(db.add_font(face("Width Tie 01", "Condensed", 400)) > 0);
    assert!(db.add_font(face("Width Tie 01", "Regular", 400)) > 0);
    assert_eq!(db.listed_style("Width Tie 01", "Book", Fit::Closest).map(|l| l.style).as_deref(), Some("Regular"));
}

/// A style a loaded face has is that face's, so it asks for nothing, and a style keeps the index's
/// spelling before and after its face loads.
#[test]
fn an_installed_style_asks_for_nothing_and_keeps_its_spelling() {
    let db = db();
    let (regular, semibold) = (face("Spell Fam 001", "Regular", 400), face("Spell Fam 001", "Semibold", 600));
    let index = host_index(&[(
        "Spell Fam 001",
        &[
            IndexFile { path: "s/Regular.ttf", bytes: &regular, italic: false, weight: 400 },
            IndexFile { path: "s/SemiBold.ttf", bytes: &semibold, italic: false, weight: 600 },
        ],
    )]);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert!(db.add_font(regular) > 0);
    draw(&db, "Spell Fam 001", "Regular");
    assert!(db.take_face_requests(usize::MAX).is_empty(), "nothing to fetch");
    assert!(db.styles("Spell Fam 001").contains(&"SemiBold".to_string()), "the index's spelling");
    draw(&db, "Spell Fam 001", "SemiBold");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Ok(semibold)), Settled::Added(_)));
    let styles = db.styles("Spell Fam 001");
    assert_eq!(styles.iter().filter(|s| norm(s) == "semibold").collect::<Vec<_>>(), ["SemiBold"], "{styles:?}");
}

/// A style an installed face has is fetched from no host, whatever name type spells it by
/// (RFC-0034 section 2.2): the installed Bold has the style `700`, the name that finds the index's
/// Bold file by its weight, and a style it has no face of is still asked for.
#[test]
fn a_style_an_installed_face_has_is_not_asked_for_by_another_name() {
    let db = db();
    let family = "Bold Fam 0001";
    let (index, ..) = two_styles(family);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert!(db.add_font(face(family, "Bold", 700)) > 0);
    draw(&db, family, "700");
    assert!(db.take_face_requests(usize::MAX).is_empty(), "the installed face has the style by another name");
    draw(&db, family, "Regular");
    assert_eq!(db.take_face_requests(usize::MAX).len(), 1, "a style it has no face of is still asked for");
}

/// A PostScript name a host's index lists exactly names that face, in the index that owns its
/// family only; the default instance of a variable file's bare name; nothing for a near name.
#[test]
fn a_postscript_name_an_index_lists_names_its_face() {
    let db = db();
    let (first, ..) = two_styles("Postscr Fam01");
    let first = with_fields(first, "f/Bold.ttf", r#""postscript": ["PostscrFam01-Bold"]"#);
    let var = host_index(&[("Var Ps Fam 01", &[IndexFile { path: "v/Var.ttf", bytes: b"variable", italic: false, weight: 400 }])]);
    let var = with_fields(var, "v/Var.ttf", r#""axes": [{"tag": "wght", "min": 100, "max": 900}], "postscript": ["VarPsFam01"]"#);
    let second = host_index(&[("Postscr Fam01", &[IndexFile { path: "o/Bold.ttf", bytes: b"bold", italic: false, weight: 700 }])]);
    let second = with_fields(second, "o/Bold.ttf", r#""postscript": ["PostscrFam01-Heavy"]"#);
    let families = db.set_host_indexes(vec![("page".into(), first), ("page-2".into(), var), ("page-3".into(), second)]);
    assert_eq!(families.ok(), Some(vec!["Postscr Fam01".to_string(), "Var Ps Fam 01".to_string()]), "a family two indexes list counts once");
    assert_eq!(db.host_postscript("PostscrFam01-Bold").map(|l| l.style).as_deref(), Some("Bold"));
    assert_eq!(db.host_postscript("VarPsFam01").map(|l| l.style).as_deref(), Some("Regular"));
    assert_eq!(db.host_postscript("postscrfam01-bold"), None, "exactly, case and all");
    assert_eq!(db.host_postscript("PostscrFam01-Heavy"), None, "an index that doesn't own the family");
}

/// A face that failed is offered for Activate by any name of its family, as type set in it asked for
/// it: a document naming the family without its spaces gets Activate, and Activate asks again.
#[test]
fn a_failed_face_is_activated_by_any_name_of_its_family() {
    let db = db();
    let (index, regular, _) = two_styles("Alias Fam 01");
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Alias Fam 01", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Ok(regular)), Settled::Added(_)), "a face loaded: the family answers to its other names");
    draw(&db, "AliasFam01", "Bold");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Err("HTTP 503".into())), Settled::Refused(_)));
    assert_eq!(db.host_face_state("AliasFam01", "Bold"), Some(SourceState::Failed));
    assert!(db.failed_source("AliasFam01", "Bold").is_some(), "offered for Activate");
    assert!(db.activate_source("AliasFam01", "Bold"), "and Activate asks again");
    assert_eq!(db.take_face_requests(usize::MAX).iter().map(|s| s.file.weight).collect::<Vec<_>>(), [700]);
}

/// A face whose own family name is spelled apart from its index's by spaces and case (`Saira
/// ExtraCondensed` for `Saira Extra Condensed`) passes its check, as the font store's `verify_face`
/// matches names, and once it loads the family is still the index's under either spelling: its
/// other styles are asked for, one that fails is offered for Activate, its styles are listed once,
/// and the pickers list the family once.
#[test]
fn a_face_spelled_apart_from_its_index_is_still_the_index_s() {
    let db = db();
    let (listed, own) = ("Spaced Fam Ab 01", "Spaced FamAb01");
    let (regular, bold) = (face(own, "Regular", 400), face(own, "Bold", 700));
    let index = host_index(&[(
        listed,
        &[
            IndexFile { path: "s/Regular.ttf", bytes: &regular, italic: false, weight: 400 },
            IndexFile { path: "s/Bold.ttf", bytes: &bold, italic: false, weight: 700 },
        ],
    )]);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, listed, "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(matches!(db.settle(&src, Ok(regular)), Settled::Added(_)), "it passes its check");
    assert!(db.has_family(own), "loaded under its own spelling");
    for family in [listed, own] {
        assert_eq!(db.styles(family), ["Regular", "Bold"], "{family}: its index's styles too");
        assert!(db.listed_style(family, "Bold", Fit::Exact).is_some_and(|l| matches!(l.origin, Origin::Host(_))), "{family}");
    }
    draw(&db, listed, "Bold");
    let asked = db.take_face_requests(usize::MAX);
    assert_eq!(asked.iter().map(|s| s.file.weight).collect::<Vec<_>>(), [700], "its other style is asked for");
    assert!(matches!(db.settle(&asked[0], Err("HTTP 503".into())), Settled::Refused(_)));
    assert_eq!(db.host_face_state(own, "Bold"), Some(SourceState::Failed));
    assert!(db.failed_source(listed, "Bold").is_some_and(|k| k.is_of(own)), "offered for Activate");
    assert!(db.activate_source(own, "Bold"), "and Activate asks again");
    assert_eq!(db.take_face_requests(usize::MAX).len(), 1);
    let once = |list: &[String]| list.iter().filter(|f| norm(f) == norm(listed)).count();
    assert_eq!(once(&db.family_list()), 1, "listed once");
    assert_eq!(once(&db.served_families()), 0, "no served row beside the family that loaded");
}

/// A style an installed or bundled family has keeps that face's spelling when a host's index lists
/// the family too under another (`Semibold`, not the index's `SemiBold`): text set in it stores it
/// and a style field matches it exactly.
#[test]
fn an_installed_family_s_style_keeps_its_own_spelling_beside_an_index() {
    let db = db();
    let index = host_index(&[("Source Sans 3", &[IndexFile { path: "s/SemiBold.ttf", bytes: b"semibold", italic: false, weight: 600 }])]);
    let index = with_fields(index, "s/SemiBold.ttf", r#""names": ["SemiBold"]"#);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    let styles = db.styles("Source Sans 3");
    assert_eq!(styles.iter().filter(|s| norm(s) == "semibold").collect::<Vec<_>>(), ["Semibold"], "{styles:?}");
    assert_eq!(db.listed_style("Source Sans 3", "SemiBold", Fit::Exact).map(|l| l.style).as_deref(), Some("Semibold"));
    assert!(db.take_face_requests(usize::MAX).is_empty(), "nothing to fetch");
}

/// A face whose file passes the font store's checks but in which the database can read no face is
/// refused: it adds nothing, isn't loaded, and Missing Fonts offers Activate for it.
#[test]
fn a_checked_face_the_database_cannot_read_is_refused() {
    let db = db();
    let (index, regular, _) = two_styles("Unread Fam 01");
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Unread Fam 01", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    UNREADABLE.with(|u| u.set(true));
    let settled = db.settle(&src, Ok(regular));
    UNREADABLE.with(|u| u.set(false));
    assert!(matches!(settled, Settled::Refused(_)), "{settled:?}");
    assert_eq!(db.host_face_state("Unread Fam 01", "Regular"), Some(SourceState::Failed));
    assert!(db.failed_source("Unread Fam 01", "Regular").is_some(), "offered for Activate");
    assert!(!db.has_family("Unread Fam 01"), "nothing added");
}

/// A face that fails, and Activate asking for it again, change no font: type isn't laid out again
/// and the family lists stay ([`FontDb::generation`] holds); only [`FontDb::host_generation`] moves,
/// for what shows the faces' states.
#[test]
fn a_failure_or_activate_changes_no_font() {
    let db = db();
    let (index, ..) = two_styles("Narrow Fam 01");
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Narrow Fam 01", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    let (fonts, host) = (db.generation(), db.host_generation());
    assert!(matches!(db.settle(&src, Err("HTTP 503".into())), Settled::Refused(_)));
    assert!(db.activate_source("Narrow Fam 01", "Regular"));
    assert_eq!(db.generation(), fonts, "no font changed");
    assert_ne!(db.host_generation(), host, "the face's state changed");
}

/// A PostScript name an index lists under a family another index owns doesn't hide the face of
/// that name in the index that owns its family.
#[test]
fn a_postscript_name_is_found_in_the_index_that_owns_its_family() {
    let db = db();
    // The first index owns `Shadow Ps Fam2`; the second lists the name under that family, so it
    // doesn't own it there; the third owns the family the name is a face of.
    let (owner, ..) = two_styles("Owned Ps Fam2");
    let owner = with_fields(owner, "f/Bold.ttf", r#""postscript": ["OwnedPsFam2-Bold"]"#);
    let first = host_index(&[("Shadow Ps Fam2", &[IndexFile { path: "x/Bold.ttf", bytes: b"shadow", italic: false, weight: 700 }])]);
    let first = with_fields(first, "x/Bold.ttf", r#""postscript": ["OwnedPsFam2-Bold"]"#);
    let second = host_index(&[("Shadow Ps Fam2", &[IndexFile { path: "y/Bold.ttf", bytes: b"owner of shadow", italic: false, weight: 700 }])]);
    db.set_host_indexes(vec![("page".into(), second), ("page-2".into(), first), ("page-3".into(), owner)]).unwrap();
    let found = db.host_postscript("OwnedPsFam2-Bold");
    assert_eq!(found.map(|l| (l.family, l.style)), Some(("Owned Ps Fam2".to_string(), "Bold".to_string())));
}

/// A fetch is wanted while an index lists its face and its take is the face's: not once the host's
/// newer set leaves the face out (the host stops it), nor once Activate takes the face again.
#[test]
fn a_fetch_is_current_until_its_face_is_left_out_or_taken_again() {
    let db = db();
    let (index, ..) = two_styles("Current Fam 1");
    db.set_host_indexes(vec![("page".into(), index.clone())]).unwrap();
    draw(&db, "Current Fam 1", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    assert!(db.is_current_fetch(&src), "being fetched");
    assert!(matches!(db.settle(&src, Err("HTTP 503".into())), Settled::Refused(_)));
    assert!(!db.is_current_fetch(&src), "ended");
    assert!(db.activate_source("Current Fam 1", "Regular"));
    let again = db.take_face_requests(usize::MAX).remove(0);
    assert!(db.is_current_fetch(&again) && !db.is_current_fetch(&src), "only the latest take");
    let (other, ..) = two_styles("Current Fam 2");
    db.set_host_indexes(vec![("page".into(), other)]).unwrap();
    assert!(!db.is_current_fetch(&again), "the newer set doesn't list it");
}

/// Why a face the database can't read is refused is a fixed English phrase, which the interface
/// shows in its language.
#[test]
fn an_unreadable_face_is_refused_with_the_fixed_reason() {
    let db = db();
    let (index, regular, _) = two_styles("Unread Fam 02");
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    draw(&db, "Unread Fam 02", "Regular");
    let src = db.take_face_requests(usize::MAX).remove(0);
    UNREADABLE.with(|u| u.set(true));
    let settled = db.settle(&src, Ok(regular));
    UNREADABLE.with(|u| u.set(false));
    assert_eq!(settled, Settled::Refused(Refusal::Unreadable));
}

/// A static file whose weight has no CSS name (450) is listed by the name it gives itself
/// (`Weight 450`, as format 1.3 carries it), so a document's style of that name is a style of the
/// family, before its face has arrived and after.
#[test]
fn a_static_file_at_a_weight_with_no_css_name_is_listed_by_its_own_name() {
    let db = db();
    let bytes = face("Slab Names 450", "Weight 450", 450);
    let index = host_index(&[("Slab Names 450", &[IndexFile { path: "s/Slab450.ttf", bytes: &bytes, italic: false, weight: 450 }])]);
    let index = with_fields(index, "s/Slab450.ttf", r#""names": ["Weight 450"], "postscript": ["SlabNames450-Weight450"]"#);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert_eq!(db.styles("Slab Names 450"), ["Weight 450"]);
    assert_eq!(db.listed_style("Slab Names 450", "Weight 450", Fit::Exact).map(|l| (l.style, l.weight)), Some(("Weight 450".into(), 450.0)));
    draw(&db, "Slab Names 450", "Weight 450");
    let asked = db.take_face_requests(usize::MAX);
    assert_eq!(asked.len(), 1, "type at that style asks for its file");
    let settled = db.settle(&asked[0], Ok(bytes));
    assert!(matches!(settled, Settled::Added(n) if n > 0), "{settled:?}");
    assert!(db.styles("Slab Names 450").iter().any(|s| s == "Weight 450"), "{:?}", db.styles("Slab Names 450"));
}

/// A variable file is asked for by the weight type names, though an installed or bundled face has another
/// weight of the family; the weight that face has is its own to draw, by any name of it.
#[test]
fn a_variable_file_is_asked_for_beside_an_own_face_of_another_weight() {
    let db = db();
    let regular = face("Var Beside 01", "Regular", 400);
    let index = host_index(&[("Var Beside 01", &[IndexFile { path: "v/Var.ttf", bytes: b"variable", italic: false, weight: 400 }])]);
    let index = with_fields(index, "v/Var.ttf", r#""axes": [{"tag": "wght", "min": 100, "max": 900}]"#);
    db.set_host_indexes(vec![("page".into(), index)]).unwrap();
    assert!(db.add_font(regular) > 0);
    for own in ["Regular", "400"] {
        draw(&db, "Var Beside 01", own);
        assert!(db.take_face_requests(usize::MAX).is_empty(), "{own}: the face added has it");
    }
    draw(&db, "Var Beside 01", "Bold");
    let asked = db.take_face_requests(usize::MAX);
    assert_eq!(asked.iter().map(|r| (r.file.path.as_str(), r.style.as_str())).collect::<Vec<_>>(), [("v/Var.ttf", "Bold")]);
}

#[test]
fn seeded_host_faces_follow_the_current_index_and_layout() {
    let families = ["Sample Fam A", "Sample Fam B"];
    let files = families.map(two_styles);
    let text = families.map(|family| {
        crate::TextObject::point(
            craft_geom::Point::ZERO,
            "Map",
            vectorcraft_doc::CharStyle { font_family: family.into(), font_style: "Regular".into(), ..Default::default() },
        )
    });
    for seed in 1..=24_u64 {
        let db = db();
        let mut random = seed;
        let mut listed = [false; 2];
        let mut installed = [false; 2];
        let mut failed = [false; 2];
        // Track each request by the step it left, independently of the database's take numbers.
        let mut waiting = [None; 2];
        let mut sent: Vec<(usize, usize, FaceRequest)> = Vec::new();
        for step in 0..32 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let n = (random >> 32) as usize;
            let i = n % 2;
            match n / 2 % 9 {
                0..=2 => {
                    listed = [n & 32 != 0, n & 64 != 0];
                    let indexes = (0..2).filter(|&j| listed[j]).map(|j| (format!("index{j}"), files[j].0.clone())).collect();
                    db.set_host_indexes(indexes).unwrap();
                    waiting = [None; 2];
                    failed = [false; 2];
                }
                3 => assert!(db.set_host_indexes(vec![("bad".into(), vec![0])]).is_err()),
                4 => assert_eq!(db.activate_source(families[i], "Regular"), std::mem::take(&mut failed[i])),
                _ if !sent.is_empty() => {
                    let j = n / 128 % sent.len();
                    let (k, when, req) = sent.swap_remove(j);
                    let current = waiting[k] == Some(when);
                    // A superseded fetch may finish before the abort gets to it.
                    let reply = match n / 2 % 9 {
                        5 => Err("aborted".into()),
                        6 => Ok(files[1 - k].1.clone()),
                        _ => Ok(files[k].1.clone()),
                    };
                    let valid = reply.as_ref() == Ok(&files[k].1);
                    let result = db.settle(&req, reply);
                    if valid && listed[k] && !installed[k] {
                        assert!(matches!(result, Settled::Added(_)));
                        installed[k] = true;
                        failed[k] = false;
                        waiting[k] = None;
                    } else if current {
                        assert!(matches!(result, Settled::Refused(_)));
                        failed[k] = true;
                        waiting[k] = None;
                    } else {
                        assert_eq!(result, Settled::Stale);
                    }
                }
                _ => {}
            }
            let lines = text.each_ref().map(|t| crate::layout(&db, t));
            let mut requests_for = [None, None];
            for request in db.take_face_requests(usize::MAX) {
                let k = families.iter().position(|f| *f == request.family).unwrap();
                assert!(requests_for[k].replace(request).is_none());
            }
            for (k, family) in families.iter().enumerate() {
                let line = &lines[k];
                let face = db.face(family, "Regular").unwrap();
                assert_eq!(face.family == *family, installed[k], "{seed}/{step}");
                assert!(!line.glyphs.is_empty() && line.glyphs.iter().all(|g| g.font_id == face.id()));
                let pending = listed[k] && !installed[k] && !failed[k];
                assert_eq!(db.failed_source(family, "Regular").is_some(), failed[k]);
                assert_eq!(db.is_pending_source(family, "Regular"), pending);
                let request = requests_for[k].take();
                assert_eq!(request.is_some(), pending && waiting[k].is_none(), "{seed}/{step}");
                if let Some(req) = request {
                    assert_eq!(req.family, *family);
                    waiting[k] = Some(step);
                    sent.push((k, step, req));
                }
                assert_eq!(waiting[k].is_some(), pending);
            }
            for (k, when, request) in &sent {
                assert_eq!(db.is_current_fetch(request), waiting[*k] == Some(*when));
            }
        }
    }
}
