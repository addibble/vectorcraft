//! A region a host page marks on one of the document's images (`vectorcraft:region`,
//! docs/web-embed.md, host-only): a box in the image's own relative units (0..1 from its top-left
//! corner), and optionally a picture the page lays over the image (its own alpha). Both are drawn
//! through the image's placement, so they follow it moved, scaled or rotated, and the view zoomed,
//! turned or scrolled, as Crop Image's box does. While the image (or the clip group holding it) is
//! selected with the Selection or Direct Selection tool, the box is dragged by its inside and
//! resized by its corners, and the page hears where it was let go (`vectorcraft:regionChanged`).
//! Nothing here is the document's: no undo step, nothing saved, the tool untouched.
//!
//! The page may also show one image's opacity mask as two tints (`vectorcraft:masks`): its white
//! art red and its black art green, the host page's preserve and inpaint masks. They are drawn
//! from the mask as it is now, so a stroke painted while the mask is edited shows once it is made.
//! An image in a clip group is tinted over all of its frame (the region the group clips to): the
//! part the image leaves empty is green whatever is painted there, since the page's inpaint mask
//! holds it always.

use std::sync::Arc;

use craft::behavior::CanvasView;
use craft_geom::{Affine, BezPath, FillRule, PathData, Point, Shape as _};
use egui::{Color32, Pos2, Sense, Stroke, Ui};
use vectorcraft_doc::color::{Color, Paint};
use vectorcraft_doc::{Appearance, Node, NodeId, NodeKind};

use crate::VectorcraftApp;

/// The largest overlay picture the page gives, in bytes and pixels a side.
pub const MAX_OVERLAY_BYTES: usize = 8 << 20;
pub const MAX_OVERLAY_SIDE: u32 = 4096;

/// The smallest the box gets, as a share of the image on each side.
pub const MIN_SHARE: f64 = 0.05;

/// How near a corner the pointer takes it, in screen points.
const GRIP: f32 = 7.0;

/// A box in an image's relative units: left, top, right, bottom.
pub type Rel = [f64; 4];

/// The page's region on one image of one document.
#[derive(Clone)]
pub struct HostRegion {
    /// The document it was marked in ([`vectorcraft_engine::DocState::uid`]); drawn only while active.
    pub doc: u64,
    pub image: NodeId,
    pub rect: Rel,
    pub editable: bool,
    /// The overlay's pixels and its texture once made.
    overlay: Option<(Arc<egui::ColorImage>, Option<egui::TextureHandle>)>,
}

impl std::fmt::Debug for HostRegion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRegion")
            .field("doc", &self.doc)
            .field("image", &self.image)
            .field("rect", &self.rect)
            .field("editable", &self.editable)
            .finish()
    }
}

/// The region, and where the page's box was let go since the page last heard.
#[derive(Clone, Debug, Default)]
pub struct HostRegionState {
    pub region: Option<HostRegion>,
    pub changed: Vec<(NodeId, Rel)>,
    /// The image whose opacity mask the page shows tinted (`vectorcraft:masks`), and its document.
    pub masks: Option<(u64, NodeId)>,
}

/// The tint of the mask's white art (the page's preserve mask) and of the rest (its inpaint mask).
const PRESERVE_TINT: [f64; 3] = [0.92, 0.16, 0.16];
const INPAINT_TINT: [f64; 3] = [0.10, 0.76, 0.34];
/// How much of the picture shows through a tint.
const TINT_ALPHA: f32 = 0.45;
/// The tint picture's long side, in pixels.
const TINT_SIDE: u32 = 512;

/// What a press on the box holds, from the pass it comes down until the primary button is up:
/// what the box started as, and which part of it is held.
#[derive(Clone, Copy, Debug)]
struct Held {
    start: Rel,
    /// The pointer where it was pressed, in the image's relative units.
    from: Point,
    /// A corner (0 top-left, 1 top-right, 2 bottom-right, 3 bottom-left), or the inside.
    corner: Option<usize>,
    /// Escape put the box back: the rest of the press moves nothing and tells the page nothing.
    spent: bool,
    /// The pointer went past a click's slop: the box follows it from then on.
    moved: bool,
    /// The pass ([`egui::Context::cumulative_pass_nr`]) the press was last followed in.
    seen: u64,
}

