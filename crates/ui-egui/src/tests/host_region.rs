//! A host page's region on an image (`vectorcraft:region`, host-only) and its tinted masks
//! (`vectorcraft:masks`): drawn through the image's placement, dragged by the box's inside and
//! corners before the tool, and handed back to the page on release.

use craft::behavior::CanvasView;
use craft_geom::Point;
use egui::{Key, Modifiers, Pos2, pos2, vec2};
use serde_json::json;
use vectorcraft_engine::Session;

use super::taskbar::on_canvas;
use crate::host_region::{box_on_screen, clear_masks, clear_region, dragged, mask_tints, set_masks, set_region, tints_shown};
use crate::{Services, VectorcraftApp};

fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut b = vec![];
    image::RgbaImage::from_pixel(w, h, image::Rgba(rgba)).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
    b
}

/// A document with one 200 × 100 picture at (100, 100) selected with the Selection tool, its
/// region marked editable on its middle half.
fn picture_with_region() -> (VectorcraftApp, u64) {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let picture = png(200, 100, [90, 120, 200, 255]);
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&picture), "link": false, "at": [200, 150]}))
        .unwrap();
    let image = app.session.active().unwrap().selection.objects[0].0;
    app.run("tool.select", json!({"tool": "selection"})).unwrap();
    set_region(&mut app, image, [0.25, 0.25, 0.75, 0.75], Some(&png(4, 2, [255, 0, 0, 128])), true).unwrap();
    (app, image)
}

/// The view the canvas drew last.
fn drawn(app: &VectorcraftApp) -> CanvasView {
    app.canvas_view().expect("the canvas laid out")
}

fn middle(q: [Pos2; 4]) -> Pos2 {
    pos2((q[0].x + q[2].x) / 2.0, (q[0].y + q[2].y) / 2.0)
}

/// An 800 × 600 view of the document's middle at `zoom`.
fn fixed(zoom: f64) -> CanvasView {
    CanvasView::new(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), Point::new(200.0, 150.0), zoom)
}

/// The box follows the image: moved, turned, and the view zoomed, with nothing asked of the page.
#[test]
fn the_region_follows_the_image_and_the_view() {
    let (mut app, image) = picture_with_region();
    let before = box_on_screen(&app, &fixed(1.0)).unwrap();
    // The image is 200 × 100 at (100, 100): its middle half is (150, 125) to (250, 175).
    assert!((before[0].x - (400.0 - 50.0)).abs() < 0.5 && (before[0].y - (300.0 - 25.0)).abs() < 0.5, "{before:?}");
    app.run("select.set", json!({"ids": [image]})).unwrap();
    app.run("object.move", json!({"ids": [image], "dx": 30, "dy": -10})).unwrap();
    let moved = box_on_screen(&app, &fixed(1.0)).unwrap();
    assert!((moved[0].x - before[0].x - 30.0).abs() < 0.5 && (moved[0].y - before[0].y + 10.0).abs() < 0.5, "{moved:?}");
    app.run("object.rotate", json!({"ids": [image], "angle": 90})).unwrap();
    let turned = box_on_screen(&app, &fixed(1.0)).unwrap();
    let (w, h) = ((turned[1].x - turned[0].x).abs(), (turned[1].y - turned[0].y).abs());
    assert!(w < 0.5 && (h - 100.0).abs() < 0.5, "the box's top edge turned upright: {turned:?}");
    let zoomed = box_on_screen(&app, &fixed(2.0)).unwrap();
    assert!((zoomed[0].distance(zoomed[2]) - 2.0 * turned[0].distance(turned[2])).abs() < 0.5);
}

/// A corner is taken within its grip, never past a quarter of the box's shorter side: a small box,
/// seen zoomed out, is moved by its middle.
#[test]
fn a_small_box_is_moved_by_its_middle() {
    use crate::host_region::grip_corner;
    let big = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 80.0), pos2(0.0, 80.0)];
    assert_eq!(grip_corner(&big, pos2(96.0, 76.0)), Some(2));
    assert_eq!(grip_corner(&big, pos2(50.0, 40.0)), None);
    let small = [pos2(0.0, 0.0), pos2(12.0, 0.0), pos2(12.0, 12.0), pos2(0.0, 12.0)];
    assert_eq!(grip_corner(&small, pos2(6.0, 6.0)), None, "its middle moves it");
    assert_eq!(grip_corner(&small, pos2(11.0, 11.0)), Some(2));
}

