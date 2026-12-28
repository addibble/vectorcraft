//! Live colour adjustments (Effect → Color Adjustments) through the commands: applied, listed,
//! exported, expanded and kept in the native file.

use serde_json::json;
use vectorcraft_doc::{Node, NodeKind};
use vectorcraft_render::effects;

use crate::*;

include!("../../../engine/src/tests/support/adjust.rs");

pub(crate) fn red_rect(s: &mut Session) -> NodeId {
    let id = NodeId(s.execute("shape.rectangle", &json!({"x": 20, "y": 20, "width": 60, "height": 60})).unwrap()["id"].as_u64().unwrap());
    s.execute("paint.setFill", &json!({"color": "#ff0000"})).unwrap();
    s.execute("paint.setStroke", &json!({"none": true})).unwrap();
    id
}

pub(crate) fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().doc.node(id).cloned().unwrap()
}

pub(crate) fn fill_hex(n: &Node) -> String {
    n.appearance.fill_paint().color().unwrap().to_hex()
}

/// A selected embedded 4×4 red image.
pub(crate) fn red_image(s: &mut Session) -> NodeId {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
    let mut png = vec![];
    {
        let __dyn: image::DynamicImage = img.into();
        let (__w, __h) = (__dyn.width(), __dyn.height());
        let (__layout, __sample, __raw) = match __dyn {
            image::DynamicImage::ImageLuma8(b) => (craft_image_codecs::ChannelLayout::Gray, craft_image_codecs::SampleType::U8, b.into_raw()),
            image::DynamicImage::ImageLumaA8(b) => (craft_image_codecs::ChannelLayout::GrayA, craft_image_codecs::SampleType::U8, b.into_raw()),
            image::DynamicImage::ImageRgb8(b) => (craft_image_codecs::ChannelLayout::Rgb, craft_image_codecs::SampleType::U8, b.into_raw()),
            image::DynamicImage::ImageRgba8(b) => (craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8, b.into_raw()),
            image::DynamicImage::ImageLuma16(b) => (
                craft_image_codecs::ChannelLayout::Gray,
                craft_image_codecs::SampleType::U16,
                b.into_raw().into_iter().flat_map(|s| s.to_ne_bytes()).collect(),
            ),
            image::DynamicImage::ImageLumaA16(b) => (
                craft_image_codecs::ChannelLayout::GrayA,
                craft_image_codecs::SampleType::U16,
                b.into_raw().into_iter().flat_map(|s| s.to_ne_bytes()).collect(),
            ),
            image::DynamicImage::ImageRgb16(b) => (
                craft_image_codecs::ChannelLayout::Rgb,
                craft_image_codecs::SampleType::U16,
                b.into_raw().into_iter().flat_map(|s| s.to_ne_bytes()).collect(),
            ),
            image::DynamicImage::ImageRgba16(b) => (
                craft_image_codecs::ChannelLayout::Rgba,
                craft_image_codecs::SampleType::U16,
                b.into_raw().into_iter().flat_map(|s| s.to_ne_bytes()).collect(),
            ),
            other => (craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8, other.into_rgba8().into_raw()),
        };
        let __cimg = craft_image_codecs::Image::from_raw(__w, __h, __layout, __sample, __raw).unwrap();
        craft_image_codecs::encode(&__cimg, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default())
            .map(|__b| png.extend_from_slice(&__b))
    }
    .unwrap();
    s.edit("Place", |d, sel| {
        d.images.insert("pic".into(), vectorcraft_doc::ImageBlob::png(png));
        let id = d.alloc_id();
        let im = vectorcraft_doc::ImageObject {
            key: "pic".into(),
            width: 4,
            height: 4,
            xf: craft_geom::Affine::scale(10.0),
            link: None,
            placement: Default::default(),
            pixels: None,
        };
        d.insert(d.default_layer(), 0, Node::new(id, NodeKind::Image(Box::new(im))))?;
        sel.set([id]);
        Ok(id)
    })
    .unwrap()
}

#[test]
fn the_effects_are_in_the_catalog_under_color_adjustments() {
    let mut s = session();
    let v = s.execute("effect.list", &json!({})).unwrap();
    let ids: Vec<&str> =
        v["catalog"].as_array().unwrap().iter().filter(|e| e["menu"][1] == "Color Adjustments").map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vectorcraft_render::effects::ADJUSTMENTS, "in menu order");
}