/// The press `h` ends: the page hears of a box it dragged. A click that never moved tells nothing,
/// though the page may have moved the box meanwhile.
fn let_go(app: &mut VectorcraftApp, h: &Held) {
    if !h.spent
        && h.moved
        && let Some(region) = app.ui.host_region.region.as_ref()
        && region.rect != h.start
    {
        app.ui.host_region.changed.push((region.image, region.rect));
    }
}

fn held_id() -> egui::Id {
    egui::Id::unique("host-region-held")
}

/// `v` within `lo..=hi`, never panicking: a range rounding left upside down (`hi` a hair under
/// `lo`) gives `lo`, as does a `v` that isn't a number.
fn within(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi.max(lo))
}

/// `rect` kept inside the image and at least [`MIN_SHARE`] of it on each side.
pub fn clamped(r: Rel) -> Rel {
    let w = within(r[2] - r[0], MIN_SHARE, 1.0);
    let h = within(r[3] - r[1], MIN_SHARE, 1.0);
    let left = within(r[0], 0.0, 1.0 - w);
    let top = within(r[1], 0.0, 1.0 - h);
    [left, top, left + w, top + h]
}

/// Mark the page's region on image `image` of the active document, in place of any other; the
/// overlay, a PNG, is decoded now. An id that isn't an image of the active document, or an
/// overlay that isn't a PNG of at most [`MAX_OVERLAY_SIDE`] pixels a side, is refused.
pub fn set_region(app: &mut VectorcraftApp, image: u64, rect: Rel, overlay: Option<&[u8]>, editable: bool) -> Result<(), String> {
    let st = app.session.active().ok_or("vectorcraft:region needs a document open")?;
    let id = NodeId(image);
    if !st.doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Image(_))) {
        return Err(format!("vectorcraft:region: {image} is not an image of the active document"));
    }
    let overlay = match overlay {
        None => None,
        Some(bytes) => {
            let not_png = |e: image::ImageError| format!("vectorcraft:region: the overlay is not a PNG ({e})");
            let reader = || image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
            // Its size from its header first: a picture too large is refused before its pixels are
            // made, and the decoder is held to that size too.
            let (w, h) = reader().into_dimensions().map_err(not_png)?;
            if w > MAX_OVERLAY_SIDE || h > MAX_OVERLAY_SIDE {
                return Err(format!("vectorcraft:region: the overlay is at most {MAX_OVERLAY_SIDE} pixels a side"));
            }
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_OVERLAY_SIDE);
            limits.max_image_height = Some(MAX_OVERLAY_SIDE);
            let mut decoder = reader();
            decoder.limits(limits);
            let picture = decoder.decode().map_err(not_png)?;
            let rgba = picture.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            Some((Arc::new(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())), None))
        }
    };
    app.ui.host_region.region = Some(HostRegion { doc: st.uid, image: id, rect: clamped(rect), editable, overlay });
    Ok(())
}

/// Take the page's region away.
pub fn clear_region(app: &mut VectorcraftApp) {
    app.ui.host_region.region = None;
}

/// Show image `image` of the active document's opacity mask tinted, in place of any other. An id
/// that isn't an image of the active document is refused; an image with no mask shows nothing
/// until it has one.
pub fn set_masks(app: &mut VectorcraftApp, image: u64) -> Result<(), String> {
    let st = app.session.active().ok_or("vectorcraft:masks needs a document open")?;
    let id = NodeId(image);
    if !st.doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Image(_))) {
        return Err(format!("vectorcraft:masks: {image} is not an image of the active document"));
    }
    app.ui.host_region.masks = Some((st.uid, id));
    Ok(())
}

