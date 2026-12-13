//! A host page's badges on artboards (`vectorcraft:artboardBadges`, host-only).

use serde_json::json;
use vectorcraft_engine::Session;

use super::taskbar::on_canvas;
use crate::host_badges::{HostBadge, placed, set_badges};
use crate::{Services, VectorcraftApp};

fn badge(artboard: u32) -> HostBadge {
    HostBadge { artboard, icon: Some("sparkles".into()), tooltip: "Waiting for an Agent".into() }
}

fn app() -> (VectorcraftApp, u32) {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let artboard = app.session.active().unwrap().doc.artboards[0].id;
    (app, artboard)
}

/// How many badges the canvas draws now.
fn drawn(app: &mut VectorcraftApp) -> usize {
    on_canvas(app, |rig| {
        rig.fx.settle();
        let app = rig.app();
        placed(&app, &app.canvas_view().expect("the canvas laid out")).len()
    })
}

/// Each message is the whole set, and the document is left as it was.
#[test]
fn badges_replace_the_last_ones_and_are_not_the_documents() {
    let (mut app, artboard) = app();
    let before = app.session.active().unwrap().revision;
    set_badges(&mut app, None, vec![badge(artboard), badge(artboard + 1000)]).unwrap();
    assert_eq!(drawn(&mut app), 1, "the artboard the document hasn't got has none");
    set_badges(&mut app, None, vec![]).unwrap();
    assert_eq!(drawn(&mut app), 0);
    assert_eq!(app.session.active().unwrap().revision, before);
}

/// Another document has artboards of the same ids: the badges are drawn on neither it nor a
/// document opened after theirs is closed, and come back with their own.
#[test]
fn badges_stay_with_the_document_they_were_put_on() {
    let (mut app, artboard) = app();
    set_badges(&mut app, None, vec![badge(artboard)]).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.artboards[0].id, artboard, "the same id in the other document");
    assert_eq!(drawn(&mut app), 0);
    app.run("file.close", json!({"discard": true})).unwrap();
    assert_eq!(drawn(&mut app), 1);
    app.run("file.close", json!({"discard": true})).unwrap();
    assert!(set_badges(&mut app, None, vec![badge(artboard)]).unwrap_err().contains("needs a document open"));
    assert!(set_badges(&mut app, None, vec![]).is_ok(), "taken away with none open");
}

/// The page names the document it read the badges for, so one brought in front meanwhile gets
/// none of them; a uid no open document has is refused and changes nothing.
#[test]
fn badges_go_to_the_document_the_page_names() {
    let (mut app, artboard) = app();
    let uid = app.session.active().unwrap().uid;
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    set_badges(&mut app, Some(uid), vec![badge(artboard)]).unwrap();
    assert_eq!(drawn(&mut app), 0, "not on the document in front");
    app.run("file.close", json!({"discard": true})).unwrap();
    assert_eq!(drawn(&mut app), 1, "on the one named");
    assert!(set_badges(&mut app, Some(uid + 1000), vec![badge(artboard)]).unwrap_err().contains("no open document"));
    assert_eq!(drawn(&mut app), 1);
    app.run("file.close", json!({"discard": true})).unwrap();
    assert!(set_badges(&mut app, Some(uid), vec![]).is_ok(), "taken away though its document is gone");
}

/// A press on a badge is the tool's: the object under it is selected.
#[test]
fn a_press_on_a_badge_reaches_the_tool() {
    let (mut app, artboard) = app();
    let under = app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].as_u64().unwrap();
    app.run("paint.setFill", json!({"ids": [under], "color": "#336699"})).unwrap();
    app.run("select.none", json!({})).unwrap();
    app.run("tool.select", json!({"tool": "selection"})).unwrap();
    set_badges(&mut app, None, vec![badge(artboard)]).unwrap();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        let at = {
            let app = rig.app();
            placed(&app, &app.canvas_view().unwrap())[0].0.center()
        };
        rig.fx.click_at(at);
        rig.run_fired();
    });
    assert_eq!(app.session.active().unwrap().selection.objects.first().map(|id| id.0), Some(under));
}

/// The pointer resting on a badge shows its tooltip; in Presentation Mode there is no badge.
#[test]
fn a_rest_on_a_badge_shows_its_tooltip() {
    for presenting in [false, true] {
        let (mut app, artboard) = app();
        set_badges(&mut app, None, vec![badge(artboard)]).unwrap();
        app.ui.screen_mode = if presenting { 3 } else { 0 };
        on_canvas(&mut app, |rig| {
            rig.fx.settle();
            let at = {
                let app = rig.app();
                placed(&app, &app.canvas_view().unwrap())[0].0.center()
            };
            let says = |rig: &super::taskbar::Rig| rig.fx.texts().iter().any(|t| t.text == "Waiting for an Agent");
            rig.fx.frame(vec![egui::Event::PointerMoved(at)]);
            assert!(!says(rig), "not before the pointer rests");
            rig.fx.advance(2.0).idle(3);
            assert_eq!(says(rig), !presenting);
        });
    }
}
