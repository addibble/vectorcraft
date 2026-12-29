//! One image's opacity mask shown as two tints for a host page (`vectorcraft:masks`,
//! docs/web-embed.md): its white art red and its black art green, the host page's
//! preserve and inpaint masks. They are drawn through the image's placement, from the mask as it is
//! now, so a stroke painted while the mask is edited shows once it is made. An image in a clip
//! group is tinted over all of its frame (the region the group clips to): the part the image leaves
//! empty is green whatever is painted there, since the page's inpaint mask holds it always. Nothing
//! here is the document's: no undo step, nothing saved.

use std::sync::Arc;

use craft::behavior::CanvasView;
use craft_geom::{Affine, BezPath, FillRule, PathData, Point, Shape as _};
use egui::{Color32, Ui};
use vectorcraft_doc::color::{Color, Paint};
use vectorcraft_doc::{Appearance, Node, NodeId, NodeKind};

use crate::VectorcraftApp;

/// The tint of the mask's white art (the page's preserve mask) and of the rest (its inpaint mask).
const PRESERVE_TINT: [f64; 3] = [0.92, 0.16, 0.16];
const INPAINT_TINT: [f64; 3] = [0.10, 0.76, 0.34];
/// How much of the picture shows through a tint.
const TINT_ALPHA: f32 = 0.45;
/// The tint picture's long side, in pixels.
const TINT_SIDE: u32 = 512;

/// Show image `image` of the active document's opacity mask tinted, in place of any other. An id
/// that isn't an image of the active document is refused; an image with no mask shows nothing
/// until it has one.
pub fn set_masks(app: &mut VectorcraftApp, image: u64) -> Result<(), String> {
    let st = app.session.active().ok_or("vectorcraft:masks needs a document open")?;
    let id = NodeId(image);
    if !st.doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Image(_))) {
        return Err(format!("vectorcraft:masks: {image} is not an image of the active document"));
    }
    app.host_page.masks = Some((st.uid, id));
    Ok(())
}

/// Take the tinted mask away.
pub fn clear_masks(app: &mut VectorcraftApp) {
    app.host_page.masks = None;
}

/// The straight color of a drawn pixel of the mask made a tint: white the preserve tint, any other the
/// inpaint tint. White is told to a hundredth, and to the rounding of a color drawn at alpha `a`.
fn tint([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let drawn = u32::from(r.min(g).min(b)) * u32::from(a) + 255;
    let [r, g, b] = (if drawn >= 252 * u32::from(a) { PRESERVE_TINT } else { INPAINT_TINT }).map(|c| (c * 255.0).round() as u8);
    [r, g, b, a]
}

/// What the tints of an image's mask cover in the document: the region the clip group holding it
/// clips to, as the canvas clips it, or with no frame the image's own quad (as a frame, when it is distorted).
enum TintArea {
    Frame { outline: BezPath, rule: FillRule, bounds: craft_geom::Rect },
    Image { w: f64, h: f64, place: Affine },
}

impl TintArea {
    /// None for what isn't an image, and for one whose frame clips all of it away. A distorted image in no frame is
    /// covered to its own outline, which its transform alone doesn't give.
    fn of(doc: &vectorcraft_doc::Document, image: NodeId) -> Option<TintArea> {
        let node = doc.node(image)?;
        let NodeKind::Image(im) = &node.kind else { return None };
        let frame = doc.parent_of(image).and_then(|p| doc.node(p)).filter(|p| matches!(p.kind, NodeKind::Group { clip: true, .. }));
        if let Some(clip) = frame.and_then(Node::clipping_path).filter(|c| c.id != image) {
            let (outline, rule) = vectorcraft_render::effects::clip_outline(clip)?;
            let bounds = outline.bounding_box();
            return (bounds.width() > 0.0 && bounds.height() > 0.0).then_some(TintArea::Frame { outline, rule, bounds });
        }
        if node.extras().image_quad.is_some() {
            let outline = node.image_frame()?;
            let bounds = outline.bounding_box();
            return (bounds.width() > 0.0 && bounds.height() > 0.0).then_some(TintArea::Frame { outline, rule: FillRule::NonZero, bounds });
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
    let draw = |art: &Arc<Node>| RENDERER.with(|r| r.borrow_mut().render_node(doc, art, w, h, view));
    let mut pixels = draw(&mask.drawn_art())?.to_straight();
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = tint(*px);
    }
    if let TintArea::Frame { outline, rule, .. } = &area {
        let inside = draw(&Arc::new(silhouette(outline, *rule)))?.to_straight();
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
    revision: (u64, u64),
    /// None when there is nothing to draw.
    shown: Option<(Layout, egui::TextureHandle)>,
}

/// The tinted mask the canvas draws now: its texture, and the corners in the document it goes to.
/// The texture is made again when the document or a linked picture changes, outside a drag or a stroke:
/// the last one stays until it ends, unless what the gesture moves leaves it over the wrong places
/// ([`Layout::carries`]).
pub(crate) fn tints_shown(app: &VectorcraftApp, ctx: &egui::Context) -> Option<(egui::TextureId, [Point; 4])> {
    let (doc, image) = app.host_page.masks?;
    let st = app.session.active().filter(|st| st.uid == doc)?;
    let (slot, key) = (egui::Id::unique("host-masks"), (st.uid, image.0));
    let revision = (st.revision, vectorcraft_engine::link_sources::generation());
    let busy = st.interaction.is_some() || app.session.tool_busy();
    let cached: Option<Tinted> = ctx.data(|d| d.get_temp(slot));
    if let Some(tinted) = cached.filter(|t| t.key == key && (t.revision == revision || busy)) {
        let (was, texture) = tinted.shown?;
        let now = if tinted.revision == revision { was } else { Layout::of(&st.doc, image).filter(|now| now.carries(&was))? };
        return Some((texture.id(), now.area));
    }
    let shown = Layout::of(&st.doc, image).and_then(|layout| {
        let tints = mask_tints(&st.doc, image)?;
        Some((layout, ctx.load_texture("host-masks", tints, egui::TextureOptions::LINEAR)))
    });
    let drawn = shown.as_ref().map(|(layout, texture)| (texture.id(), layout.area));
    ctx.data_mut(|d| d.insert_temp(slot, Tinted { key, revision, shown }));
    drawn
}

/// The tinted mask, over the image's frame (or its quad, with none): over the art, before the
/// selection's handles.
pub(crate) fn draw(app: &VectorcraftApp, ui: &Ui, painter: &egui::Painter, view: &CanvasView) {
    let Some((texture, corners)) = tints_shown(app, ui.ctx()) else { return };
    let mut mesh = egui::Mesh::with_texture(texture);
    let uv = [egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.0), egui::pos2(1.0, 1.0), egui::pos2(0.0, 1.0)];
    for (corner, uv) in corners.into_iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex { pos: view.to_screen(corner), uv, color: Color32::WHITE });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    painter.add(egui::Shape::mesh(mesh));
}
