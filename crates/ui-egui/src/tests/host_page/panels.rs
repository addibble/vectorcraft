//! The panels a page fills (`vectorcraft:panel`): drawn with VectorCraft's own widgets, as a
//! popover from the page's task bar action or a docked panel, and every click and change handed to
//! the page with the panel, the item and (for a click) what was selected.

use egui::{Key, Modifiers, Ui, vec2};
use serde_json::json;
use vectorcraft_engine::Session;

use crate::host_page::panels::{HostButton, HostItem, HostListItem, HostPanel, HostPanelAnchor, HostPanelEvent, Tone, close_panel, show_panel};
use crate::host_page::task_bar::{Action, When};
use crate::tests::panel_harness::Panel;
use crate::tests::taskbar::on_canvas;
use crate::{Services, VectorcraftApp};

fn button(id: &str, label: &str, enabled: bool) -> HostButton {
    HostButton { id: id.into(), label: label.into(), primary: false, enabled, icon: None }
}

/// A document with one picture selected with the Selection tool, and the page's task bar action
/// for it naming panel `panel`.
fn picture_with_action(panel: Option<&str>) -> VectorcraftApp {
    let mut app = VectorcraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let raw = [90u8, 120, 200, 255].repeat(20 * 20);
    let image =
        craft_image_codecs::Image::from_raw(20, 20, craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8, raw).unwrap();
    let png = craft_image_codecs::encode(&image, craft_image_codecs::Format::Png, &craft_image_codecs::EncodeOptions::default()).unwrap();
    app.run("file.place", json!({"name": "p.png", "dataBase64": vectorcraft_format::base64_encode(&png), "link": false, "at": [200, 150]})).unwrap();
    app.run("tool.select", json!({"tool": "selection"})).unwrap();
    app.host_page.task_bar = vec![Action {
        id: "fill".into(),
        label: "Generative Fill".into(),
        icon: None,
        when: When::Image,
        linked: false,
        enabled: true,
        panel: panel.map(String::from),
    }];
    app
}

fn popover(content: Vec<HostItem>) -> HostPanel {
    HostPanel { id: "fill".into(), title: "Generative Fill".into(), anchor: HostPanelAnchor::TaskBar, content }
}

/// Docked panel `panel`'s body, as the docking system draws it, then the end of the app's pass.
fn body(app: &mut VectorcraftApp, ui: &mut Ui, panel: &str) {
    crate::host_page::panels::show_docked(app, ui, panel);
    crate::host_page::panels::end_stale_focus(app, ui.ctx());
}

/// Docked panel `host:<id>`'s body in the panel harness.
fn docked(app: VectorcraftApp, id: &'static str) -> Panel {
    let draw: fn(&mut VectorcraftApp, &mut Ui) = match id {
        "fill" => |app, ui| body(app, ui, "host:fill"),
        "short" => |app, ui| body(app, ui, "host:short"),
        "ask" => |app, ui| body(app, ui, "host:ask"),
        // "queue"
        _ => |app, ui| body(app, ui, "host:queue"),
    };
    Panel::new(app, draw)
}

/// A task bar action naming a panel opens it as a popover under the bar, and closes it again,
/// without telling the page the action was clicked; a click in the popover is the page's, with what
/// was selected; a disabled button there tells it nothing.
#[test]
fn a_task_bar_action_opens_its_panel_and_the_page_hears_its_buttons() {
    let mut app = picture_with_action(Some("fill"));
    show_panel(
        &mut app,
        popover(vec![
            HostItem::Text { text: "Paint black over what to replace.".into(), tone: Tone::Hint },
            HostItem::Row(vec![button("setup", "Set Up", true), button("remove", "Remove Setup", false)]),
        ]),
    );
    on_canvas(&mut app, |rig| {
        assert!(rig.target("Set Up").is_none(), "closed until the action is clicked");
        rig.click("Generative Fill");
        assert!(rig.app().host_page.task_bar_clicked.is_empty(), "the action opened its panel, the page heard no click");
        assert!(rig.target("Set Up").is_some(), "the panel is open");

        rig.click("Remove Setup");
        assert!(rig.app().host_page.panels.events.is_empty(), "a disabled button tells the page nothing");
        rig.click("Set Up");
        let selection = rig.app().session.active().unwrap().selection.objects.clone();
        assert_eq!(rig.app().host_page.panels.events, vec![HostPanelEvent::Click { panel: "fill".into(), id: "setup".into(), selection }]);

        rig.click("Generative Fill");
        assert!(rig.target("Set Up").is_none(), "the action closes it again");
    });
}

