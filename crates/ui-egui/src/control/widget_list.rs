//! The control channel's `ui.widgets`: every widget the window last presented that assistive
//! technology names (menu titles and items, buttons, tools, fields), with its role, name, value and
//! where it is in window points. A script finds a menu or a button by its name and clicks it with
//! `ui.click`, as a person would, instead of running the command behind it.
//!
//! The names come from the access tree the window host keeps of the last presented frame
//! ([`WindowHost::access_tree_view`]), as `ui.find` reads it: a hidden node, one below it and one
//! behind an open modal are not listed. A host without a control server (the web build's page)
//! keeps no tree until asked: the first request turns keeping on and answers `{pending: true}`, and
//! a request after the next frame has the widgets. Under a read root the reply hides what every
//! reply hides ([`super::hide_in_reply`]: libraries and recovery folders outside it), and the
//! recent files outside it.

use std::collections::HashMap;

use craft::ui::runtime::access::Role;
use craft::ui::runtime::egui::access::{AccessTree, NodeKey, name};
use craft::ui::runtime::windows::WindowHost;
use serde::Serialize;
use serde_json::{Value, json};

/// One widget of the last presented frame.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Widget {
    /// Its role: the name of AccessKit's `Role` (`Button`, `MenuItem`, `TextInput`…).
    pub role: String,
    /// Its name as a screen reader reads it: its own label, else that of a widget that labels it,
    /// else the text of a label.
    pub label: String,
    /// Its value (a field's text, a slider's number), when it has one other than its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Left, top, width and height.
    pub rect: [f32; 4],
    /// Does it take clicks (not disabled)?
    pub enabled: bool,
    /// Is another layer (a menu, a popup) over its middle, so a click there would reach that layer
    /// instead?
    pub covered: bool,
}

/// The recent files a request under a read root may not read, as the window names them: their
/// full path (a Recent Files row's tooltip) and their file name (the row, and File › Open Recent
/// Files' item), as `file.recentFiles` leaves them out.
#[derive(Default)]
struct Hidden {
    paths: Vec<String>,
    names: Vec<String>,
}

impl Hidden {
    fn of(app: &crate::VectorcraftApp) -> Self {
        let mut hidden = Hidden::default();
        for path in crate::io::recent_files(app).iter().filter(|p| vectorcraft_engine::file_access::check_read(p).is_err()) {
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            hidden.paths.push(path.clone());
            hidden.names.push(name);
        }
        hidden
    }

    /// Does `text` hold one of the files' paths?
    fn holds_a_path(&self, text: &str) -> bool {
        self.paths.iter().any(|p| text.contains(p.as_str()))
    }

    /// Does `text` read as one of the files' names (a menu item's name before its shortcut too)?
    fn is_a_name(&self, text: &str) -> bool {
        let t = text.trim();
        self.names.iter().any(|n| t == n || t.strip_prefix(n.as_str()).is_some_and(|rest| rest.starts_with(char::is_whitespace)))
    }

    /// Does the reply list `widget`: does it name no hidden recent file? A full path hides any
    /// widget; a bare file name only a button or a menu item, which is how the window lists recent
    /// files (the Home screen's rows, File › Open Recent Files), so a layer of that name stays.
    fn shows(&self, widget: &Widget) -> bool {
        let row = matches!(widget.role.as_str(), "Button" | "MenuItem" | "MenuItemCheckBox" | "MenuItemRadio" | "Link");
        let names = |text: &str| self.holds_a_path(text) || (row && self.is_a_name(text));
        !names(&widget.label) && !widget.value.as_deref().is_some_and(names)
    }
}

/// `ui.widgets {label?}`: the widgets of the last presented frame, those whose name or value
/// contains `label` when given; `{pending: true}` while the host keeps no tree yet, which it then
/// starts keeping.
pub(crate) fn widgets(app: &crate::VectorcraftApp, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    let label = match params.get("label") {
        None | Some(Value::Null) => None,
        Some(Value::String(l)) => Some(l.clone()),
        Some(_) => return Err("`label` must be a string".into()),
    };
    let host = WindowHost::of(ctx);
    let Some(tree) = host.access_tree_view(egui::ViewportId::ROOT) else {
        host.keep_access_tree();
        ctx.request_repaint();
        return Ok(json!({"widgets": [], "pending": true}));
    };
    let hidden = Hidden::of(app);
    let chosen: Vec<Widget> = of_tree(ctx, &tree)
        .into_iter()
        .filter(|w| hidden.shows(w))
        .filter(|w| label.as_deref().is_none_or(|l| w.label.contains(l) || w.value.as_deref().is_some_and(|v| v.contains(l))))
        .collect();
    Ok(json!({"widgets": chosen}))
}

/// The named widgets of `tree`, in the order it lists them.
pub(crate) fn of_tree(ctx: &egui::Context, tree: &AccessTree) -> Vec<Widget> {
    // The layer each widget of the last pass drew in, to tell whether another layer covers it.
    let layers: HashMap<NodeKey, egui::LayerId> = ctx.viewport(|viewport| {
        viewport.prev_pass.widgets.layers().flat_map(|(layer, rects)| rects.iter().map(move |w| (NodeKey::of(w.id), *layer))).collect()
    });
    let root = tree.root_key();
    tree.keys()
        .into_iter()
        .filter(|key| Some(*key) != root)
        .filter_map(|key| {
            let rect = tree.bounds_of(key).filter(|r| r.is_finite() && r.is_positive())?;
            let role = match tree.role_of(key)? {
                Role::Node(role) => format!("{role:?}"),
                _ => return None,
            };
            let value = tree
                .value_of(key)
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
                .or_else(|| tree.numeric_of(key).and_then(|n| n.value).filter(|v| v.is_finite()).map(|v| v.to_string()));
            let label = name(tree, key).map(str::to_string).or_else(|| (role == "Label").then(|| value.clone()).flatten());
            if label.is_none() && value.is_none() {
                return None;
            }
            let value = value.filter(|v| label.as_ref() != Some(v));
            let covered = layers.get(&key).is_some_and(|layer| ctx.layer_id_at(rect.center()).is_some_and(|top| top != *layer));
            Some(Widget {
                role,
                label: label.unwrap_or_default(),
                value,
                rect: [rect.left(), rect.top(), rect.width(), rect.height()],
                enabled: !tree.is_disabled_key(key),
                covered,
            })
        })
        .collect()
}