/// Dragging moves the box, a corner resizes it, kept inside the image and at least 5% of it.
#[test]
fn the_box_keeps_inside_the_image_and_to_its_smallest() {
    let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
    let start = [0.25, 0.25, 0.75, 0.75];
    let from = Point::new(0.5, 0.5);
    assert!(near(dragged(start, from, Point::new(0.6, 0.4), None), [0.35, 0.15, 0.85, 0.65]));
    assert!(near(dragged(start, from, Point::new(2.0, -2.0), None), [0.5, 0.0, 1.0, 0.5]), "kept inside");
    let r = dragged(start, Point::new(0.75, 0.75), Point::new(0.0, 0.0), Some(2));
    assert!(near(r, [0.25, 0.25, 0.3, 0.3]), "never under 5%: {r:?}");
    assert!(near(dragged(start, Point::new(0.25, 0.25), Point::new(-1.0, -1.0), Some(0)), [0.0, 0.0, 0.75, 0.75]));
}

/// A box brought to its smallest height rounds under 5% of the image (0.5 − 0.45 is
/// 0.04999999999999999); moved to the image's top edge and taken by a top corner, it is neither a
/// panic (`f64::clamp` with its bounds crossed) nor kept under 5%.
#[test]
fn a_box_at_its_smallest_by_rounding_is_still_dragged() {
    // At least 5%, as near as f64 says it: 0.5 - 0.45 can't be exactly 0.05.
    let smallest = |len: f64| len >= crate::host_region::MIN_SHARE - 1e-12;
    let start = [0.2, 0.2, 0.8, 0.5];
    // The top-left corner down past the bottom: the top stops at the bottom less 5%.
    let r = dragged(start, Point::new(0.2, 0.2), Point::new(0.2, 0.9), Some(0));
    // Moved by its inside up to the top edge.
    let r = dragged(r, Point::new(0.5, 0.47), Point::new(0.5, 0.0), None);
    assert!(r[1] == 0.0, "at the top: {r:?}");
    for corner in [0, 1] {
        let got = dragged(r, Point::new(r[corner % 2 * 2], 0.0), Point::new(0.4, -0.1), Some(corner));
        assert!(got.iter().all(|v| (0.0..=1.0).contains(v)), "inside the image: {got:?}");
        assert!(smallest(got[3] - got[1]), "at least 5% tall: {got:?}");
        assert!(smallest(got[2] - got[0]), "at least 5% wide: {got:?}");
    }
    // Every start the page may give, held to the same, whatever the drag.
    let thin = [0.3, 0.45, 0.7, 0.45 + 0.04999999999999999];
    for corner in [None, Some(0), Some(1), Some(2), Some(3)] {
        let got = dragged(thin, Point::new(0.5, 0.47), Point::new(0.5, -3.0), corner);
        assert!(smallest(got[3] - got[1]) && got[1] >= 0.0 && got[3] <= 1.0, "{corner:?}: {got:?}");
    }
}