/// A task bar popover stays open while a step selects something else for a moment (and its button
/// isn't drawn), and comes back with the picture's button; Escape closes it.
#[test]
fn a_task_bar_popover_outlasts_a_moments_other_selection() {
    let mut app = picture_with_action(Some("fill"));
    let image = app.session.active().unwrap().selection.objects[0].0;
    show_panel(&mut app, popover(vec![HostItem::Button(button("setup", "Set Up", true))]));
    on_canvas(&mut app, |rig| {
        rig.click("Generative Fill");
        assert!(rig.target("Set Up").is_some());
        let r = rig.app().run("shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
        rig.app().run("select.set", json!({"ids": [r["id"]]})).unwrap();
        assert!(rig.target("Set Up").is_none(), "not drawn without the picture's button");
        assert_eq!(rig.app().host_page.panels.open.as_deref(), Some("fill"), "but kept open");
        rig.app().run("select.set", json!({"ids": [image]})).unwrap();
        assert!(rig.target("Set Up").is_some(), "open again with the picture's button");
        rig.fx.key(Key::Escape, Modifiers::NONE);
        assert!(rig.target("Set Up").is_none(), "Escape closes it");
        assert_eq!(rig.app().host_page.panels.open, None);
    });
}

/// A task bar popover the page closes stays closed when the page sends the panel again: only its
/// action opens it.
#[test]
fn a_popover_the_page_closed_stays_closed_when_sent_again() {
    let mut app = picture_with_action(Some("fill"));
    let panel = popover(vec![HostItem::Button(button("setup", "Set Up", true))]);
    show_panel(&mut app, panel.clone());
    on_canvas(&mut app, |rig| {
        rig.click("Generative Fill");
        assert!(rig.target("Set Up").is_some());
        close_panel(&mut rig.app(), "fill");
        assert!(rig.target("Set Up").is_none());
        show_panel(&mut rig.app(), panel);
        assert!(rig.target("Set Up").is_none(), "closed by the page, it waits for its action");
    });
}

/// A docked panel opens as any panel does (`window.panel`), floating tall enough for a form the
/// first time and staying in front when shown again (its page shows it from a button pressed to
/// see it); it leaves the dock when the page closes it.
#[test]
fn a_docked_panel_floats_stays_in_front_and_closes() {
    let mut app = picture_with_action(None);
    show_panel(&mut app, HostPanel { id: "short".into(), title: "Left Short".into(), anchor: HostPanelAnchor::Dock, content: vec![] });
    app.run("window.panel", json!({"panel": "host:short"})).unwrap();
    assert!(crate::panel_docking::visible(&app, "host:short"), "it shows");
    let window = crate::panel_docking::floating_window(crate::panel_docking::layout_of(&app.ui), "host:short").map(|w| w.rect);
    assert_eq!(window.map(|r| r.height()), Some(crate::host_page::panels::FLOAT_HEIGHT as f32), "it floats tall enough for a form");
    app.run("window.panel", json!({"panel": "host:short"})).unwrap();
    assert!(crate::panel_docking::visible(&app, "host:short"), "shown again, it stays");
    close_panel(&mut app, "short");
    assert!(app.host_page.panels.panels.is_empty());
    assert!(!crate::panel_docking::visible(&app, "host:short"), "closed, it leaves the dock");
}

/// A docked panel's checkbox tells the page of its change; the page's panel sent again is drawn
/// again as it says.
#[test]
fn a_docked_panels_checkbox_tells_the_page() {
    let mut app = picture_with_action(None);
    let list = |checked: bool| HostPanel {
        id: "short".into(),
        title: "Left Short".into(),
        anchor: HostPanelAnchor::Dock,
        content: vec![HostItem::Checkbox { id: "king".into(), label: "King of hearts".into(), checked, enabled: true }],
    };
    show_panel(&mut app, list(true));
    let mut panel = docked(app, "short");
    panel.click("King of hearts");
    assert_eq!(panel.app().host_page.panels.events, vec![HostPanelEvent::Change { panel: "short".into(), id: "king".into(), value: json!(false) }]);
}

/// A text area keeps what the user types: the page hears each change, the limit holds, and the page
/// sending the panel again doesn't undo the typing while the field has the keyboard.
#[test]
fn a_panel_sent_again_drops_the_values_of_the_text_areas_it_no_longer_has() {
    let mut app = picture_with_action(None);
    let area = |id: &str| HostItem::TextArea { id: id.into(), label: id.into(), value: id.into(), placeholder: String::new(), max_chars: 100 };
    let panel = |content| HostPanel { id: "ask".into(), title: "Ask".into(), anchor: HostPanelAnchor::Dock, content };
    show_panel(&mut app, panel(vec![area("a"), area("b")]));
    assert_eq!(app.host_page.panels.texts.len(), 2);
    show_panel(&mut app, panel(vec![area("b")]));
    assert_eq!(app.host_page.panels.texts.len(), 1, "{:?}", app.host_page.panels.texts);
    assert!(app.host_page.panels.texts.values().all(|v| v == "b"));
}

#[test]
fn a_text_area_keeps_what_is_typed() {
    let mut app = picture_with_action(None);
    let panel = |value: &str| HostPanel {
        id: "ask".into(),
        title: "Ask".into(),
        anchor: HostPanelAnchor::Dock,
        content: vec![HostItem::TextArea {
            id: "instructions".into(),
            label: "Instructions".into(),
            value: value.into(),
            placeholder: String::new(),
            max_chars: 5,
        }],
    };
    show_panel(&mut app, panel(""));
    let mut p = docked(app, "ask");
    p.focus("Instructions");
    p.frame();
    assert_eq!(p.app().host_page.panels.focused.as_deref(), Some("ask/instructions"), "the field has the keyboard");
    p.type_text("Keep the sky");
    assert_eq!(p.app().host_page.panels.texts.get("ask/instructions").map(String::as_str), Some("Keep "), "at most 5 characters");
    assert_eq!(
        p.app().host_page.panels.events.last(),
        Some(&HostPanelEvent::Change { panel: "ask".into(), id: "instructions".into(), value: json!("Keep ") })
    );

    let mut app = p.app();
    show_panel(&mut app, panel("from the page"));
    assert_eq!(app.host_page.panels.texts.get("ask/instructions").map(String::as_str), Some("Keep "), "the field being edited keeps its text");
    app.host_page.panels.focused = None;
    show_panel(&mut app, panel("from the page"));
    assert_eq!(app.host_page.panels.texts.get("ask/instructions").map(String::as_str), Some("from the page"));
}

/// A text area whose panel stops drawing while it has the keyboard (the user closed the panel)
/// gives the page its last text, and lets go of the keyboard, so the page's next value is taken.
#[test]
fn a_text_area_that_stops_drawing_tells_its_text_and_lets_go() {
    let mut app = picture_with_action(None);
    let panel = |value: &str| HostPanel {
        id: "ask".into(),
        title: "Ask".into(),
        anchor: HostPanelAnchor::Dock,
        content: vec![HostItem::TextArea {
            id: "instructions".into(),
            label: "Instructions".into(),
            value: value.into(),
            placeholder: String::new(),
            max_chars: 0,
        }],
    };
    show_panel(&mut app, panel(""));
    let mut p = docked(app, "ask");
    p.focus("Instructions");
    p.frame();
    assert_eq!(p.app().host_page.panels.focused.as_deref(), Some("ask/instructions"));
    p.app().host_page.panels.texts.insert("ask/instructions".into(), "Sky".into());
    p.app().host_page.panels.events.clear();
    // The panel stops drawing (no longer a docked one), its field holding the keyboard.
    show_panel(&mut p.app(), HostPanel { anchor: HostPanelAnchor::TaskBar, ..panel("") });
    p.frame();
    let mut app = p.app();
    assert_eq!(app.host_page.panels.focused, None, "the field let go of the keyboard");
    assert_eq!(app.host_page.panels.events, vec![HostPanelEvent::Change { panel: "ask".into(), id: "instructions".into(), value: json!("Sky") }]);
    show_panel(&mut app, panel("from the page"));
    assert_eq!(app.host_page.panels.texts.get("ask/instructions").map(String::as_str), Some("from the page"));
}

/// A text area the page takes out of a panel while it has the keyboard lets go of it, and the page hears nothing more of
/// it: no empty text.
#[test]
fn a_text_area_the_page_removes_while_edited_says_nothing() {
    let mut app = picture_with_action(None);
    let panel = |content| HostPanel { id: "ask".into(), title: "Ask".into(), anchor: HostPanelAnchor::Dock, content };
    let field = HostItem::TextArea {
        id: "instructions".into(),
        label: "Instructions".into(),
        value: String::new(),
        placeholder: String::new(),
        max_chars: 100,
    };
    show_panel(&mut app, panel(vec![field]));
    let mut p = docked(app, "ask");
    p.focus("Instructions");
    p.type_text("Sky");
    assert_eq!(p.app().host_page.panels.focused.as_deref(), Some("ask/instructions"));
    p.app().host_page.panels.events.clear();
    show_panel(&mut p.app(), panel(vec![HostItem::Text { text: "Working".into(), tone: Tone::Plain }]));
    assert_eq!(p.app().host_page.panels.focused, None);
    p.frame();
    assert_eq!(p.app().host_page.panels.events, vec![]);
}

/// A button with one of the app's icons shows the icon, its label its name to a screen reader, and
/// the page hears its click as any button's; disabled, it isn't heard. An icon the app doesn't have
/// shows the label.
#[test]
fn a_button_with_an_icon_is_named_by_its_label_and_heard() {
    let mut app = picture_with_action(None);
    let row = |enabled: bool| HostPanel {
        id: "fill".into(),
        title: "Generative Fill".into(),
        anchor: HostPanelAnchor::Dock,
        content: vec![HostItem::Row(vec![
            button("paint", "Paint Inpaint Mask", true),
            HostButton { icon: Some("trash-2".into()), ..button("remove", "Remove", enabled) },
            HostButton { icon: Some("no-such-icon".into()), ..button("other", "Other", true) },
        ])],
    };
    show_panel(&mut app, row(true));
    let mut p = docked(app, "fill");
    assert!(p.painted("Other").len() == 1, "an unknown icon shows its label");
    assert!(p.painted("Remove").is_empty(), "a known icon shows in place of its label");
    p.click("Remove");
    {
        let app = p.app();
        assert!(
            matches!(app.host_page.panels.events.as_slice(), [HostPanelEvent::Click { panel, id, .. }] if panel == "fill" && id == "remove"),
            "{:?}",
            app.host_page.panels.events
        );
    }
    p.app().host_page.panels.events.clear();
    show_panel(&mut p.app(), row(false));
    p.frame();
    assert!(!p.enabled("Remove"));
    assert!(p.app().host_page.panels.events.is_empty(), "disabled, it isn't heard");
}

/// A list row's buttons stay at its right, beside its text however long: the text wraps in the
/// width they leave, so no button is pushed out of the panel or onto a line of its own.
#[test]
fn a_list_rows_buttons_stay_beside_its_text_however_long() {
    let mut app = picture_with_action(None);
    let long = "A harbor at dawn on the second page: Waiting. “Continue the sky to every edge of the card and keep the aircraft exactly as it is.”";
    let row = |id: &str, text: &str| HostListItem {
        id: id.into(),
        text: text.into(),
        tone: Tone::Plain,
        buttons: vec![button("cancel", &format!("Cancel {id}"), true)],
    };
    show_panel(
        &mut app,
        HostPanel {
            id: "queue".into(),
            title: "Queue".into(),
            anchor: HostPanelAnchor::Dock,
            content: vec![HostItem::List(vec![row("one", long), row("two", "Short")])],
        },
    );
    let mut p = docked(app, "queue");
    p.room(vec2(300.0, 600.0));
    p.frame();
    let (a, b) = (p.rect("Cancel one"), p.rect("Cancel two"));
    // Both at the rows' right edge, inside the panel, whatever their text's length.
    assert!((a.right() - b.right()).abs() < 0.5, "the Cancels share the rows' right edge ({} and {})", a.right(), b.right());
    assert!(a.right() <= 300.0 && a.left() > 0.0);
    // The long row's text wraps beside its Cancel: the next row starts lines below it.
    assert!(b.top() - a.top() > 2.0 * a.height(), "the long row is several lines high ({} between the rows)", b.top() - a.top());
    p.click("Cancel one");
    assert!(matches!(p.app().host_page.panels.events.last(), Some(HostPanelEvent::Click { id, .. }) if id == "one/cancel"));
}

/// A docked panel the page sends again for the task bar leaves the dock, with no empty tab behind.
#[test]
fn a_docked_panel_moved_to_the_task_bar_leaves_the_dock() {
    let mut app = picture_with_action(Some("short"));
    let panel = |anchor| HostPanel { id: "short".into(), title: "Left Short".into(), anchor, content: vec![] };
    show_panel(&mut app, panel(HostPanelAnchor::Dock));
    app.run("window.panel", json!({"panel": "host:short"})).unwrap();
    assert!(crate::panel_docking::visible(&app, "host:short"));
    show_panel(&mut app, panel(HostPanelAnchor::TaskBar));
    assert!(!crate::panel_docking::visible(&app, "host:short"), "out of the dock");
    assert_eq!(app.host_page.panels.panels.len(), 1, "it is the page's still");
}

/// The page hears a text area's text once more as the keyboard goes to another one, drawn before it or after.
#[test]
fn a_text_area_tells_its_text_as_another_takes_the_keyboard() {
    let area = |id: &str| HostItem::TextArea { id: id.into(), label: id.into(), value: String::new(), placeholder: String::new(), max_chars: 0 };
    for (from, to) in [("Upper", "Lower"), ("Lower", "Upper")] {
        let mut app = picture_with_action(None);
        let content = vec![area("Upper"), area("Lower")];
        show_panel(&mut app, HostPanel { id: "ask".into(), title: "Ask".into(), anchor: HostPanelAnchor::Dock, content });
        let mut p = docked(app, "ask");
        p.focus(from);
        p.type_text("Sky");
        p.app().host_page.panels.events.clear();
        p.focus(to);
        p.frame();
        let app = p.app();
        assert_eq!(app.host_page.panels.focused.as_deref(), Some(format!("ask/{to}").as_str()));
        let told = HostPanelEvent::Change { panel: "ask".into(), id: from.into(), value: json!("Sky") };
        assert_eq!(app.host_page.panels.events, vec![told], "{from} to {to}");
    }
}

#[test]
fn drawing_a_host_panel_reuses_its_content_until_replaced() {
    use crate::host_page::panels;
    let mut app = picture_with_action(Some("fill"));
    for anchor in [HostPanelAnchor::Dock, HostPanelAnchor::TaskBar] {
        let read = |app: &VectorcraftApp| match anchor {
            HostPanelAnchor::Dock => panels::docked(app, "host:fill").unwrap(),
            HostPanelAnchor::TaskBar => panels::task_bar_panel(app, "fill").unwrap(),
        };
        let panel = |label| HostPanel { anchor, ..popover(vec![HostItem::Button(button("ok", label, true))]) };
        show_panel(&mut app, panel("Apply"));
        let first = read(&app);
        let second = read(&app);
        assert!(std::ptr::eq(first.content.as_slice(), second.content.as_slice()), "copied the {anchor:?} panel");
        show_panel(&mut app, panel("Done"));
        assert_ne!(first.content, read(&app).content);
    }
}
