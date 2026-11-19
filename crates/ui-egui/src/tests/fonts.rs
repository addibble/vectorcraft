//! The font menus list the installed fonts without asking for them (#36).

use serde_json::json;
use vectorcraft_engine::Session;
use vectorcraft_text::{FontDb, system_font_dirs};

use crate::{VectorcraftApp, menus};

#[test]
fn type_font_menu_lists_every_available_family() {
    let mut app = VectorcraftApp::new(Session::new(), Default::default());
    // The app starts the installed fonts' scan, and until it ends Type › Font lists only the
    // loaded fonts (#5483). The scan changes the generation a moment before it counts as done, so
    // a read in between sees the old list under the new generation: wait for it to end first.
    FontDb::global().family_list();
    app.run("file.new", json!({})).unwrap();
    let fonts = |app: &VectorcraftApp| -> Vec<String> {
        menus::menu_entries(app).into_iter().filter(|e| e.path == ["Type", "Font"]).map(|e| e.label).collect()
    };
    let installed = FontDb::with_font_dirs(system_font_dirs());
    installed.load_system_fonts();
    // A test running alongside can add a font (and the installed fonts' scan can end), and the menu
    // is then built again: judge a run in which the fonts held still.
    for _ in 0..20 {
        let generation = FontDb::global().generation();
        let labels = fonts(&app);
        let listed = FontDb::global().menu_family_list();
        // The menu is built every frame, from a list built once.
        let again = fonts(&app);
        if FontDb::global().generation() != generation {
            continue;
        }
        assert_eq!(labels, *listed);
        let missing: Vec<String> = installed.menu_family_list().iter().filter(|f| !labels.contains(f)).cloned().collect();
        assert!(missing.is_empty(), "installed but not in Type › Font: {missing:?}");
        assert_eq!(again, labels);
        return;
    }
    panic!("the fonts kept changing");
}

/// Type › Font lists a host's family no face of which has arrived, by name among the others, as the
/// font pickers and `text.fontList` do (RFC-0034 section 2.3; review round 6), and listing it
/// fetches nothing.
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
    assert!(FontDb::global().take_source_requests_of(FAMILY).is_empty(), "listing fetches nothing");
}