/// Take the tinted mask away.
pub fn clear_masks(app: &mut VectorcraftApp) {
    app.ui.host_region.masks = None;
}

/// Every paint's colour in `art` (serialized) made a tint: white art the preserve tint, any other
/// the inpaint tint.
fn tinted(art: &mut serde_json::Value) {
    match art {
        serde_json::Value::Object(map) => {
            if let Some(color) = map.get_mut("color").filter(|c| c.get("model").is_some()) {
                let [r, g, b] = if is_white(color) { PRESERVE_TINT } else { INPAINT_TINT };
                *color = serde_json::json!({ "model": "rgb", "r": r, "g": g, "b": b });
            }
            map.values_mut().for_each(tinted);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(tinted),
        _ => {}
    }
}

/// Whether a serialized colour is white, to a hundredth.
fn is_white(color: &serde_json::Value) -> bool {
    let at = |k: &str| color.get(k).and_then(serde_json::Value::as_f64);
    let all = |keys: &[&str], ok: fn(f64) -> bool| keys.iter().all(|k| at(k).is_some_and(ok));
    match color.get("model").and_then(serde_json::Value::as_str) {
        Some("rgb") => all(&["r", "g", "b"], |v| v >= 0.99),
        Some("gray") => all(&["k"], |v| v <= 0.01),
        Some("cmyk") => all(&["c", "m", "y", "k"], |v| v <= 0.01),
        Some("lab") => all(&["l"], |v| v >= 99.0),
        _ => false,
    }
}

/// What the tints of an image's mask cover in the document: the region the clip group holding it
/// clips to, as the canvas clips it, or with no frame the image's own quad.
enum TintArea {
    Frame { outline: BezPath, rule: FillRule, bounds: craft_geom::Rect },
    Image { w: f64, h: f64, place: Affine },
}

impl TintArea {
    /// None for what isn't an image, and for one whose frame clips all of it away.
    fn of(doc: &vectorcraft_doc::Document, image: NodeId) -> Option<TintArea> {
        let NodeKind::Image(im) = &doc.node(image)?.kind else { return None };
        let frame = doc.parent_of(image).and_then(|p| doc.node(p)).filter(|p| matches!(p.kind, NodeKind::Group { clip: true, .. }));
        if let Some(clip) = frame.and_then(|f| f.children()?.first()).filter(|c| c.id != image) {
            let (outline, rule) = vectorcraft_render::effects::clip_outline(clip)?;
            let bounds = outline.bounding_box();
            return (bounds.width() > 0.0 && bounds.height() > 0.0).then_some(TintArea::Frame { outline, rule, bounds });
        }
        Some(TintArea::Image { w: f64::from(im.width.max(1)), h: f64::from(im.height.max(1)), place: im.xf })
    }

    /// Its corners in the document, clockwise from the top-left.
    fn corners(&self) -> [Point; 4] {
        let (r, place) = match self {
            Self::Frame { bounds, .. } => (*bounds, Affine::IDENTITY),
            Self::Image { w, h, place } => (craft_geom::Rect::new(0.0, 0.0, *w, *h), *place),
        };
        [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| place * Point::new(x, y))
    }
}

/// The region `outline` fills by `rule`, as art to draw: what a clip group lets through.
fn silhouette(outline: &BezPath, rule: FillRule) -> Node {
    let white = Appearance::basic(Paint::solid(Color::WHITE), Paint::None, 0.0);
    let mut art = Node::path(NodeId(u64::MAX), PathData::from_bezpath(outline), white);
    if let NodeKind::Path { rule: r, .. } = &mut art.kind {
        *r = rule;
    }
    art
}

/// Image `image`'s opacity mask as tints (straight alpha, at most [`TINT_SIDE`] on the long side)
/// over its frame, inside the clip path alone, the part the image leaves empty green; or over the
/// image's own pixels when it is in no frame. None when it has no mask, or a disabled one.
pub fn mask_tints(doc: &vectorcraft_doc::Document, image: NodeId) -> Option<egui::ColorImage> {
    use std::cell::RefCell;
    thread_local! {
        static RENDERER: RefCell<vectorcraft_render::Renderer> = RefCell::new(vectorcraft_render::Renderer::new());
    }
    let node = doc.node(image)?;
    let NodeKind::Image(im) = &node.kind else { return None };
    let mask = node.extras().mask.as_deref().filter(|m| !m.disabled)?;
    let mut art = serde_json::to_value(&*mask.art).ok()?;
    tinted(&mut art);
    let art: vectorcraft_doc::Node = serde_json::from_value(art).ok()?;
    let det = im.xf.determinant();
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let side = f64::from(TINT_SIDE);
    let area = TintArea::of(doc, image)?;
    // The tint picture's size, and the document onto it. A frame is in points, so its tints are
    // drawn at the full side; an image's are never finer than its pixels.
    let (aw, ah, k, onto) = match &area {
        TintArea::Frame { bounds, .. } => {
            (bounds.width(), bounds.height(), side / bounds.width().max(bounds.height()), Affine::translate((-bounds.x0, -bounds.y0)))
        }
        TintArea::Image { w, h, place } => (*w, *h, (side / w.max(*h)).min(1.0), place.inverse()),
    };
    let (w, h) = ((aw * k).round().clamp(1.0, side) as u16, (ah * k).round().clamp(1.0, side) as u16);
    let view = Affine::scale_non_uniform(f64::from(w) / aw, f64::from(h) / ah) * onto;
    let draw = |art: Node| RENDERER.with(|r| r.borrow_mut().render_node(doc, &Arc::new(art), w, h, view));
    let mut pixels = draw(art)?.to_straight();
    if let TintArea::Frame { outline, rule, .. } = &area {
        let inside = draw(silhouette(outline, *rule))?.to_straight();
        // The picture as drawn, its distortion included, and a pixel of the tints in the document.
        let picture = node.image_frame()?;
        let to_document = view.inverse();
        let empty = INPAINT_TINT.map(|c| (c * 255.0).round() as u8);
        for (i, (px, through)) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(inside.as_chunks::<4>().0).enumerate() {
            let (x, y) = (i % usize::from(w), i / usize::from(w));
            if !picture.contains(to_document * Point::new(x as f64 + 0.5, y as f64 + 0.5)) {
                *px = [empty[0], empty[1], empty[2], 255];
            }
            px[3] = (u16::from(px[3]) * u16::from(through[3]) / 255) as u8;
        }
    }
    for [_, _, _, a] in pixels.as_chunks_mut::<4>().0 {
        *a = (f32::from(*a) * TINT_ALPHA).round() as u8;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([usize::from(w), usize::from(h)], &pixels))
}

/// Where the tints of an image's mask go in the document: the corners of what they cover
/// ([`TintArea`]) and of the picture in it.
#[derive(Clone, Copy)]
struct Layout {
    area: [Point; 4],
    picture: [Point; 4],
}

impl Layout {
    /// None too while the picture is out of sight: hidden itself, or with a group or layer of its.
    fn of(doc: &vectorcraft_doc::Document, image: NodeId) -> Option<Layout> {
        if !doc.is_visible(image) {
            return None;
        }
        Some(Layout { area: TintArea::of(doc, image)?.corners(), picture: doc.node(image)?.image_corners()? })
    }

    /// Whether tints made for `was` are still over the right places here: a picture's own, with no
    /// frame, go wherever it goes; a frame's only when it and its picture moved together.
    fn carries(&self, was: &Layout) -> bool {
        let by = self.area[0] - was.area[0];
        let moved = |now: &[Point; 4], was: &[Point; 4]| now.iter().zip(was).all(|(now, was)| now.distance(*was + by) < 1e-6);
        (self.area == self.picture && was.area == was.picture) || (moved(&self.area, &was.area) && moved(&self.picture, &was.picture))
    }
}

/// The tints' texture and where it goes, kept while the document is as it was.
#[derive(Clone)]
struct Tinted {
    /// The document and the image.
    key: (u64, u64),
    revision: u64,
    /// None when there is nothing to draw.
    shown: Option<(Layout, egui::TextureHandle)>,
}

/// The tinted mask the canvas draws now: its texture, and the corners in the document it goes to.
/// The texture is made again only when the document changes, and not during a drag or a stroke:
/// the last one stays until it ends, unless what the gesture moves leaves it over the wrong places
/// ([`Layout::carries`]).
pub(crate) fn tints_shown(app: &VectorcraftApp, ctx: &egui::Context) -> Option<(egui::TextureId, [Point; 4])> {
    let (doc, image) = app.ui.host_region.masks?;
    let st = app.session.active().filter(|st| st.uid == doc)?;
    let (slot, key) = (egui::Id::unique("host-masks"), (st.uid, image.0));
    let busy = st.interaction.is_some() || app.session.tool_busy();
    let cached: Option<Tinted> = ctx.data(|d| d.get_temp(slot));
    if let Some(tinted) = cached.filter(|t| t.key == key && (t.revision == st.revision || busy)) {
        let (was, texture) = tinted.shown?;
        let now = if tinted.revision == st.revision { was } else { Layout::of(&st.doc, image).filter(|now| now.carries(&was))? };
        return Some((texture.id(), now.area));
    }
    let shown = Layout::of(&st.doc, image).and_then(|layout| {
        let tints = mask_tints(&st.doc, image)?;
        Some((layout, ctx.load_texture("host-masks", tints, egui::TextureOptions::LINEAR)))
    });
    let drawn = shown.as_ref().map(|(layout, texture)| (texture.id(), layout.area));
    ctx.data_mut(|d| d.insert_temp(slot, Tinted { key, revision: st.revision, shown }));
    drawn
}

/// The tinted mask, over the image's frame (or its quad, with none).
fn draw_masks(app: &VectorcraftApp, ui: &Ui, painter: &egui::Painter, view: &CanvasView) {
    let Some((texture, corners)) = tints_shown(app, ui.ctx()) else { return };
    let mut mesh = egui::Mesh::with_texture(texture);
    let uv = [egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.0), egui::pos2(1.0, 1.0), egui::pos2(0.0, 1.0)];
    for (corner, uv) in corners.into_iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex { pos: view.to_screen(corner), uv, color: Color32::WHITE });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    painter.add(egui::Shape::mesh(mesh));
}