/// A drag of the box with the Selection tool moves it live and tells the page once, on release; the
/// document isn't touched. Escape during a drag puts it back and tells nothing.
#[test]
fn dragging_the_box_tells_the_page_once_and_escape_tells_nothing() {
    let (mut app, image) = picture_with_region();
    let bounds = |app: &VectorcraftApp| app.session.active().unwrap().doc.node(vectorcraft_doc::NodeId(image)).unwrap().geometric_bounds().unwrap();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        rig.run_fired();
        // As the canvas shows it: the document as its first frames leave it.
        let (revision, dirty, before) = {
            let app = rig.app();
            let st = app.session.active().unwrap();
            (st.revision, st.is_dirty(), bounds(&app))
        };
        let q = {
            let app = rig.app();
            box_on_screen(&app, &drawn(&app)).unwrap()
        };
        let by = vec2((q[1].x - q[0].x) * 0.2, 0.0);
        rig.fx.drag_at(middle(q), by);
        rig.run_fired();
        let changed = std::mem::take(&mut rig.app().ui.host_region.changed);
        assert_eq!(changed.len(), 1, "told once, on release");
        let (id, r) = changed[0];
        assert_eq!(id.0, image);
        assert!((r[0] - 0.35).abs() < 0.02 && (r[1] - 0.25).abs() < 0.02, "moved a fifth of the box's width to the right: {r:?}");
        {
            let app = rig.app();
            let st = app.session.active().unwrap();
            assert_eq!((st.revision, st.is_dirty()), (revision, dirty), "nothing in the document changed");
            assert_eq!(bounds(&app), before, "the image stayed where it was");
            assert_eq!(st.selection.objects.len(), 1, "the image stayed selected: the tool had no part in it");
        }

        let q = {
            let app = rig.app();
            box_on_screen(&app, &drawn(&app)).unwrap()
        };
        let was = rig.app().ui.host_region.region.as_ref().unwrap().rect;
        rig.fx.drag_at_pausing(middle(q), vec2(0.0, 20.0), |fx| {
            fx.key(Key::Escape, Modifiers::NONE);
        });
        rig.run_fired();
        assert!(rig.app().ui.host_region.changed.is_empty(), "Escape tells nothing");
        assert_eq!(rig.app().ui.host_region.region.as_ref().unwrap().rect, was, "and puts the box back");
    });
}

/// A press on the box is the box's from the pass it comes down: moved less than a drag, it moves
/// nothing in the document (the tool never saw a press to move the image by), and the page hears
/// nothing, as the box didn't move.
#[test]
fn a_press_on_the_box_is_the_boxs_before_it_becomes_a_drag() {
    let (mut app, _) = picture_with_region();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        rig.run_fired();
        let revision = rig.app().session.active().unwrap().revision;
        let at = {
            let app = rig.app();
            middle(box_on_screen(&app, &drawn(&app)).unwrap())
        };
        let button =
            |pos: Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let to = at + vec2(2.0, 1.0);
        rig.fx.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        rig.fx.frame(vec![egui::Event::PointerMoved(to)]);
        rig.fx.frame(vec![button(to, false)]);
        rig.run_fired();
        assert_eq!(rig.app().session.active().unwrap().revision, revision, "the image didn't move");
        assert!(rig.app().ui.host_region.changed.is_empty(), "nothing to tell");
    });
}

/// A press on the box ends with the primary button, whatever else: let go after the pointer left
/// the window, it tells the page once, and the next press off the box is the tool's.
#[test]
fn the_box_lets_go_when_the_button_is_up_without_a_pointer() {
    let (mut app, _) = picture_with_region();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        rig.run_fired();
        let at = {
            let app = rig.app();
            middle(box_on_screen(&app, &drawn(&app)).unwrap())
        };
        let button =
            |pos: Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let to = at + vec2(20.0, 0.0);
        rig.fx.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        rig.fx.frame(vec![egui::Event::PointerMoved(at + vec2(10.0, 0.0))]);
        rig.fx.frame(vec![egui::Event::PointerMoved(to)]);
        rig.fx.frame(vec![egui::Event::PointerGone]);
        rig.fx.frame(vec![button(to, false)]);
        rig.run_fired();
        assert_eq!(std::mem::take(&mut rig.app().ui.host_region.changed).len(), 1, "told once, on letting go");
        // Off the box and the image: the Selection tool's click there deselects.
        rig.fx.click_at(pos2(5.0, 5.0));
        rig.run_fired();
        assert!(rig.app().session.active().unwrap().selection.objects.is_empty(), "the tool has the next press");
        assert!(rig.app().ui.host_region.changed.is_empty());
    });
}

