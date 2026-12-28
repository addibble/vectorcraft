//! `ui.widgets`: the widgets of the main window that assistive technology reads, as
//! `craft::automation::access::inspect` lists them.

use std::path::Path;

use craft::automation::access::{DEFAULT_LIMIT, NO_TREE, inspect};
#[cfg(not(target_arch = "wasm32"))]
use craft::ui::runtime::egui::access::NodeKey;
use craft::ui::runtime::windows::WindowHost;
use egui::ViewportId;
use serde_json::{Value, json};

use crate::VectorcraftApp;

/// The recent files that the request may not read, whose names the window shows.
struct HiddenFiles(Vec<String>);

impl HiddenFiles {
    fn of(app: &VectorcraftApp) -> Self {
        Self(app.ui.recent_files.iter().filter(|path| !super::readable(path)).cloned().collect())
    }

    /// Whether `widget` names one of the files: by its path in any text, or by its name as the text of a control to
    /// press, which is how File › Open Recent Files and the Home screen list them. A layer may have the name of a file.
    fn are_named_by(&self, widget: &Value) -> bool {
        let texts = || ["label", "value", "description"].into_iter().filter_map(|field| widget[field].as_str());
        let pressed = widget["clickable"] == true;
        self.0.iter().any(|path| {
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
            texts().any(|text| text.contains(path.as_str()) || (pressed && text.contains(name)))
        })
    }
}

/// `ui.widgets {query?, role?, focused?, limit?}`: `{widgets, count, truncated}`, without the controls that `ui.find`
/// does not find and, under a read root, without the recent files outside it. A window that keeps no access tree yet
/// keeps one from the first request on, which is answered `{widgets: [], count: 0, truncated: false, pending: true}`.
pub(super) fn list(app: &VectorcraftApp, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    let host = WindowHost::of(ctx);
    // `count` and `limit` are of the widgets that stay, so all are read. A `limit` of the wrong type is refused there.
    let limit = params["limit"].as_u64();
    let mut all = params.clone();
    if params.is_null() {
        all = json!({});
    }
    if (params["limit"].is_null() || limit.is_some())
        && let Some(fields) = all.as_object_mut()
    {
        fields.insert("limit".into(), json!(u32::MAX));
    }
    let mut widgets = match inspect(&host, ViewportId::ROOT, &all) {
        Err(error) if error == NO_TREE => {
            host.keep_access_tree();
            ctx.request_repaint();
            return Ok(json!({"widgets": [], "count": 0, "truncated": false, "pending": true}));
        }
        reply => match reply?["widgets"].take() {
            Value::Array(widgets) => widgets,
            _ => vec![],
        },
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(tree) = host.access_tree_view(ViewportId::ROOT)
        && let Some(is_hidden) = crate::artcraft_account::hidden_in(app, ctx, &tree, true)
    {
        let key = |widget: &Value| widget["id"].as_str().and_then(|id| id.parse().ok()).map(NodeKey::from_raw);
        widgets.retain(|widget| key(widget).is_some_and(|key| !is_hidden(key)));
    }
    let files = HiddenFiles::of(app);
    widgets.retain(|widget| !files.are_named_by(widget));
    let count = widgets.len();
    widgets.truncate(limit.unwrap_or(DEFAULT_LIMIT).try_into().unwrap_or(usize::MAX));
    Ok(json!({"truncated": count > widgets.len(), "widgets": widgets, "count": count}))
}
