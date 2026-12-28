//! The font menus list the installed fonts without asking for them (#36).

use serde_json::json;
use vectorcraft_engine::Session;
use vectorcraft_text::FontDb;
use vectorcraft_text::test_fonts::{multilingual_font, steady_fonts};

use crate::i18n::{Lang, LangExt as _};
use crate::{VectorcraftApp, menus};

/// With Show Font Names in English off, Type › Font labels a family named in several languages in
/// the interface language, and is built again when that language changes.
#[test]
fn type_font_menu_names_a_family_in_the_interface_language() {
    let font = multilingual_font(&[
        (0x0409, 1, "Menu Tongues"),
        (0x0409, 2, "Regular"),
        (0x0409, 6, "MenuTongues-Regular"),
        (0x0411, 1, "項目書体"),
        (0x0804, 1, "菜单字体"),
        (0x0404, 1, "選單字體"),
    ]);
    FontDb::global().add_font(font.expect("the test font builds"));
    let _steady = steady_fonts(FontDb::global());
    let mut app = VectorcraftApp::new(Session::new(), Default::default());
    let label = |app: &VectorcraftApp, code: &str| {
        let lang = Lang::all().find(|l| l.code() == code).expect("an offered language");
        crate::i18n::in_language(lang, || {
            menus::menu_entries(app).into_iter().find(|e| e.path == ["Type", "Font"] && e.params == json!({"font": "Menu Tongues"})).map(|e| e.label)
        })
    };
    assert_eq!(label(&app, "ja").as_deref(), Some("Menu Tongues"), "English names are the default");
    app.session.prefs.font_names_in_english = false;
    for (code, expected) in [("ja", "項目書体"), ("zh-hans", "菜单字体"), ("zh-hant", "選單字體")] {
        assert_eq!(label(&app, code).as_deref(), Some(expected), "{code}");
    }
}

/// Type › Font lists a host's family no face of which has arrived, by name among the others, as the
/// font pickers and `text.fontList` do (RFC-0034 section 2.3), and listing it fetches nothing.
#[test]
fn type_font_menu_lists_a_host_family_not_loaded() {
    use vectorcraft_text::test_fonts::{IndexFile, add_host_index, host_index};
    const FAMILY: &str = "Menu Hostfam 01";
    let mut app = VectorcraftApp::new(Session::new(), Default::default());
    FontDb::global().family_list();
    app.run("file.new", json!({})).unwrap();
    let index = host_index(&[(FAMILY, &[IndexFile { path: "m/Regular.ttf", bytes: b"never fetched", italic: false, weight: 400 }])]);
    let _index = add_host_index("type-font-menu", index).unwrap();
    let labels: Vec<String> = menus::menu_entries(&app).into_iter().filter(|e| e.path == ["Type", "Font"]).map(|e| e.label).collect();
    assert!(labels.iter().any(|l| l == FAMILY), "{labels:?}");
    let mut sorted = labels.clone();
    let composites = FontDb::global().composite_font_names().len();
    sorted[composites..].sort_by_key(|l| l.to_lowercase());
    assert_eq!(labels, sorted, "by name among the others");
    assert!(FontDb::global().take_face_requests_of(FAMILY).is_empty(), "listing fetches nothing");
}
