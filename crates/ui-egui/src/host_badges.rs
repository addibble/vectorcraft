//! Badges a host page puts on artboards (`vectorcraft:artboardBadges`, docs/web-embed.md,
//! host-only): a small icon in the corner of each artboard the page names, whose tooltip says what
//! the page has under way there. A badge is a hint for the pointer alone: the tool keeps every
//! click and drag over it. Nothing here is the document's: no undo step, nothing saved.

use craft::behavior::{CanvasView, HitLevel, HitPriority, HitShape, IconId, PartKey, Sense};
use craft::ui::canvas::{CanvasSpace, canvas_space};
use craft::ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, PartsCx, Role, Show as _};
use craft::ui::primitives::{IconSpec, PaintShape, StrokeWidth, has_icon};
use craft::ui::runtime::env::Label;
use craft::ui::style::{ComponentStyle, Metrics, StyleColor, StyleCx};
use craft_geom::{Point, Rect};
use egui::{Pos2, Rect as ScreenRect, Response, Vec2};

use crate::VectorcraftApp;
use crate::canvas::tool_adapter;

/// A badge's width at most, and the share of its artboard's shorter side it keeps to when the
/// artboard is drawn small, in points.
const SIZE: f32 = 24.0;
const SHARE: f32 = 0.35;
/// A badge narrower than this is not drawn: its artboard is a speck.
const SMALLEST: f32 = 7.0;
/// The icon a badge shows when the page names none, or one the app doesn't have.
const PLAIN: &str = "sparkles";

const BADGE: PartKey = PartKey::new("badge");

/// A badge the host page put on an artboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostBadge {
    /// The artboard's id in the document.
    pub artboard: u32,
    /// One of the app's icons, by name.
    pub icon: Option<String>,
    /// What its tooltip says, already in the user's language.
    pub tooltip: String,
}

/// The page's badges and the document they were put on ([`vectorcraft_engine::DocState::uid`]):
/// drawn only while it is active, since artboard ids are each document's own.
#[derive(Clone, Debug, Default)]
pub struct HostBadges {
    doc: u64,
    badges: Vec<HostBadge>,
}

/// Put `badges` on the artboards of the document `uid` names (`document.inspect`'s; `None`: the
/// active one), in place of every badge before them; none takes them all away. One whose artboard
/// the document hasn't got is kept and not drawn, so it shows if an undo brings the artboard back.
/// Badges for no open document are refused.
pub fn set_badges(app: &mut VectorcraftApp, uid: Option<u64>, badges: Vec<HostBadge>) -> Result<(), String> {
    let doc = match uid {
        Some(uid) => app.session.documents().iter().any(|st| st.uid == uid).then_some(uid),
        None => app.session.active().map(|st| st.uid),
    };
    if doc.is_none() && !badges.is_empty() {
        return Err(match uid {
            Some(uid) => format!("vectorcraft:artboardBadges: no open document has uid {uid}"),
            None => "vectorcraft:artboardBadges needs a document open".to_string(),
        });
    }
    app.ui.host_badges = HostBadges { doc: doc.unwrap_or_default(), badges };
    Ok(())
}

/// Where the badge of an artboard at `rect` is drawn: inside its corner that is the top right in an
/// unturned view. None for one too small, or off the canvas.
fn place(view: &CanvasView, rect: Rect) -> Option<ScreenRect> {
    let size = SIZE.min((rect.width().min(rect.height()) * view.zoom) as f32 * SHARE);
    if !size.is_finite() || size < SMALLEST {
        return None;
    }
    // From the corner towards the middle, so a turned view keeps it on the artboard.
    let inset = f64::from(size) * 0.7 / view.zoom;
    let at = ScreenRect::from_center_size(view.to_screen(Point::new(rect.x1 - inset, rect.y0 + inset)), Vec2::splat(size));
    at.intersects(view.rect).then_some(at)
}

/// The active document's badges on the canvas of `view`, each with its place.
pub(crate) fn placed<'a>(app: &'a VectorcraftApp, view: &CanvasView) -> Vec<(ScreenRect, &'a HostBadge)> {
    let Some(st) = app.session.active().filter(|st| st.uid == app.ui.host_badges.doc) else { return vec![] };
    let on = |badge: &HostBadge| st.doc.artboards.iter().find(|a| a.id == badge.artboard).and_then(|a| place(view, a.rect));
    app.ui.host_badges.badges.iter().filter_map(|b| Some((on(b)?, b))).collect()
}