/// The region's image's placement (pixel space into the document) and size, while the region's
/// document is active and its image is still there.
fn placement(app: &VectorcraftApp) -> Option<(&HostRegion, Affine, f64, f64)> {
    let region = app.ui.host_region.region.as_ref()?;
    let st = app.session.active().filter(|st| st.uid == region.doc)?;
    let NodeKind::Image(im) = &st.doc.node(region.image)?.kind else { return None };
    Some((region, im.xf, f64::from(im.width.max(1)), f64::from(im.height.max(1))))
}

/// A point of the image in relative units, on screen.
fn on_screen(view: &CanvasView, place: Affine, w: f64, h: f64, x: f64, y: f64) -> Pos2 {
    view.to_screen(place * Point::new(x * w, y * h))
}

/// The box's corners on screen, clockwise from the top-left (none while the region isn't drawn).
pub fn box_on_screen(app: &VectorcraftApp, view: &CanvasView) -> Option<[Pos2; 4]> {
    let (region, place, w, h) = placement(app)?;
    let [l, t, r, b] = region.rect;
    Some([
        on_screen(view, place, w, h, l, t),
        on_screen(view, place, w, h, r, t),
        on_screen(view, place, w, h, r, b),
        on_screen(view, place, w, h, l, b),
    ])
}

