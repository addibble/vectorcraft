//! The control channel's `ui.widgets` names what the window last showed and where, so a script can
//! find a menu or a button and click it with `ui.click` as a person does.

use serde_json::{Value, json};
use vectorcraft_engine::Session;

use crate::{Services, VectorcraftApp};

/// `method` with `params` handled as the channel handles it.
fn request(app: &mut VectorcraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = craft::automation::ControlRequest::new(method, params);
    match crate::control::handle(app, ctx, &req) {
        craft::automation::Reply::Done(r) => r,
        _ => panic!("{method} is answered at once"),
    }
}

/// One frame of the app in a 1600 × 900 window.
fn frame(app: &mut VectorcraftApp, ctx: &egui::Context) {
    let time = ctx.input(|i| i.time) + 0.05;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
    crate::testing::app_frame(app, ctx, egui::RawInput { time: Some(time), focused: true, screen_rect: Some(screen), ..Default::default() });
}

/// An app with a document in a window whose access tree is off, as the web build's page starts.
fn app() -> (VectorcraftApp, egui::Context) {
    let ctx = crate::testing::ui_context();
    let mut app = crate::testing::windowed_in(VectorcraftApp::new(Session::new(), Services::default()), &ctx);
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    for _ in 0..2 {
        frame(&mut app, &ctx);
    }
    (app, ctx)
}

/// The widgets of an answer.
fn listed(answer: &Value) -> &Vec<Value> {
    answer["result"]["widgets"].as_array().unwrap_or_else(|| panic!("widgets: {answer}"))
}

/// Without a kept access tree the first request answers that the widgets are pending and starts
/// keeping one; after a frame the window's widgets are named, each with a role, a rect on the
/// window and whether it is enabled and covered, and `label` keeps those whose name contains it.
#[test]
fn ui_widgets_names_the_window_s_widgets_once_the_tree_is_kept() {
    let (mut app, ctx) = app();
    let first = request(&mut app, &ctx, "ui.widgets", json!({}));
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["result"]["pending"], true, "no tree was kept yet: {first}");
    frame(&mut app, &ctx);
    let all = request(&mut app, &ctx, "ui.widgets", json!({}));
    assert!(all["result"].get("pending").is_none(), "{all}");
    let widgets = listed(&all);
    assert!(widgets.len() > 10, "the window's widgets: {widgets:?}");
    for w in widgets {
        let rect: Vec<f64> = w["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert!(rect.len() == 4 && rect[2] > 0.0 && rect[3] > 0.0, "{w}");
        assert!(w["role"].is_string() && w["label"].is_string() && w["enabled"].is_boolean() && w["covered"].is_boolean(), "{w}");
    }
    let some = widgets.iter().find_map(|w| w["label"].as_str().filter(|l| l.len() > 2)).expect("a named widget").to_string();
    let only = request(&mut app, &ctx, "ui.widgets", json!({"label": some}));
    let only = listed(&only);
    assert!(!only.is_empty(), "the widget named {some:?} is listed");
    assert!(only.iter().all(|w| w["label"].as_str().unwrap().contains(&some) || w["value"].as_str().is_some_and(|v| v.contains(&some))), "{only:?}");
    assert!(listed(&request(&mut app, &ctx, "ui.widgets", json!({"label": "\u{0}"}))).is_empty());
}

/// A `label` that is no string is refused.
#[test]
fn ui_widgets_refuses_a_label_that_is_no_string() {
    let (mut app, ctx) = app();
    let r = request(&mut app, &ctx, "ui.widgets", json!({"label": 3}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("`label` must be a string"), "{r}");
}