/// The badges over the art. Their tooltips wait while a gesture runs or a key lends a view tool.
pub(crate) fn show(app: &VectorcraftApp, ui: &mut egui::Ui, space: &CanvasSpace) {
    let badges = placed(app, &space.view);
    if badges.is_empty() {
        return;
    }
    let quiet = tool_adapter::in_gesture(app, ui.ctx()) || tool_adapter::view_tool_held(app);
    ui.push_id("host-badges", |ui| {
        Badges { common: Common::new(), badges: &badges, quiet }.show_at(ui, space.view.rect);
    });
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BadgesStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The disc, its rim and the icon on it.
    disc: StyleColor,
    rim: StyleColor,
}

/// The badges: a disc with an icon on each artboard, each a hover-only part with its tooltip.
#[derive(craft::ui::contract::Component, craft::ui::contract::Props)]
#[component(canvas_control, content_painter)]
struct Badges<'a> {
    #[common]
    common: Common,
    badges: &'a [(ScreenRect, &'a HostBadge)],
    quiet: bool,
}

impl Component for Badges<'_> {
    const ROLE: Role = Role::None;
    const STOPS: bool = false;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = BadgesStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: BadgesStyleKey) -> BadgesStyle {
        let color = &cx.tokens.color;
        BadgesStyle { metrics: Metrics::new(), disc: cx.color(color.accent.indicator), rim: cx.color(color.text.on_accent_indicator) }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn parts(&mut self, _: ScreenRect, cx: &mut PartsCx<'_, Self>) {
        if self.quiet || canvas_space(&cx.env).is_none() {
            return;
        }
        for (i, (rect, badge)) in self.badges.iter().enumerate() {
            cx.part(BADGE.at(i as u64), HitShape::circle(rect.center(), rect.width() / 2.0))
                .sense(Sense::HOVER)
                .priority(HitPriority::new(HitLevel::Background, 2))
                .tooltip(Label::from(badge.tooltip.clone()))
                .pointer_only("a hint for the pointer; the host page says the same of its queue");
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let _painter = ui.content_painter(cx);
        let draw = ui.draw();
        for (rect, badge) in self.badges {
            let disc = PaintShape::Circle(rect.center(), rect.width() / 2.0);
            draw.fill(&disc, cx.style.disc);
            draw.stroke(&disc, StrokeWidth::Thin, cx.style.rim);
            draw.icon(
                ScreenRect::from_center_size(Pos2::new(rect.center().x, rect.center().y), rect.size() * 0.62),
                &IconSpec::svg(icon_of(badge)).color(cx.style.rim),
            );
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The badge's icon: the one the page named when the app has it, else [`PLAIN`].
fn icon_of(badge: &HostBadge) -> IconId {
    let named = badge.icon.clone().map(|name| IconId::from(std::borrow::Cow::Owned(name)));
    named.filter(has_icon).unwrap_or(IconId::new(PLAIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_the_app_hasnt_got_falls_back_to_one_it_has() {
        let badge = |icon: Option<&str>| HostBadge { artboard: 1, icon: icon.map(Into::into), tooltip: "Queued".into() };
        assert!(has_icon(&IconId::new(PLAIN)), "the fallback is drawn");
        assert_eq!(icon_of(&badge(Some("search"))), IconId::new("search"));
        for none in [None, Some(""), Some("no-such-icon")] {
            assert_eq!(icon_of(&badge(none)), IconId::new(PLAIN));
        }
    }

    /// Inside the artboard's corner at any zoom, no bigger as the view zooms in, smaller on an
    /// artboard drawn small; none on a speck or off the canvas.
    #[test]
    fn a_badge_sits_inside_its_artboards_corner() {
        let card = Rect::new(0.0, 0.0, 180.0, 252.0);
        let mut view = CanvasView::new(ScreenRect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), Point::new(90.0, 126.0), 1.0);
        let at = place(&view, card).unwrap();
        let corner = view.to_screen(Point::new(180.0, 0.0));
        assert!(at.right() < corner.x && at.top() > corner.y, "{at:?} {corner:?}");
        // Looked at about its corner, so it stays on the canvas however near.
        let close = |zoom| place(&CanvasView::new(view.rect, Point::new(180.0, 0.0), zoom), card).unwrap().width();
        assert_eq!(close(4.0), close(8.0), "no bigger however far the view zooms in");
        view.zoom = 0.2;
        let small = place(&view, card).unwrap();
        let side = (card.width() * view.zoom) as f32;
        assert!(small.width() < at.width() && small.width() < side && small.right() < view.to_screen(Point::new(180.0, 0.0)).x);
        view.zoom = 0.05;
        assert!(place(&view, card).is_none(), "a speck");
        view.zoom = 1.0;
        assert!(place(&view, card + craft_geom::Vec2::new(5000.0, 0.0)).is_none(), "off the canvas");
    }
}