/// The screen rectangle clipping the region: the clip path of the clip group holding the image,
/// when it is a rectangle square to the screen (a Placement Options frame in an unturned view);
/// none otherwise, and then it is drawn whole.
fn clip_rect(app: &VectorcraftApp, view: &CanvasView) -> Option<egui::Rect> {
    let image = app.ui.host_region.region.as_ref()?.image;
    let doc = &app.session.active()?.doc;
    let parent = doc.node(doc.parent_of(image)?)?;
    if !matches!(parent.kind, NodeKind::Group { clip: true, .. }) || !view.axis_aligned() {
        return None;
    }
    let path = parent.children()?.first()?;
    let b = path.geometric_bounds()?;
    let q = view.quad(b);
    Some(egui::Rect::from_points(&q))
}

/// The region over the art, before the selection's handles: the page's overlay on the image's
/// quad, then the box (with corner handles when it can be edited).
pub(crate) fn draw(app: &mut VectorcraftApp, ui: &Ui, painter: &egui::Painter, view: &CanvasView) {
    draw_masks(app, ui, painter, view);
    let Some((region, place, w, h)) = placement(app) else { return };
    let quad = [
        on_screen(view, place, w, h, 0.0, 0.0),
        on_screen(view, place, w, h, 1.0, 0.0),
        on_screen(view, place, w, h, 1.0, 1.0),
        on_screen(view, place, w, h, 0.0, 1.0),
    ];
    let editable = region.editable;
    let corners = box_on_screen(app, view);
    let painter = match clip_rect(app, view) {
        Some(clip) => painter.with_clip_rect(clip.intersect(painter.clip_rect())),
        None => painter.clone(),
    };
    // The overlay's texture, made once from its pixels.
    let texture = app.ui.host_region.region.as_mut().and_then(|r| {
        let (pixels, texture) = r.overlay.as_mut()?;
        Some(texture.get_or_insert_with(|| ui.ctx().load_texture("host-region-overlay", (**pixels).clone(), egui::TextureOptions::LINEAR)).id())
    });
    if let Some(texture) = texture {
        let mut mesh = egui::Mesh::with_texture(texture);
        let uv = [egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.0), egui::pos2(1.0, 1.0), egui::pos2(0.0, 1.0)];
        for (p, uv) in quad.iter().zip(uv) {
            mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv, color: Color32::WHITE });
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        painter.add(egui::Shape::mesh(mesh));
    }
    let Some(corners) = corners else { return };
    // The box's colour: the theme's good status, as a subject found is.
    let env = craft::ui::runtime::env::Env::of(ui);
    let color = craft::ui::style::StyleCx::of_env(ui.ctx(), &env).color(env.tokens.color.status.good.solid).egui();
    painter.add(egui::Shape::convex_polygon(corners.to_vec(), color.gamma_multiply(0.12), Stroke::new(2.0, color)));
    if editable {
        for c in corners {
            painter.rect_filled(egui::Rect::from_center_size(c, egui::vec2(8.0, 8.0)), 1.0, color);
        }
    }
}