#[test]
fn an_adjustment_is_live_and_one_undo_step() {
    let mut s = session();
    let id = red_rect(&mut s);
    let undo = s.doc().unwrap().history.undo.len();
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1);
    // Non-destructive: the fill stays red, the effect sits on the object.
    let n = node(&s, id);
    assert_eq!(fill_hex(&n), "#ff0000");
    assert_eq!(n.appearance.effects.len(), 1);
    // Drawn green.
    let img = vectorcraft_render::Renderer::new().render_region(&s.doc().unwrap().doc, craft_geom::Rect::new(0.0, 0.0, 100.0, 100.0), 1.0, true);
    assert_eq!(img.pixel(50, 50), [0, 255, 0, 255]);
    // Editing the parameters changes it live.
    s.execute("effect.setParams", &json!({"index": 0, "item": null, "params": {"hue": -120}})).unwrap();
    let img = vectorcraft_render::Renderer::new().render_region(&s.doc().unwrap().doc, craft_geom::Rect::new(0.0, 0.0, 100.0, 100.0), 1.0, true);
    assert_eq!(img.pixel(50, 50), [0, 0, 255, 255]);
}

#[test]
fn export_and_expand_write_the_adjusted_colours() {
    let mut s = session();
    let id = red_rect(&mut s);
    s.execute("effect.apply", &json!({"effect": "adjust.levels", "params": {"outputWhite": 128, "channel": "red"}})).unwrap();
    let svg = s.execute("document.export", &json!({"format": "svg"})).unwrap();
    let svg = String::from_utf8(vectorcraft_format::base64_decode(svg["dataBase64"].as_str().unwrap()).unwrap()).unwrap();
    assert!(svg.contains("#800000") && !svg.contains("#ff0000"), "{svg}");
    // Expand Appearance makes it permanent.
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let n = node(&s, id);
    assert!(n.appearance.effects.is_empty());
    assert_eq!(fill_hex(&n), "#800000");
}

#[test]
fn an_embedded_image_is_adjusted_for_export_without_changing_its_pixels() {
    let mut s = session();
    let id = red_image(&mut s);
    s.execute("effect.apply", &json!({"effect": "adjust.hueSaturation", "params": {"hue": 120}})).unwrap();
    let doc = s.doc().unwrap().doc.clone();
    let baked = vectorcraft_render::effects::bake_document(&doc).unwrap();
    let NodeKind::Image(im) = &baked.node(id).unwrap().kind else { panic!("not an image") };
    assert_ne!(im.key, "pic", "a recoloured copy");
    let px = craft_image_codecs::decode(&baked.images[&im.key].bytes)
        .map(|__cimg| {
            let (__w, __h) = __cimg.dimensions();
            match (__cimg.layout(), __cimg.sample_type()) {
                (craft_image_codecs::ChannelLayout::Gray, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                (craft_image_codecs::ChannelLayout::GrayA, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                (craft_image_codecs::ChannelLayout::Rgb, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                _ => image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(__w, __h, __cimg.to_rgba8()).unwrap()),
            }
        })
        .unwrap()
        .to_rgba8();
    assert_eq!(px.get_pixel(1, 1).0, [0, 255, 0, 255]);
    assert_eq!(doc.images.len(), 1, "the document keeps its one image");
    // Through Expand Appearance too.
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let NodeKind::Image(im) = &node(&s, id).kind else { panic!("not an image") };
    let px = craft_image_codecs::decode(&s.doc().unwrap().doc.images[&im.key].bytes)
        .map(|__cimg| {
            let (__w, __h) = __cimg.dimensions();
            match (__cimg.layout(), __cimg.sample_type()) {
                (craft_image_codecs::ChannelLayout::Gray, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                (craft_image_codecs::ChannelLayout::GrayA, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                (craft_image_codecs::ChannelLayout::Rgb, craft_image_codecs::SampleType::U8) => {
                    image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(__w, __h, __cimg.into_data()).unwrap())
                }
                _ => image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(__w, __h, __cimg.to_rgba8()).unwrap()),
            }
        })
        .unwrap()
        .to_rgba8();
    assert_eq!(px.get_pixel(0, 0).0, [0, 255, 0, 255]);
}

#[test]
fn adjustments_survive_the_native_file() {
    let mut s = session();
    red_rect(&mut s);
    s.execute("effect.apply", &json!({"effect": "adjust.curves", "params": {"points": "0,0 64,32 255,255", "channel": "green"}})).unwrap();
    let saved = s.execute("document.export", &json!({"format": "vectorcraft"})).unwrap()["dataBase64"].clone();
    let mut o = Session::new();
    o.execute("document.open", &json!({"name": "a.vectorcraft", "dataBase64": saved})).unwrap();
    let mut found = None;
    o.doc().unwrap().doc.walk(|n| {
        if let Some(e) = n.appearance.effects.first() {
            found = Some(e.clone());
        }
    });
    let e = found.expect("the effect is kept");
    assert_eq!(e.id, "adjust.curves");
    assert_eq!(e.params["points"], "0,0 64,32 255,255");
}

/// `d` drawn at 400 × 400.
fn drawn(d: &vectorcraft_doc::Document) -> Vec<u8> {
    vectorcraft_render::Renderer::new().render(d, 400, 400, craft_geom::Affine::IDENTITY, &Default::default()).pixels
}

/// How many channels of two drawings differ visibly.
fn differ(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 8).count()
}

/// The effects that shade or replace what `d`'s layers draw, still live in them.
fn live_effects(d: &vectorcraft_doc::Document) -> Vec<String> {
    let mut live = vec![];
    for layer in &d.layers {
        layer.walk(&mut |n| {
            let items = n.appearance.items.iter().flat_map(|i| i.effects());
            let all = n.appearance.effects.iter().chain(items).filter(|e| e.visible);
            let shades = |id: &str| effects::is_three_d(id) || effects::is_adjustment(id) || id == effects::VECTOR_BEVEL;
            live.extend(all.filter(|e| shades(&e.id)).map(|e| e.id.clone()));
        });
    }
    live
}

/// A 400 pt document with `what` (a path, type, a group of two paths or a symbol instance), selected.
fn subject(what: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400})).unwrap();
    s.execute("paint.setFill", &json!({"color": "#3366cc"})).unwrap();
    s.execute("paint.setStroke", &json!({"none": true})).unwrap();
    if what == "type" {
        let id = s.execute("text.create", &json!({"x": 100, "y": 220, "text": "Kw", "size": 90, "color": "#3366cc"})).unwrap()["id"].clone();
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        return s;
    }
    let id = s.execute("path.create", &json!({"d": "M100 100L240 100L240 240L100 240Z"})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    if what == "group" {
        let b = s.execute("path.create", &json!({"d": "M250 120L300 120L300 180L250 180Z"})).unwrap()["id"].clone();
        s.execute("select.set", &json!({"ids": [id, b]})).unwrap();
        s.execute("object.group", &json!({})).unwrap();
    } else if what == "symbol" {
        s.execute("symbol.new", &json!({"name": "Mark"})).unwrap();
    }
    s
}