/// A click on the box that never moves tells the page nothing, though the page moved the box
/// while the button was down: the page's own box isn't handed back as the user's.
#[test]
fn a_click_on_the_box_tells_nothing_when_the_page_moved_it_meanwhile() {
    let (mut app, image) = picture_with_region();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        rig.run_fired();
        let at = {
            let app = rig.app();
            middle(box_on_screen(&app, &drawn(&app)).unwrap())
        };
        let button =
            |pos: Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        rig.fx.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        set_region(&mut rig.app(), image, [0.3, 0.3, 0.7, 0.7], None, true).unwrap();
        rig.fx.frame(vec![]);
        rig.fx.frame(vec![button(at, false)]);
        rig.run_fired();
        assert!(rig.app().ui.host_region.changed.is_empty(), "the click moved nothing");
    });
}

/// A press the box missed passes of (let go while the canvas showed no bars) ends where it was
/// last seen, telling the page of the drag once: a later press, off the box, doesn't move it.
#[test]
fn a_press_the_box_missed_passes_of_ends_where_it_was_last_seen() {
    let (mut app, _) = picture_with_region();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        rig.run_fired();
        let at = {
            let app = rig.app();
            middle(box_on_screen(&app, &drawn(&app)).unwrap())
        };
        let button =
            |pos: Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let to = at + vec2(20.0, 0.0);
        rig.fx.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        rig.fx.frame(vec![egui::Event::PointerMoved(at + vec2(10.0, 0.0))]);
        rig.fx.frame(vec![egui::Event::PointerMoved(to)]);
        let was = rig.app().ui.host_region.region.as_ref().unwrap().rect;
        // Let go and pressed again off the box and the image while the canvas shows no bars, then
        // let go once it shows them again.
        let off = pos2(5.0, 5.0);
        rig.app().ui.screen_mode = 3;
        rig.fx.frame(vec![button(to, false)]);
        rig.fx.frame(vec![egui::Event::PointerMoved(off), button(off, true)]);
        rig.app().ui.screen_mode = 0;
        rig.fx.frame(vec![button(off, false)]);
        rig.run_fired();
        assert_eq!(rig.app().ui.host_region.region.as_ref().unwrap().rect, was, "the box stayed");
        let changed = std::mem::take(&mut rig.app().ui.host_region.changed);
        assert_eq!(changed.iter().map(|c| c.1).collect::<Vec<_>>(), [was], "told once, of the drag");
    });
}

/// A drag in a layer over the canvas (a panel or popover) is that layer's: the box under it doesn't
/// move and the page hears nothing.
#[test]
fn a_drag_in_a_layer_over_the_box_leaves_the_box() {
    let (mut app, _) = picture_with_region();
    fn shown(app: &mut VectorcraftApp, ui: &mut egui::Ui) {
        crate::canvas::show(app, ui);
        egui::Area::new(egui::Id::unique("over the canvas")).fixed_pos(Pos2::ZERO).show(ui.ctx(), |ui| {
            ui.allocate_exact_size(vec2(2000.0, 2000.0), egui::Sense::drag());
        });
    }
    super::taskbar::driven(&mut app, vec2(1000.0, 700.0), shown, |rig| {
        rig.fx.settle();
        rig.run_fired();
        let (at, was) = {
            let app = rig.app();
            (middle(box_on_screen(&app, &drawn(&app)).unwrap()), app.ui.host_region.region.as_ref().unwrap().rect)
        };
        rig.fx.drag_at(at, vec2(40.0, 0.0));
        rig.run_fired();
        assert_eq!(rig.app().ui.host_region.region.as_ref().unwrap().rect, was, "the box stayed");
        assert!(rig.app().ui.host_region.changed.is_empty(), "nothing to tell");
    });
}

/// With a drawing tool the box takes no press: the tool draws there.
#[test]
fn a_drawing_tool_draws_over_the_box() {
    let (mut app, _) = picture_with_region();
    app.run("tool.select", json!({"tool": "rectangle"})).unwrap();
    let revision = app.session.active().unwrap().revision;
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        let q = {
            let app = rig.app();
            box_on_screen(&app, &drawn(&app)).unwrap()
        };
        rig.fx.drag_at(middle(q), vec2(30.0, 20.0));
        rig.run_fired();
        assert!(rig.app().ui.host_region.changed.is_empty());
        assert_ne!(rig.app().session.active().unwrap().revision, revision, "the Rectangle tool drew");
    });
}