/// Whether the region's box can be edited now: it is, the image or the clip group holding it is
/// what is selected, and the tool is the Selection or Direct Selection tool.
fn editing(app: &VectorcraftApp) -> bool {
    let Some(region) = app.ui.host_region.region.as_ref().filter(|r| r.editable) else { return false };
    let Some(st) = app.session.active().filter(|st| st.uid == region.doc) else { return false };
    let parent = st.doc.parent_of(region.image);
    let selected = st.selection.objects.len() == 1 && st.selection.objects.first().is_some_and(|id| *id == region.image || Some(*id) == parent);
    selected && matches!(app.session.tool_id(), "selection" | "directSelection")
}

/// Whether `p` is inside the convex quad `q`.
fn inside(q: &[Pos2; 4], p: Pos2) -> bool {
    let side = |a: Pos2, b: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let s: Vec<f32> = (0..4).map(|i| side(q[i], q[(i + 1) % 4])).collect();
    s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
}

/// A screen point in the image's relative units.
fn relative(app: &VectorcraftApp, view: &CanvasView, p: Pos2) -> Option<Point> {
    let (_, place, w, h) = placement(app)?;
    let px = place.inverse() * view.to_doc(p);
    Some(Point::new(px.x / w, px.y / h))
}

/// The corner of the box on screen `q` a press at `p` takes, if any: within [`GRIP`] of it, and
/// within a quarter of the box's shorter side, so a small box (zoomed out) is still moved by its
/// middle rather than resized.
pub fn grip_corner(q: &[Pos2; 4], p: Pos2) -> Option<usize> {
    let shortest = (0..4).map(|i| q[i].distance(q[(i + 1) % 4])).fold(f32::INFINITY, f32::min);
    let reach = GRIP.min(shortest / 4.0);
    q.iter().position(|c| c.distance(p) <= reach)
}