fn apply(s: &mut Session, effect: &str, params: serde_json::Value) {
    s.execute("effect.apply", &json!({"effect": effect, "item": null, "params": params})).unwrap_or_else(|e| panic!("{effect}: {e}"));
}

/// The export of `s` and what Expand Appearance leaves draw as the canvas does, with no effect left
/// that would shade or recolor the art again. `plain` is drawn without the adjustment.
fn exports_and_expands_as_drawn(s: &mut Session, plain: &[u8], what: &str) {
    let doc = s.doc().unwrap().doc.clone();
    let canvas = drawn(&doc);
    let shown = differ(&canvas, plain);
    assert!(shown > 0, "{what}: the canvas shows the adjustment");
    // Edges between faces, and the bands that Expand cuts Revolve into, can differ a little.
    let few = shown / 10;
    let baked = effects::bake_document(&doc).unwrap();
    assert_eq!(live_effects(&baked), Vec::<String>::new(), "{what}: exported");
    let n = differ(&canvas, &drawn(&baked));
    assert!(n < few, "{what}: exported, {n} channels differ");
    s.execute("effect.expandAppearance", &json!({})).unwrap();
    let doc = &s.doc().unwrap().doc;
    assert_eq!(live_effects(doc), Vec::<String>::new(), "{what}: expanded");
    let n = differ(&canvas, &drawn(doc));
    assert!(n < few, "{what}: expanded, {n} channels differ");
}

/// Brightness and contrast that give another result before shading than after it.
fn brighter() -> serde_json::Value {
    json!({"brightness": 60, "contrast": 60})
}

/// A color adjustment recolors the shaded faces of a 3D effect, before it or after it in the list, in
/// exports and in Expand Appearance as on the canvas.
#[test]
fn an_adjustment_recolors_the_shaded_faces_of_a_3d_effect_everywhere() {
    for what in ["path", "type", "group", "symbol"] {
        for first in [false, true] {
            let mut s = subject(what);
            let extrude = |s: &mut Session| apply(s, "threeD.extrude", json!({"depth": 30.0}));
            if first {
                apply(&mut s, "adjust.brightnessContrast", brighter());
                extrude(&mut s);
            } else {
                extrude(&mut s);
                apply(&mut s, "adjust.brightnessContrast", brighter());
            }
            let mut plain = subject(what);
            extrude(&mut plain);
            let plain = drawn(&plain.doc().unwrap().doc);
            exports_and_expands_as_drawn(&mut s, &plain, &format!("{what}, adjusted first: {first}"));
        }
    }
}