/// The region isn't drawn once its image is gone, or while another document is active; clearing it
/// takes it away; a mark on something that isn't an image is refused.
#[test]
fn the_region_goes_with_its_image_and_its_document() {
    let (mut app, image) = picture_with_region();
    let xf = fixed(1.0);
    assert!(box_on_screen(&app, &xf).is_some());
    // Another document, with an image of its own under the same id (ids are each document's).
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let other = png(200, 100, [1, 2, 3, 255]);
    app.run("file.place", json!({"name": "q.png", "dataBase64": vectorcraft_format::base64_encode(&other), "link": false, "at": [200, 150]}))
        .unwrap();
    assert_eq!(app.session.active().unwrap().selection.objects[0].0, image, "the same id, another document");
    assert!(box_on_screen(&app, &xf).is_none(), "another document is active");
    let r = app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    assert!(set_region(&mut app, r["id"].as_u64().unwrap(), [0.0, 0.0, 1.0, 1.0], None, false).unwrap_err().contains("not an image"));
    // Its own document in front again, by its uid.
    let doc = app.ui.host_region.region.as_ref().unwrap().doc;
    let at = app.session.documents().iter().position(|st| st.uid == doc).expect("its document is open");
    app.session.set_active(at);
    assert!(app.session.active().unwrap().doc.node(vectorcraft_doc::NodeId(image)).is_some());
    assert!(box_on_screen(&app, &xf).is_some(), "its document is active again");
    app.run("select.set", json!({"ids": [image]})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.node(vectorcraft_doc::NodeId(image)).is_none(), "cleared");
    assert!(box_on_screen(&app, &xf).is_none(), "its image is gone");
    assert!(set_region(&mut app, image, [0.0, 0.0, 1.0, 1.0], Some(b"not a png"), false).is_err());
    clear_region(&mut app);
    assert!(app.ui.host_region.region.is_none());
}

/// A corner is taken where the press began, though the drag is recognized only some points on: a
/// drag from the bottom right corner resizes the box, never moves it.
#[test]
fn a_corner_drag_resizes_the_box() {
    let (mut app, _) = picture_with_region();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        let q = {
            let app = rig.app();
            box_on_screen(&app, &drawn(&app)).unwrap()
        };
        rig.fx.drag_at(q[2], vec2(-60.0, -30.0));
        rig.run_fired();
        let (_, r) = std::mem::take(&mut rig.app().ui.host_region.changed)[0];
        assert!((r[0] - 0.25).abs() < 1e-6 && (r[1] - 0.25).abs() < 1e-6, "its top left stayed: {r:?}");
        assert!(r[2] < 0.7 && r[3] < 0.7, "its bottom right came in: {r:?}");
    });
}

/// The page's masks (`vectorcraft:masks`): the image's opacity mask, one that doesn't clip, drawn
/// as tints over the image's own pixels, its white art red (preserve) and its black art green
/// (inpaint), the rest clear; an image with no mask has none; anything but an image is refused.
#[test]
fn an_images_opacity_mask_is_shown_as_red_and_green_tints() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let png = png(200, 100, [90, 120, 200, 255]);
    // The picture at (100, 100)–(300, 200).
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&png), "link": false, "at": [200, 150]})).unwrap();
    let image = app.session.active().unwrap().selection.objects[0];
    assert!(mask_tints(&app.session.active().unwrap().doc, image).is_none(), "no mask, no tints");
    for (id, p) in [
        ("transparency.makeOpacityMask", json!({"ids": [image.0], "clip": false})),
        ("select.none", json!({})),
        ("paint.setStroke", json!({"none": true})),
        ("paint.setFill", json!({"color": "#ffffff"})),
        ("path.blob", json!({"points": [[120, 120], [180, 120]], "size": 20})),
        ("select.none", json!({})),
        ("paint.setFill", json!({"color": "#000000"})),
        ("path.blob", json!({"points": [[220, 180], [280, 180]], "size": 20})),
        ("transparency.stopEditingOpacityMask", json!({})),
    ] {
        app.run(id, p).unwrap();
    }
    let tints = mask_tints(&app.session.active().unwrap().doc, image).expect("tints");
    assert_eq!(tints.size, [200, 100], "the image's own pixels");
    let at = |x: usize, y: usize| tints.pixels[y * 200 + x];
    let (preserve, inpaint, clear) = (at(50, 20), at(150, 80), at(100, 50));
    assert!(preserve.r() > preserve.g() && preserve.a() > 0, "white art red: {preserve:?}");
    assert!(inpaint.g() > inpaint.r() && inpaint.a() > 0, "black art green: {inpaint:?}");
    assert_eq!(clear.a(), 0, "the rest clear");

    set_masks(&mut app, image.0).unwrap();
    // Drawn over the image on the canvas.
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
    });
    let r = app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    assert!(set_masks(&mut app, r["id"].as_u64().unwrap()).unwrap_err().contains("not an image"));
    clear_masks(&mut app);
    assert!(app.ui.host_region.masks.is_none());
}

