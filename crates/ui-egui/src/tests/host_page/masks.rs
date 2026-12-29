//! An image's opacity mask tinted for a host page (`vectorcraft:masks`): over its own
//! pixels or its whole frame, following it, and gone with it.

use serde_json::json;
use vectorcraft_engine::Session;

use crate::host_page::masks::{clear_masks, mask_tints, set_masks, tints_shown};
use crate::tests::taskbar::on_canvas;
use crate::{Services, VectorcraftApp};

fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut b = vec![];
    image::RgbaImage::from_pixel(w, h, image::Rgba(rgba)).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
    b
}

/// A document with one 200 × 100 picture at (100, 100), selected.
fn picture() -> (VectorcraftApp, u64) {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let picture = png(200, 100, [90, 120, 200, 255]);
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&picture), "link": false, "at": [200, 150]}))
        .unwrap();
    let image = app.session.active().unwrap().selection.objects[0].0;
    (app, image)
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
    assert!(app.host_page.masks.is_none());
}

/// A distorted picture's tints follow its corners: its transform alone would put them elsewhere.
#[test]
fn a_distorted_picture_s_tints_cover_the_picture_as_drawn() {
    let (mut app, image) = picture();
    run_all(
        &mut app,
        &[
            ("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})),
            ("select.none", json!({})),
            ("paint.setStroke", json!({"none": true})),
            ("paint.setFill", json!({"color": "#000000"})),
            ("path.blob", json!({"points": [[120, 150], [280, 150]], "size": 130})),
            ("transparency.stopEditingOpacityMask", json!({})),
            // The top edge half as wide, the bottom edge wider.
            ("object.distort", json!({"ids": [image], "corners": [[150, 100], [250, 100], [320, 200], [80, 200]], "from": [100, 100, 300, 200]})),
        ],
    );
    let st = app.session.active().unwrap();
    let id = vectorcraft_doc::NodeId(image);
    let picture = st.doc.node(id).unwrap().image_frame().unwrap();
    assert!(st.doc.node(id).unwrap().extras().image_quad.is_some(), "drawn in perspective");
    let bounds = craft_geom::Shape::bounding_box(&picture);
    let tints = tints_of(&app, image);
    let [w, h] = tints.size;
    assert!((w as f64 / h as f64 - bounds.width() / bounds.height()).abs() < 0.05, "the tints span the drawn picture: {w} × {h}");
    let at = |x: f64, y: f64| {
        tints.pixels[((y - bounds.y0) / bounds.height() * h as f64) as usize * w + ((x - bounds.x0) / bounds.width() * w as f64) as usize]
    };
    assert!(at(200.0, 150.0).a() > 0 && at(100.0, 195.0).a() > 0, "tinted within the picture: {:?} {:?}", at(200.0, 150.0), at(100.0, 195.0));
    assert_eq!((at(85.0, 105.0).a(), at(315.0, 105.0).a()), (0, 0), "clear beside its narrow top");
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
        let tints = tints_of(&app, image);
        assert_eq!(tints.size[0], tints.size[1], "the frame, whole: square");
        let at = |x: f64, y: f64| framed_tint(&tints, x, y);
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

    let (mut app, image) = picture();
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

/// A mask can hold a picture: its white pixels are the preserve tint and its black ones the inpaint
/// tint, as white and black paint are.
#[test]
fn a_picture_in_the_mask_is_tinted_by_its_pixels() {
    let (mut app, image) = picture();
    let mut halves = vec![];
    image::RgbaImage::from_fn(200, 100, |x, _| image::Rgba(if x < 100 { [255; 4] } else { [0, 0, 0, 255] }))
        .write_to(&mut std::io::Cursor::new(&mut halves), image::ImageFormat::Png)
        .unwrap();
    run_all(
        &mut app,
        &[
            ("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})),
            ("file.place", json!({"name": "m.png", "dataBase64": vectorcraft_format::base64_encode(&halves), "link": false, "at": [200, 150]})),
            ("transparency.stopEditingOpacityMask", json!({})),
        ],
    );
    let tints = tints_of(&app, image);
    let at = |x: usize| tints.pixels[50 * tints.size[0] + x];
    assert!(at(50).a() > 0 && at(50).r() > at(50).g(), "white: {:?}", at(50));
    assert!(at(150).a() > 0 && at(150).g() > at(150).r(), "black: {:?}", at(150));
}

/// A mask masks also when its root object is hidden, so its tints show too.
#[test]
fn a_mask_whose_root_is_hidden_is_tinted_as_it_masks() {
    let (mut app, image) = picture();
    run_all(
        &mut app,
        &[
            ("transparency.makeOpacityMask", json!({"ids": [image], "clip": false})),
            ("select.none", json!({})),
            ("paint.setStroke", json!({"none": true})),
            ("paint.setFill", json!({"color": "#ffffff"})),
            ("path.blob", json!({"points": [[120, 150], [280, 150]], "size": 40})),
            ("transparency.stopEditingOpacityMask", json!({})),
        ],
    );
    let shown = tints_of(&app, image);
    assert!(shown.pixels.iter().any(|p| p.a() > 0));
    app.session
        .edit("Hide the mask's root", |d, _| {
            let mask = d.node_mut(vectorcraft_doc::NodeId(image)).unwrap().extras_mut().mask.take();
            let mut mask = mask.expect("the image has a mask");
            std::sync::Arc::make_mut(&mut mask.art).visible = false;
            d.node_mut(vectorcraft_doc::NodeId(image)).unwrap().extras_mut().mask = Some(mask);
            Ok(())
        })
        .unwrap();
    assert!(tints_of(&app, image) == shown);
}

#[test]
fn the_mask_texture_follows_linked_pixels_without_a_document_edit() {
    let (mut app, image) = picture();
    let preview = png(320, 160, [255; 4]);
    app.run("transparency.makeOpacityMask", json!({"ids":[image], "clip":false})).unwrap();
    app.run("file.place", json!({"name":"mask.png","dataBase64":vectorcraft_format::base64_encode(&preview),"link":false,"at":[200,150]})).unwrap();
    let id = app.session.active().unwrap().selection.objects[0];
    let path = "mask-texture.png";
    app.session
        .edit("Use a linked preview", |d, _| {
            let vectorcraft_doc::NodeKind::Image(im) = &mut d.node_mut(id).unwrap().kind else { panic!("image") };
            im.link = Some(vectorcraft_doc::LinkInfo::new(path));
            let key = im.key.clone();
            let blob = d.images.get_mut(&key).unwrap();
            blob.proxy = Some(blob.bytes.clone());
            Ok(())
        })
        .unwrap();
    app.run("transparency.stopEditingOpacityMask", json!({})).unwrap();
    set_masks(&mut app, image).unwrap();
    let ctx = egui::Context::default();
    let texture = |app: &VectorcraftApp| tints_shown(app, &ctx).unwrap().0;
    let source = |app: &mut VectorcraftApp, url: &str| {
        app.run("links.addSources", json!({"sources":[{"path":path,"url":url}]})).unwrap();
    };
    source(&mut app, "mask");
    let original = texture(&app);
    let white = tints_of(&app, image);
    let black = png(320, 160, [0, 0, 0, 255]);
    app.run("links.supplySource", json!({"path":path,"dataBase64":vectorcraft_format::base64_encode(&black)})).unwrap();
    let supplied = texture(&app);
    assert_ne!(original, supplied);
    assert!(white != tints_of(&app, image));
    source(&mut app, "moved");
    assert_ne!(texture(&app), supplied);
    assert!(white == tints_of(&app, image));
}
