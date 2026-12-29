//! The page's own buttons on the Contextual Task Bar (`vectorcraft:taskBar`, docs/web-embed.md), for the selections each
//! names. A click is the page's: it is noted with the objects selected, and nothing runs here.

use std::borrow::Cow;
use std::sync::Arc;

use craft::behavior::IconId;
use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};
use craft::ui::primitives::{IconSpec, has_icon};
use egui::Ui;
use vectorcraft_doc::{Node, NodeId, NodeKind};

use super::panels::{self, HostPanel};
use crate::VectorcraftApp;

/// A button of the page's on the Contextual Task Bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    /// The page's name for it.
    pub id: String,
    /// What it says, in the user's language.
    pub label: String,
    /// One of the app's icons, by name.
    pub icon: Option<String>,
    pub when: When,
    /// Only for a linked picture: the image selected, or the one image a clip group holds directly.
    pub linked: bool,
    pub enabled: bool,
    /// The page's panel ([`super::panels`]) this opens and closes under the bar, in place of telling the page.
    pub panel: Option<String>,
}

/// The selection an action shows for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// One image, with a selection tool.
    Image,
    /// One clip group, with a selection tool.
    ClipGroup,
}

/// A click on an action: its id, and the objects selected then.
pub type Click = (String, Vec<NodeId>);

/// The page's actions for the selection.
pub(crate) fn offered(app: &VectorcraftApp) -> Vec<Action> {
    if app.host_page.task_bar.is_empty() || !vectorcraft_tools::catalog::is_selection_tool(app.session.tool_id()) {
        return vec![];
    }
    let Some(st) = app.session.active() else { return vec![] };
    let [id] = st.selection.objects[..] else { return vec![] };
    let Some(node) = st.doc.node(id) else { return vec![] };
    let image = |node: &&Node| matches!(node.kind, NodeKind::Image(_));
    let (when, picture) = match &node.kind {
        NodeKind::Image(_) => (When::Image, Some(node)),
        NodeKind::Group { clip: true, .. } => {
            let mut images = node.children().into_iter().flatten().map(|child| &**child).filter(image);
            (When::ClipGroup, images.next().filter(|_| images.next().is_none()))
        }
        _ => return vec![],
    };
    let linked = picture.is_some_and(|node| matches!(&node.kind, NodeKind::Image(im) if im.link.is_some()));
    app.host_page.task_bar.iter().filter(|action| action.when == when && (linked || !action.linked)).cloned().collect()
}

/// The page's panel that is open under the bar, and what it holds: the bar shows it again when either changes.
pub(crate) fn popover(app: &VectorcraftApp) -> Option<Arc<HostPanel>> {
    app.host_page.panels.open.as_deref().and_then(|id| panels::task_bar_panel(app, id))
}

/// Shows `actions`, each a button like the bar's own. Returns whether a panel is open under one.
pub(crate) fn show(app: &mut VectorcraftApp, ui: &mut Ui, actions: &[Action]) -> bool {
    let mut open = false;
    for action in actions {
        let mut button = Button::new(action.label.clone()).variant(Variant::SECONDARY).enabled(action.enabled);
        if let Some(icon) = action.icon.clone().map(|name| IconId::from(Cow::Owned(name))).filter(has_icon) {
            button = button.icon(IconSpec::svg(icon));
        }
        let shown = button.show(ui);
        if let Some(panel) = action.panel.as_deref().and_then(|id| panels::task_bar_panel(app, id)) {
            open |= panels::task_bar_popover(app, ui, &shown.response, action.enabled && shown.clicked(), &panel);
        } else if shown.clicked() {
            let selected = app.session.active().map(|st| st.selection.objects.clone()).unwrap_or_default();
            app.host_page.task_bar_clicked.push((action.id.clone(), selected));
        }
    }
    open
}