/// Runs each command, naming the one that fails.
fn run_all(app: &mut VectorcraftApp, steps: &[(&str, serde_json::Value)]) {
    for (id, p) in steps {
        app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
}

/// A 100 × 50 picture turned upright, covering (175, 100) to (225, 200), in a frame made by
/// `shape` from (100, 50) to (300, 250), its mask black over the picture's top and on into the
/// empty frame and white over its foot. Answers the app, the picture and the frame's path.
fn framed_picture(shape: &str) -> (VectorcraftApp, u64, u64) {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let picture = png(100, 50, [90, 120, 200, 255]);
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&picture), "link": false, "at": [200, 150]}))
        .unwrap();
    let image = app.session.active().unwrap().selection.objects[0].0;
    app.run("object.rotate", json!({"ids": [image], "angle": 90})).unwrap();
    let frame = app.run(shape, json!({"x": 100, "y": 50, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap();
    run_all(
        &mut app,
        &[
            ("select.set", json!({"ids": [image, frame]})),
            ("object.clippingMask.make", json!({})),
            ("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})),
            ("select.none", json!({})),
            ("paint.setStroke", json!({"none": true})),
            ("paint.setFill", json!({"color": "#000000"})),
            ("path.blob", json!({"points": [[200, 120], [260, 120]], "size": 20})),
            ("select.none", json!({})),
            ("paint.setFill", json!({"color": "#ffffff"})),
            ("path.blob", json!({"points": [[190, 185], [210, 185]], "size": 10})),
            ("transparency.stopEditingOpacityMask", json!({})),
        ],
    );
    (app, image, frame)
}

fn tints_of(app: &VectorcraftApp, image: u64) -> egui::ColorImage {
    mask_tints(&app.session.active().unwrap().doc, vectorcraft_doc::NodeId(image)).expect("tints")
}

/// The tint over the document's point (`x`, `y`) in [`framed_picture`]'s 200-point frame.
fn framed_tint(tints: &egui::ColorImage, x: f64, y: f64) -> egui::Color32 {
    let [w, _] = tints.size;
    let scale = w as f64 / 200.0;
    tints.pixels[((y - 50.0) * scale) as usize * w + ((x - 100.0) * scale) as usize]
}

/// A frame's tints follow the region it clips to, as the canvas clips it: its path hidden or faded
/// changes nothing, and a live effect that reshapes the region reshapes the tints.
#[test]
fn a_frames_tints_follow_what_it_clips_to_however_its_path_looks() {
    let (mut app, image, frame) = framed_picture("shape.rectangle");
    let plain = tints_of(&app, image);
    for looks in [json!({"ids": [frame], "opacity": 40}), json!({"ids": [frame], "opacity": 100, "visible": false})] {
        app.run("object.setProps", looks.clone()).unwrap();
        assert!(tints_of(&app, image) == plain, "the clip path's own looks don't count: {looks}");
    }
    run_all(
        &mut app,
        &[
            ("object.setProps", json!({"ids": [frame], "visible": true})),
            ("effect.apply", json!({"effect": "stylize.roundCorners", "params": {"radius": 60}, "ids": [frame]})),
        ],
    );
    let rounded = tints_of(&app, image);
    assert!(framed_tint(&plain, 104.0, 54.0).a() > 0, "the square corner was tinted");
    assert_eq!(framed_tint(&rounded, 104.0, 54.0).a(), 0, "the corner is rounded off");
    assert!(framed_tint(&rounded, 104.0, 150.0).a() > 0, "its side is still in the frame");
}

/// A picture in a frame larger than it, and turned: the frame is tinted whole, inside its clip path
/// alone. Where the picture leaves it empty it is green, painted there or not (the page's inpaint
/// mask holds it always); over the picture each mask's art has its tint and the rest is clear.
#[test]
fn a_framed_images_tints_cover_its_frame_and_the_part_it_leaves_empty_is_green() {
    for ellipse in [false, true] {
        let (app, image, _) = framed_picture(if ellipse { "shape.ellipse" } else { "shape.rectangle" });
        // A point of the document is at 2.56 pixels of the tints.
        let tints = tints_of(&app, image);
        assert_eq!(tints.size, [512, 512], "the frame, whole");
        let at = |x: f64, y: f64| tints.pixels[((y - 50.0) * 2.56) as usize * 512 + ((x - 100.0) * 2.56) as usize];
        let green = |c: egui::Color32| c.a() > 0 && c.g() > c.r();
        assert!(green(at(200.0, 120.0)), "painted on the picture: {:?}", at(200.0, 120.0));
        assert!(green(at(250.0, 120.0)), "painted where the frame is empty: {:?}", at(250.0, 120.0));
        assert!(green(at(140.0, 150.0)), "empty and not painted: {:?}", at(140.0, 150.0));
        assert!(at(200.0, 185.0).r() > at(200.0, 185.0).g(), "the preserve mask: {:?}", at(200.0, 185.0));
        assert_eq!(at(200.0, 150.0).a(), 0, "the rest of the picture is clear");
        assert_eq!(at(104.0, 54.0).a() == 0, ellipse, "the frame's corner is outside an ellipse alone: {:?}", at(104.0, 54.0));
    }
}

/// A frame is empty where the picture as drawn leaves it, a distortion counted, not where the
/// picture's undistorted rectangle would.
#[test]
fn a_distorted_pictures_frame_is_green_only_where_the_drawn_picture_is_not() {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let picture = png(100, 50, [90, 120, 200, 255]);
    // Covering (150, 125) to (250, 175), then its right end lifted: down to (250, 150) and up to (250, 80).
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&picture), "link": false, "at": [200, 150]}))
        .unwrap();
    let image = app.session.active().unwrap().selection.objects[0].0;
    app.run("object.distort", json!({"ids": [image], "corners": [[150, 125], [250, 80], [250, 150], [150, 175]]})).unwrap();
    let frame = app.run("shape.rectangle", json!({"x": 100, "y": 50, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap();
    run_all(
        &mut app,
        &[
            ("select.set", json!({"ids": [image, frame]})),
            ("object.clippingMask.make", json!({})),
            ("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})),
            ("transparency.stopEditingOpacityMask", json!({})),
        ],
    );
    let tints = tints_of(&app, image);
    let (lifted, left) = (framed_tint(&tints, 240.0, 95.0), framed_tint(&tints, 240.0, 165.0));
    assert_eq!(lifted.a(), 0, "on the drawn picture, above its rectangle: {lifted:?}");
    assert!(left.a() > 0 && left.g() > left.r(), "in its rectangle, left empty by the drawn picture: {left:?}");
}

/// The tints go with their picture out of sight: hidden itself, with its frame or with its layer.
#[test]
fn a_picture_out_of_sight_has_no_tints() {
    let (mut app, image, _) = framed_picture("shape.rectangle");
    set_masks(&mut app, image).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let id = vectorcraft_doc::NodeId(image);
    let (group, layer) = (doc.parent_of(id).unwrap().0, doc.layer_containing(id).unwrap().0);
    let ctx = egui::Context::default();
    for (command, id) in [("object.setProps", image), ("object.setProps", group), ("layer.setProps", layer)] {
        assert!(tints_shown(&app, &ctx).is_some(), "in sight before {command} {id}");
        app.run(command, json!({"id": id, "visible": false})).unwrap();
        assert!(tints_shown(&app, &ctx).is_none(), "{command} {id} hid the picture");
        app.run(command, json!({"id": id, "visible": true})).unwrap();
    }
}

/// While a gesture moves a picture within its frame, the tints made before it would be over the
/// wrong places: they are hidden until it ends. A gesture that moves the frame with its picture, or
/// turns a picture that has no frame, carries them.
#[test]
fn tints_a_gesture_leaves_behind_are_hidden_until_it_ends() {
    let ctx = egui::Context::default();
    let shown = |app: &VectorcraftApp| tints_shown(app, &ctx);
    let (mut app, image, _) = framed_picture("shape.rectangle");
    set_masks(&mut app, image).unwrap();
    let group = app.session.active().unwrap().doc.parent_of(vectorcraft_doc::NodeId(image)).unwrap().0;
    let still = shown(&app).expect("shown");
    app.session.begin_interaction("Move").unwrap();
    app.session.preview("object.move", &json!({"ids": [group], "dx": 30, "dy": 0})).unwrap();
    let carried = shown(&app).expect("moved with their frame");
    assert_eq!(carried.0, still.0, "the same picture of the tints");
    assert!(carried.1[0].x > still.1[0].x, "over where the frame is now: {carried:?} {still:?}");
    app.session.preview("object.move", &json!({"ids": [image], "dx": 30, "dy": 0})).unwrap();
    assert!(shown(&app).is_none(), "the picture left them behind");
    app.session.commit_interaction().unwrap();
    assert!(shown(&app).is_some(), "made again");

    let (mut app, image) = picture_with_region();
    run_all(
        &mut app,
        &[("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})), ("transparency.stopEditingOpacityMask", json!({}))],
    );
    set_masks(&mut app, image).unwrap();
    let still = shown(&app).expect("shown");
    app.session.begin_interaction("Rotate").unwrap();
    app.session.preview("object.rotate", &json!({"ids": [image], "angle": 30})).unwrap();
    let turned = shown(&app).expect("turned with their picture");
    assert!(turned.0 == still.0 && turned.1 != still.1, "{turned:?} {still:?}");
}

/// A press just past the box's edge, inside the image, is the tool's: the Selection tool drags the
/// image, and the page hears nothing. Only the box's inside and its corners take the pointer.
#[test]
fn a_press_just_past_the_boxs_edge_is_the_tools() {
    let (mut app, image) = picture_with_region();
    let before = app.session.active().unwrap().doc.node(vectorcraft_doc::NodeId(image)).unwrap().geometric_bounds().unwrap();
    on_canvas(&mut app, |rig| {
        rig.fx.settle();
        let q = {
            let app = rig.app();
            box_on_screen(&app, &drawn(&app)).unwrap()
        };
        // 4 points above the middle of the box's top edge: within the old grip margin, on the image.
        let from = pos2((q[0].x + q[1].x) / 2.0, q[0].y - 4.0);
        rig.fx.drag_at(from, vec2(30.0, 0.0));
        rig.run_fired();
        assert!(rig.app().ui.host_region.changed.is_empty(), "the box wasn't moved");
    });
    let after = app.session.active().unwrap().doc.node(vectorcraft_doc::NodeId(image)).unwrap().geometric_bounds().unwrap();
    assert!(after.x0 > before.x0 + 1.0, "the Selection tool moved the image: {before:?} → {after:?}");
}

/// An overlay whose header says it is larger than 4,096 pixels a side is refused by its size,
/// before its pixels are made.
#[test]
fn an_overlay_too_large_is_refused_by_its_header() {
    let (mut app, image) = picture_with_region();
    // A 1 × 1 PNG whose header is rewritten to 30,000 × 30,000 (its checksum made again).
    let mut png = vec![];
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    png[16..20].copy_from_slice(&30_000u32.to_be_bytes());
    png[20..24].copy_from_slice(&30_000u32.to_be_bytes());
    let crc = crc32(&png[12..29]);
    png[29..33].copy_from_slice(&crc.to_be_bytes());
    let error = set_region(&mut app, image, [0.0, 0.0, 1.0, 1.0], Some(&png), false).unwrap_err();
    assert!(error.contains("4096 pixels a side"), "{error}");
}

/// PNG's chunk checksum (CRC-32, ISO 3309).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}