/// The screen rectangles where the box on screen `q` takes the pointer: each corner's grip
/// ([`grip_corner`]'s reach), and its inside: the box's own bounds when it is square to the screen,
/// else the square about its middle that fits inside it.
pub fn grab_zones(q: &[Pos2; 4]) -> Vec<egui::Rect> {
    let shortest = (0..4).map(|i| q[i].distance(q[(i + 1) % 4])).fold(f32::INFINITY, f32::min);
    let reach = GRIP.min(shortest / 4.0);
    let mut zones: Vec<egui::Rect> = q.iter().map(|c| egui::Rect::from_center_size(*c, egui::vec2(2.0 * reach, 2.0 * reach))).collect();
    let bounds = egui::Rect::from_points(q);
    let square = (0..4).all(|i| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        (a.x - b.x).abs() < 0.5 || (a.y - b.y).abs() < 0.5
    });
    zones.push(if square { bounds } else { egui::Rect::from_center_size(bounds.center(), egui::Vec2::splat(shortest / std::f32::consts::SQRT_2)) });
    zones
}

/// The box moved by its inside, or a corner of it moved, to `to` (relative units).
pub fn dragged(held_start: Rel, from: Point, to: Point, corner: Option<usize>) -> Rel {
    // Its sides from the box as stored, which a drag before may have left a rounding under
    // [`MIN_SHARE`] (0.5 - 0.45 is 0.04999999999999999).
    let [l, t, r, b] = clamped(held_start);
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let moved = match corner {
        None => {
            let (w, h) = (r - l, b - t);
            let left = within(l + dx, 0.0, 1.0 - w);
            let top = within(t + dy, 0.0, 1.0 - h);
            [left, top, left + w, top + h]
        }
        Some(c) => {
            let (mut l, mut t, mut r, mut b) = (l, t, r, b);
            match c {
                0 => (l, t) = (within(l + dx, 0.0, r - MIN_SHARE), within(t + dy, 0.0, b - MIN_SHARE)),
                1 => (r, t) = (within(r + dx, l + MIN_SHARE, 1.0), within(t + dy, 0.0, b - MIN_SHARE)),
                2 => (r, b) = (within(r + dx, l + MIN_SHARE, 1.0), within(b + dy, t + MIN_SHARE, 1.0)),
                _ => (l, b) = (within(l + dx, 0.0, r - MIN_SHARE), within(b + dy, t + MIN_SHARE, 1.0)),
            }
            [l, t, r, b]
        }
    };
    // Kept as stored: inside the image and at least its smallest, though subtraction rounds.
    clamped(moved)
}