/// The same with Revolve, and with copies that a Transform effect makes of the solids.
#[test]
fn an_adjustment_recolors_revolved_and_copied_solids_everywhere() {
    for copies in [false, true] {
        let build = |adjusted: bool| {
            let mut s = subject("path");
            apply(&mut s, if copies { "threeD.extrude" } else { "threeD.revolve" }, json!({}));
            if copies {
                apply(&mut s, "distort.transform", json!({"moveH": 60.0, "copies": 1}));
            }
            if adjusted {
                apply(&mut s, "adjust.brightnessContrast", brighter());
            }
            s
        };
        let plain = drawn(&build(false).doc().unwrap().doc);
        exports_and_expands_as_drawn(&mut build(true), &plain, &format!("copies: {copies}"));
    }
}

/// A color adjustment recolors the facets of Vector Bevel, before it or after it in the list.
#[test]
fn an_adjustment_recolors_the_facets_of_a_vector_bevel_everywhere() {
    for first in [false, true] {
        let mut s = subject("path");
        if first {
            apply(&mut s, "adjust.brightnessContrast", brighter());
        }
        apply(&mut s, effects::VECTOR_BEVEL, json!({}));
        let plain = {
            let mut s = subject("path");
            apply(&mut s, effects::VECTOR_BEVEL, json!({}));
            drawn(&s.doc().unwrap().doc)
        };
        if !first {
            apply(&mut s, "adjust.brightnessContrast", brighter());
        }
        exports_and_expands_as_drawn(&mut s, &plain, &format!("adjusted first: {first}"));
    }
}

/// Vector Halftone too fine to make dots of the object leaves its color adjustment on, with and
/// without a 3D effect, on the canvas and in exports.
#[test]
fn an_adjustment_shows_beside_a_halftone_too_fine_to_draw() {
    for solid in [false, true] {
        let build = |adjusted: bool| {
            let mut s = subject("path");
            if solid {
                apply(&mut s, "threeD.extrude", json!({"depth": 30.0}));
            }
            apply(&mut s, effects::addons::halftone::HALFTONE, json!({"frequency": 300.0}));
            if adjusted {
                apply(&mut s, "adjust.brightnessContrast", brighter());
            }
            s.doc().unwrap().doc.clone()
        };
        let (plain, adjusted) = (drawn(&build(false)), build(true));
        let canvas = drawn(&adjusted);
        let shown = differ(&canvas, &plain);
        assert!(shown > 0, "3D: {solid}: the canvas shows the adjustment");
        let n = differ(&canvas, &drawn(&effects::bake_document(&adjusted).unwrap()));
        assert!(n < shown / 10, "3D: {solid}: exported, {n} channels differ");
    }
}

/// A color adjustment on one of the object's fills, or on a member of its group, recolors the paint that
/// the faces of a 3D effect or Vector Bevel are shaded from, on the canvas and everywhere else.
#[test]
fn an_adjustment_inside_the_object_recolors_its_shaded_faces_everywhere() {
    for what in ["path", "type", "group"] {
        for effect in [effects::VECTOR_BEVEL, "threeD.extrude", "threeD.revolve"] {
            let build = |adjusted: bool| {
                let mut s = subject(what);
                if adjusted {
                    let id = s.doc().unwrap().selection.objects[0];
                    let adjust = vectorcraft_doc::Effect { id: "adjust.hueSaturation".into(), params: json!({"hue": 120}), visible: true };
                    s.edit("Adjust", |d, _| {
                        let n = d.node_mut(id).unwrap();
                        if what == "group" {
                            for c in n.children_mut().unwrap() {
                                std::sync::Arc::make_mut(c).appearance.effects.push(adjust.clone());
                            }
                        } else {
                            // Type is painted by its characters until it has a fill of its own.
                            if n.appearance.items.is_empty() {
                                let blue = vectorcraft_doc::color::Color::rgb8(0x33, 0x66, 0xcc);
                                let own = vectorcraft_doc::color::Paint::solid(blue);
                                n.appearance.items = vectorcraft_doc::Appearance::basic(own, vectorcraft_doc::color::Paint::None, 0.0).items;
                            }
                            let fill = n.appearance.items.iter_mut().find(|i| matches!(i, vectorcraft_doc::AppearanceItem::Fill(_)));
                            fill.unwrap().effects_mut().push(adjust);
                        }
                        Ok(())
                    })
                    .unwrap();
                }
                apply(&mut s, effect, json!({}));
                s
            };
            let plain = drawn(&build(false).doc().unwrap().doc);
            exports_and_expands_as_drawn(&mut build(true), &plain, &format!("{what}, {effect}"));
        }
    }
}