/// The box's handles and inside, taken before the tool while it can be edited ([`editing`]), as the
/// canvas body's controls take their presses before the tool host: a press on it is the box's from
/// the pass it comes down until the primary button is up, and a drag moves or resizes it, live;
/// letting go tells the page when the box moved; Escape during the press puts it back and tells
/// nothing. Answers whether the box has the press this pass (its whole length, the pass it ends
/// in too), which the tool then doesn't get. `cancelled`: the canvas ended the press this pass
/// (Escape), which puts the box back.
pub(crate) fn interact(app: &mut VectorcraftApp, ui: &mut Ui, view: &CanvasView, cancelled: bool) -> bool {
    let (pressed, down, pointer) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.latest_pos()));
    let forget = |ui: &mut Ui| ui.data_mut(|d| d.remove::<Held>(held_id()));
    if !editing(app) {
        forget(ui);
        return false;
    }
    let corners = box_on_screen(app, view);
    let corner_at = |p: Pos2| corners.as_ref().and_then(|c| grip_corner(c, p));
    // Over the canvas itself: a panel, popover or menu above it keeps its own presses and cursor.
    let (ctx, layer) = (ui.ctx().clone(), ui.layer_id());
    let on_canvas = |p: Pos2| view.rect.contains(p) && ctx.layer_id_at(p) == Some(layer);
    let on_box = |p: Pos2| on_canvas(p) && corners.as_ref().is_some_and(|c| grip_corner(c, p).is_some() || inside(c, p));
    // A press followed in every pass since it came down; one this missed a pass of (the canvas
    // wasn't shown, its release or a new press perhaps with it) ends where it was last seen, as a
    // press does when a new one comes down.
    let pass = ui.ctx().cumulative_pass_nr();
    let mut held: Option<Held> = ui.data(|d| d.get_temp(held_id()));
    if let Some(h) = held.filter(|h| pressed || h.seen + 1 < pass) {
        forget(ui);
        let_go(app, &h);
        held = None;
    }
    // A press on the box is the box's from the pass it comes down, before egui calls it a drag.
    if held.is_none()
        && pressed
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
        && on_box(p)
        && let Some(from) = relative(app, view, p)
        && let Some(region) = &app.ui.host_region.region
    {
        held = Some(Held { start: region.rect, from, corner: corner_at(p), spent: false, moved: false, seen: pass });
    }
    if let Some(corners) = &corners {
        // The box takes the pointer only over its inside and its corners: anywhere else, around a
        // turned box or just past its edges, a press reaches the tool.
        for (i, r) in grab_zones(corners).into_iter().enumerate() {
            let r = r.intersect(view.rect);
            if r.is_positive() {
                ui.interact(r, egui::Id::unique("host-region").with(i), Sense::drag());
            }
        }
        if let Some(p) = pointer.filter(|p| held.is_some() || on_canvas(*p)) {
            let icon = match held.map_or_else(|| corner_at(p), |h| h.corner) {
                Some(0 | 2) => Some(egui::CursorIcon::ResizeNwSe),
                Some(_) => Some(egui::CursorIcon::ResizeNeSw),
                None if held.is_some() || inside(corners, p) => Some(egui::CursorIcon::Move),
                None => None,
            };
            if let Some(icon) = icon {
                ui.ctx().set_cursor_icon(icon);
            }
        }
    }
    let Some(mut h) = held else { return false };
    h.seen = pass;
    if !h.spent && (cancelled || ui.input(|i| i.key_pressed(egui::Key::Escape))) {
        h.spent = true;
        if let Some(region) = app.ui.host_region.region.as_mut() {
            region.rect = h.start;
        }
    }
    // A press that hasn't gone past a click's slop moves nothing, as egui decides a drag.
    h.moved |= ui.input(|i| i.pointer.is_decidedly_dragging());
    if !h.spent
        && h.moved
        && let Some(to) = pointer.and_then(|p| relative(app, view, p))
        && let Some(region) = app.ui.host_region.region.as_mut()
    {
        region.rect = dragged(h.start, h.from, to, h.corner);
    }
    if down {
        ui.data_mut(|d| d.insert_temp(held_id(), h));
    } else {
        // Let go (or the button found up, its release unseen): the press ends here.
        forget(ui);
        let_go(app, &h);
    }
    true
}
