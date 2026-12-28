//! Link sources: linked files a host can supply, for a build that reads no files (the web).
//!
//! A linked image shows its saved preview until its file is read ([`crate::cmd::links`]); on the
//! desktop the file is read when the document opens and for output. A page that embeds the web
//! build has the files but no file system to give them through, so it lists them as sources
//! (`links.addSources`): the path a link names and a URL the file can be fetched from at a size.
//! VectorCraft asks for a file once an image linking it is drawn magnified past the pixels it shows,
//! at the size its largest placement needs at the sources' resolution (the host's output resolution,
//! 300 ppi unless it says otherwise), never more than the file has; resized larger, it is asked
//! for again. `links.loadSources` asks for every linked image of the document at once, as a host
//! does before printing.
//!
//! What arrives (`links.supplySource`) is kept with its source, outside the document: it is not an
//! edit, so nothing saves, journals or undoes it. Register one lookup for both individual
//! pictures (Document::image_blob) and bulk drawing. The latter pins the same pixels for
//! cache keys and painting. File identity, storage and link editing use the saved resources.
//! [`shown`] caches that drawing for the canvas. [`for_output`] pins it across export steps.
//!
//! The files are kept within [`budget`] bytes, the least recently drawn dropped first.
//!
//! Sources are the process's (the editor's), not a document's: a path names the same file in every
//! open document, so a host gives each file a path of its own (content-addressed, say) and never
//! one path two files.
//!
//! Illustrator draws linked images from a low-resolution preview and reads the file for output,
//! and has no preference for the preview's resolution
//! (<https://community.adobe.com/t5/illustrator-discussions/linked-file-preview-resolution/m-p/14871637>):
//! the resolution here is the host's.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};

use craft_geom::Affine;
use vectorcraft_doc::links::{MISSING_SIDE, PROXY_SIZE};
use vectorcraft_doc::{Document, ImageBlob, ImageObject, Node, NodeKind};
use vectorcraft_render::link_notes;

use crate::Session;
use crate::cmd::links::with_brush_art;

/// The resolution a source is asked for at, unless the host says otherwise (pixels per inch).
pub const DEFAULT_RESOLUTION: f64 = 300.0;

/// Points per inch.
const POINTS_PER_INCH: f64 = 72.0;

/// The most paths that may be sources at once.
pub const MAX_SOURCES: usize = 100_000;

/// The budget of the files kept, in bytes, until a host sets another ([`set_budget`]): less on the
/// web, where a tab's memory is tight.
const DEFAULT_BUDGET: usize = if cfg!(target_arch = "wasm32") { 128 << 20 } else { 512 << 20 };

/// The URL a source's file is fetched from: `{width}` and `{height}` in it are replaced by the
/// pixel size asked for, and `{side}` by the longer of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSource {
    pub url: String,
    /// The file's XMP sidecar, as text, when the host has one: what a `<name>.xmp` beside the file
    /// would hold. Its main subject (an IPTC image region) is the link's, read as a sidecar on disk
    /// is ([`crate::cmd::fileio::regions`]).
    pub sidecar: Option<String>,
}

/// A file to fetch for a link source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRequest {
    /// Unique even when retrying the same URL at the same size.
    pub id: u64,
    /// The path the links name.
    pub path: String,
    /// The URL, its size filled in.
    pub url: String,
    /// The pixel size asked for.
    pub width: u32,
    pub height: u32,
}

/// A path's file as the host supplied it, possibly smaller than the file.
struct Kept {
    /// Its pixels (width, height).
    size: (u32, u32),
    blob: ImageBlob,
    /// A short reply settled a missing-file tile and no known dimensions contradicted it.
    whole: bool,
    /// When it was last drawn ([`Sources::tick`]).
    used: u64,
}

impl Kept {
    /// Has it the pixels that a request for `side` along the longer side would bring?
    fn answers(&self, file: (u32, u32), side: u32) -> bool {
        (self.whole && file == (0, 0)) || covers(long_side(self.size), side)
    }

    /// Longest side covered for pricing and automatic retries after eviction.
    fn coverage(&self) -> u32 {
        if self.whole { u32::MAX } else { long_side(self.size) }
    }
}

/// The price of a rendition, even after replacement or eviction.
struct Cost {
    /// Largest request this answer settled.
    side: u32,
    /// Long side asked of a sized URL, zero for fixed or hand-supplied files.
    requested: u32,
    /// Its encoded size.
    bytes: usize,
}

/// Where the fetch of a path's file stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fetch {
    /// Nothing asked for.
    #[default]
    Idle,
    /// Asked for `side` pixels along the longer side.
    Pending { side: u32 },
    /// The fetch failed, or what it brought was refused: not asked for again until the source is
    /// given again or supplied after all.
    Failed,
}

/// A path that is a source: where its file is, what is kept of it and how its fetch stands. A file
/// kept is drawn and printed until its source moves or a larger one takes its place, whatever
/// becomes of later fetches.
struct Source {
    link: LinkSource,
    kept: Option<Kept>,
    /// One price per requested size. A smaller reply must not make an
    /// unaffordable large request look free again, or vice versa.
    costs: Vec<Cost>,
    /// Drawing cannot retry a dropped size, even after loadSources has
    /// successfully fetched a smaller rendition for another tab.
    dropped_side: u32,
    /// Last request issued for this URL assignment. A move invalidates even an idle reply.
    request: u64,
    fetch: Fetch,
}

impl Source {
    fn new(link: LinkSource) -> Self {
        Self { link, kept: None, costs: vec![], dropped_side: 0, request: 0, fetch: Fetch::Idle }
    }

    /// The file kept, if it shows a file of `file` pixels.
    fn shows(&self, file: (u32, u32)) -> Option<&Kept> {
        self.kept.as_ref().filter(|k| same_shape(k.size, file) && covers_preview(k.size, file))
    }

    fn record_drop(&mut self, side: u32) {
        self.dropped_side = self.dropped_side.max(side);
        // A late reply cannot revive a dropped file. A larger request
        // already in flight can still supply it.
        if !matches!(self.fetch, Fetch::Pending { .. }) {
            self.request = 0;
        }
    }

    fn dropped(&self, side: u32) -> bool {
        self.dropped_side != 0 && covers(self.dropped_side, side)
    }

    fn evict(&mut self) -> usize {
        let Some(k) = self.kept.take() else { return 0 };
        self.record_drop(k.coverage());
        k.blob.bytes.len()
    }

    fn retry_cost(&self, side: u32) -> usize {
        // Prefer the exact price to an estimate from a covering answer.
        self.costs.iter().filter(|c| side >= c.requested && covers(c.side, side)).max_by_key(|c| c.requested).map_or(0, |c| c.bytes)
    }

    /// A retry with a known cost replaces the kept pixels when it arrives.
    fn reserved(&self) -> usize {
        let kept = self.kept.as_ref().map_or(0, |k| k.blob.bytes.len());
        match self.fetch {
            Fetch::Pending { side } => kept.max(self.retry_cost(side)),
            _ => kept,
        }
    }

    fn waits_for(&self, req: &SourceRequest) -> bool {
        self.request == req.id && matches!(self.fetch, Fetch::Pending { .. })
    }
}

struct Sources {
    /// Both the relative and the absolute path can supply a link.
    by_path: BTreeMap<String, Source>,
    resolution: Option<f64>,
    budget: usize,
    /// Indexed by the same changes as the drawing views. Preview reads and
    /// snapshots can check for an empty store without walking every host path.
    bytes: std::cell::OnceCell<usize>,
    /// The number of requests issued, across all sources and changes of URL.
    requests: u64,
    /// Recency of drawings, explicit loads and newly supplied files.
    tick: u64,
    /// What `links.loadSources` asked for, handed out by the next [`requests`].
    outbox: Vec<SourceRequest>,
    /// Image keys drawn larger than the pixels they show whose link had no source then, or whose
    /// source failed: looked at again once sources are given ([`requests`]). At most [`MAX_SOURCES`].
    waiting: BTreeSet<String>,
    /// Have sources been given since [`Sources::waiting`] was looked at?
    given: bool,
    /// The documents [`shown`] made since the files kept last changed, by the documents they show.
    views: Vec<(Weak<Document>, Arc<Document>)>,
}

/// The most documents [`shown`] keeps: one for each window that draws at once.
const MAX_VIEWS: usize = 8;

#[cfg(test)]
thread_local! {
    pub(crate) static MEASURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static CATALOG_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Sources {
    /// Is there no supplied file to show?
    fn keeps_none(&self) -> bool {
        self.bytes() == 0
    }

    fn bytes(&self) -> usize {
        *self.bytes.get_or_init(|| {
            #[cfg(test)]
            CATALOG_SCANS.set(CATALOG_SCANS.get() + 1);
            self.by_path.values().filter_map(|s| s.kept.as_ref()).map(|k| k.blob.bytes.len()).sum()
        })
    }

    /// Count the files drawn since the last call as just used.
    fn note_shown(&mut self) {
        let drawn = link_notes::take_shown();
        if drawn.is_empty() || self.keeps_none() {
            return;
        }
        self.tick += 1;
        for k in self.by_path.values_mut().filter_map(|s| s.kept.as_mut()) {
            if drawn.contains(&(Arc::as_ptr(&k.blob.bytes) as usize)) {
                k.used = self.tick;
            }
        }
    }

    /// Drop the least recently drawn files while over the budget, never `keep`'s.
    fn evict(&mut self, keep: Option<&str>) {
        self.note_shown();
        let mut bytes = self.bytes();
        while bytes > self.budget {
            let kept = self.by_path.iter_mut().filter(|(p, _)| Some(p.as_str()) != keep).filter_map(|(_, s)| Some((s.kept.as_ref()?.used, s)));
            let Some((_, src)) = kept.min_by_key(|(used, _)| *used) else { break };
            bytes -= src.evict();
            self.changed();
        }
    }

    /// The files kept have changed: documents shown with them are made again.
    fn changed(&mut self) {
        self.bytes.take();
        self.views.clear();
        moved();
    }
}

static SOURCES: LazyLock<Mutex<Sources>> = LazyLock::new(|| {
    Mutex::new(Sources {
        by_path: BTreeMap::new(),
        resolution: None,
        budget: DEFAULT_BUDGET,
        bytes: Default::default(),
        tick: 0,
        requests: 0,
        outbox: vec![],
        waiting: BTreeSet::new(),
        given: false,
        views: vec![],
    })
});

/// Moves whenever what the sources say of a link changes ([`generation`]).
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Changes whenever sources are given, supplied, dropped or fail: a panel showing whether links are
/// found, or a canvas drawing them, looks again when it does. Not a document's revision: nothing in
/// a document changes.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

fn moved() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// The process's link sources (usable after a panic elsewhere while locked: each change is
/// complete when made).
fn sources() -> MutexGuard<'static, Sources> {
    SOURCES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The paths that link `l` may name a source by: its relative path, then its path.
fn paths_of(l: &vectorcraft_doc::LinkInfo) -> impl Iterator<Item = &str> {
    l.relative.as_deref().into_iter().chain(std::iter::once(l.path.as_str()))
}

/// The sources of the file `link` names, each with its path: by its relative path, then its path. A
/// host can give both, and one serves where the other failed.
fn sources_of<'a>(s: &'a Sources, link: &'a vectorcraft_doc::LinkInfo) -> impl Iterator<Item = (&'a str, &'a Source)> {
    paths_of(link).filter_map(|p| s.by_path.get_key_value(p)).map(|(k, src)| (k.as_str(), src))
}

/// The most bytes of supplied files kept.
pub fn budget() -> usize {
    sources().budget
}

/// The bytes of supplied files kept now.
pub fn bytes() -> usize {
    sources().bytes()
}

/// Keep at most `bytes` of supplied files, dropping the least recently drawn beyond it.
pub fn set_budget(bytes: usize) {
    let mut s = sources();
    s.budget = bytes;
    s.evict(None);
}

/// Give the sources the host can supply, by the path links name; a path already a source takes
/// the new URL (asked for again from it, the file the old one supplied dropped at once and what
/// is on its way from it dropped when it comes), and one that failed is asked for again.
/// `resolution` (ppi), when given, is the most any placement is asked for at from now on. Returns
/// how many paths are new; refused, adding none, when the sources would pass [`MAX_SOURCES`].
pub fn add(list: Vec<(String, LinkSource)>, resolution: Option<f64>) -> Result<usize, String> {
    vectorcraft_doc::links::set_link_resolver(|d, key| {
        // Every lookup of a preview comes here, many of them in a frame.
        if sources().keeps_none() || (key.is_none() && !d.images.values().any(ImageBlob::is_proxy)) {
            return BTreeMap::new();
        }
        let art = with_brushes_showing(d, key);
        supplied_for(&sources(), &art, key)
    });
    let mut s = sources();
    let new: BTreeSet<&str> = list.iter().map(|(p, _)| p.as_str()).filter(|p| !s.by_path.contains_key(*p)).collect();
    if s.by_path.len() + new.len() > MAX_SOURCES {
        return Err(format!("there may be at most {MAX_SOURCES} sources"));
    }
    if resolution.is_some() {
        s.resolution = resolution;
    }
    link_notes::note_shown_files();
    let mut added = 0;
    for (path, link) in list {
        let Some(src) = s.by_path.get_mut(&path) else {
            s.by_path.insert(path, Source::new(link));
            added += 1;
            continue;
        };
        if src.link.url != link.url {
            // Another URL may serve another file (a new sidecar alone changes no pixels).
            *src = Source::new(link);
            continue;
        }
        if src.fetch == Fetch::Failed {
            src.fetch = Fetch::Idle;
        }
        src.link = link;
    }
    s.given = true;
    s.changed();
    Ok(added)
}

/// The Links panel shows a link as found while either path has a working source.
pub fn sourced(link: &vectorcraft_doc::LinkInfo) -> bool {
    let s = sources();
    sources_of(&s, link).any(|(_, src)| src.fetch != Fetch::Failed)
}

/// The main subject the sidecar the host gave for the file `link` names (a source by its relative
/// path or its path), as fractions of the file's `pixels` (width, height: for regions in pixels).
/// A supplied file is upright ([`supply`]), so its stored pixels are the ones it shows.
pub fn subject(link: &vectorcraft_doc::LinkInfo, pixels: (u32, u32)) -> Option<vectorcraft_doc::links::ImageRegion> {
    let s = sources();
    let sidecar = sources_of(&s, link).find_map(|(_, src)| src.link.sidecar.as_ref())?;
    crate::cmd::fileio::regions::main_subject_in(sidecar.as_bytes(), pixels)
}

/// How many paths are sources, and the resolution they are asked for at.
pub fn summary() -> (usize, f64) {
    let s = sources();
    (s.by_path.len(), s.resolution.unwrap_or(DEFAULT_RESOLUTION))
}

/// The scale a pixel size asked for is rounded up to: steps of √2, so a small resize is still
/// covered and sizes asked for repeat; at most 1 (the file itself).
fn stepped(scale: f64) -> f64 {
    if scale.is_finite() { step_over(scale).min(1.0) } else { 1.0 }
}

/// The step at or over `scale`.
fn step_over(scale: f64) -> f64 {
    2f64.powf((scale.max(1e-6).log2() * 2.0).ceil() / 2.0)
}

/// The most pixels a side asked for of a file whose size isn't known.
const MAX_UNKNOWN_SIDE: f64 = 16384.0;

type Placements = HashMap<String, ((u32, u32), f64)>;

/// For each linked image of `d`, by key: its file's pixel size and the scale (pixels per file
/// pixel, at most 1) its largest placement needs at `resolution`: its transform composed with each
/// symbol instance or graphic in type it is drawn through. Every layer counts, hidden and template
/// ones too, and the art of patterns and graph designs, at its own size (a fill scales a pattern as
/// it paints). An image shown in a way not measured here needs its file whole, however small it is
/// placed elsewhere: under an effect that changes geometry, in an envelope or in perspective, or in
/// a symbol that a brush, a style or a 3D surface shows. One that only symbols nothing places hold
/// needs nothing, and is left out. An imported missing-file tile ([`is_tile`]) has the pixels of no
/// file: its scale is of its own pixels and may be over 1, and where its size is not measured it is
/// the size it has by itself.
fn needs(d: &Document, resolution: f64) -> Placements {
    #[cfg(test)]
    MEASURES.set(MEASURES.get() + 1);
    let (linked, tiles) = symbols_with_links(d);
    let mut found = Needs {
        d,
        resolution,
        linked,
        tiles,
        expanding: vec![],
        reached: HashSet::new(),
        seen: HashSet::new(),
        left: MAX_SYMBOL_OBJECTS,
        unmeasured: false,
        out: HashMap::new(),
    };
    let roots = d.layers.iter().chain(d.patterns.iter().flat_map(|p| &p.art)).chain(d.graph_designs.iter().map(|g| &g.art));
    for root in roots {
        found.visit(root, Affine::IDENTITY);
    }
    found.unmeasured = true;
    for (root, _) in &d.mounted_art {
        found.visit(root, Affine::IDENTITY);
    }
    if !found.linked.is_empty() {
        for name in crate::cmd::brushsym::symbols_shown_as_graphics(d) {
            found.visit_symbol(&name, Affine::IDENTITY);
        }
    }
    if found.linked.iter().any(|name| !found.reached.contains(name)) {
        for name in crate::cmd::brushsym::placed_symbols(d, vec![]) {
            if !found.reached.contains(name.as_str()) {
                found.visit_symbol(&name, Affine::IDENTITY);
            }
        }
    }
    found.out
}

/// The scale [`needs`] finds for image `key` of `d` at the default resolution.
#[cfg(test)]
pub(crate) fn needed_scale(d: &Document, key: &str) -> Option<f64> {
    needs(d, DEFAULT_RESOLUTION).get(key).map(|(_, scale)| *scale)
}

/// Runs `f` on `n` and everything in it, opacity masks included.
fn each_node<'a>(n: &'a Node, f: &mut impl FnMut(&'a Node)) {
    f(n);
    if let Some(mask) = &n.extras().mask {
        each_node(&mask.art, f);
    }
    for c in n.children().into_iter().flatten() {
        each_node(c, f);
    }
}

/// Symbols that show a linked image directly or through another symbol,
/// and whether any of the linked images is a missing-file tile.
fn symbols_with_links(d: &Document) -> (HashSet<&str>, bool) {
    let mut linked = HashSet::new();
    let mut tiles = false;
    // Each symbol without a linked image of its own, with the symbols its art shows.
    let mut others: Vec<(&str, Vec<&str>)> = vec![];
    for sym in &d.symbols {
        let (mut links, mut shows) = (false, vec![]);
        each_node(&sym.art, &mut |n| match &n.kind {
            NodeKind::Image(im) if im.link.is_some() => {
                links = true;
                tiles |= is_tile(d, im);
            }
            NodeKind::SymbolInstance { symbol, .. } => shows.push(symbol.as_str()),
            NodeKind::Text(t) => shows.extend(t.runs.iter().filter_map(|r| r.inline.as_ref()).map(|i| i.symbol.as_str())),
            _ => {}
        });
        if links {
            linked.insert(sym.name.as_str());
        } else {
            others.push((&sym.name, shows));
        }
    }
    loop {
        let before = linked.len();
        others.retain(|(name, shows)| !(shows.iter().any(|s| linked.contains(s)) && linked.insert(name)));
        if linked.len() == before {
            return (linked, tiles);
        }
    }
}

/// The most objects [`needs`] looks at in the symbols a document places. Symbols nested in symbols, each at sizes of
/// its own, draw exponentially many; past this, the linked images in symbols need their files whole.
const MAX_SYMBOL_OBJECTS: usize = 1 << 20;

/// What [`needs`] finds as it walks a document.
struct Needs<'a> {
    d: &'a Document,
    resolution: f64,
    /// The symbols that show linked images: no other is looked in.
    linked: HashSet<&'a str>,
    /// The symbols the walk is in.
    expanding: Vec<&'a str>,
    /// The symbols it has been in.
    reached: HashSet<&'a str>,
    /// Under an effect a known file is needed whole, but a tile still
    /// needs the transform of each instance to estimate its pixel size.
    tiles: bool,
    seen: HashSet<(&'a str, bool, [u64; 4])>,
    /// How many more objects it looks at in symbols.
    left: usize,
    /// The final size is unknown. Known-size originals are requested in full.
    unmeasured: bool,
    out: Placements,
}

/// Is `n` drawn otherwise than by its transform: under an effect that changes geometry or a 3D effect, bent by an
/// envelope, in perspective, or an image with corners of its own?
fn reshaped(n: &Node) -> bool {
    use vectorcraft_render::effects::{is_geometry, is_three_d};
    matches!(n.kind, NodeKind::Envelope { .. })
        || n.appearance.effects.iter().any(|e| e.visible && (is_geometry(&e.id) || is_three_d(&e.id)))
        || n.is_distorted_image()
        || n.projection().is_some()
}

impl<'a> Needs<'a> {
    /// Take the larger scale along the two image axes. Where the final
    /// size is unknown, ask for a known file whole. A tile can only use
    /// its placement before effects, even above one pixel per tile pixel.
    fn need(&mut self, im: &ImageObject, placed: Affine, measured: bool) {
        let tile = is_tile(self.d, im);
        let scale = if measured || tile {
            let [a, b, c, d, _, _] = (placed * im.xf).as_coeffs();
            a.hypot(b).max(c.hypot(d)) / POINTS_PER_INCH * self.resolution
        } else {
            1.0
        };
        if scale.is_finite() {
            let e = self.out.entry(im.key.clone()).or_insert(((im.width, im.height), 0.0));
            e.1 = e.1.max(if tile { scale } else { scale.min(1.0) });
        }
    }

    /// Fall back to each image's own placement when symbol expansion stops.
    fn whole(&mut self, n: &'a Node) {
        each_node(n, &mut |n| {
            if let NodeKind::Image(im) = &n.kind
                && im.link.is_some()
            {
                self.need(im, Affine::IDENTITY, false);
            }
        });
    }

    /// The art of the symbol named `name`, drawn by `placed`.
    fn visit_symbol(&mut self, name: &str, placed: Affine) {
        let d = self.d;
        let Some(sym) = d.symbols.iter().find(|s| s.name == name && self.linked.contains(name)) else { return };
        let [a, b, c, dd, _, _] = placed.as_coeffs();
        let size = if self.unmeasured && !self.tiles { [0; 4] } else { [a, b, c, dd].map(f64::to_bits) };
        if self.left == 0 || self.expanding.contains(&sym.name.as_str()) || !self.seen.insert((&sym.name, self.unmeasured, size)) {
            return;
        }
        self.reached.insert(&sym.name);
        self.expanding.push(&sym.name);
        self.visit(&sym.art, placed);
        self.expanding.pop();
    }

    fn visit(&mut self, n: &'a Node, placed: Affine) {
        let around = self.unmeasured;
        self.unmeasured |= reshaped(n);
        self.visit_in(n, placed);
        self.unmeasured = around;
    }

    fn visit_in(&mut self, n: &'a Node, placed: Affine) {
        if !self.expanding.is_empty() {
            if self.left == 0 {
                return;
            }
            self.left -= 1;
            if self.left == 0 {
                for sym in &self.d.symbols {
                    self.whole(&sym.art);
                }
                return;
            }
        }
        if let Some(mask) = &n.extras().mask {
            self.visit(&mask.art, placed);
        }
        match &n.kind {
            NodeKind::Image(im) if im.link.is_some() => self.need(im, placed, !self.unmeasured),
            NodeKind::SymbolInstance { symbol, xf } => self.visit_symbol(symbol, placed * *xf),
            // Type is laid out only for graphics that show linked images.
            NodeKind::Text(t) if t.runs.iter().any(|r| r.inline.as_ref().is_some_and(|i| self.linked.contains(i.symbol.as_str()))) => {
                let resolved = self.d.inline_resolved(t);
                let layout = vectorcraft_text::layout(vectorcraft_text::FontDb::global(), &resolved);
                for ig in &layout.inlines {
                    let Some(symbol) = resolved.runs.get(ig.run).and_then(|r| r.inline.as_ref()).map(|i| i.symbol.as_str()) else { continue };
                    let xf = self.d.inline_placement(symbol, resolved.xf * ig.xf).xf;
                    self.visit_symbol(symbol, placed * xf);
                }
            }
            _ => {
                for c in n.children().into_iter().flatten() {
                    self.visit(c, placed);
                }
            }
        }
    }
}

/// The pixel size of the preview image `key` of `d` shows while its file is unread.
fn preview_size(d: &Document, key: &str) -> Option<(u32, u32)> {
    let blob = d.stored_picture(key).filter(|b| b.is_proxy())?;
    image::ImageReader::new(std::io::Cursor::new(&blob.bytes[..])).with_guessed_format().ok()?.into_dimensions().ok()
}

/// The pixel size to ask for of a file of `file` pixels whose placements need `scale` of them:
/// rounded up a step ([`stepped`]), never fewer than its preview has (`preview`: what is drawn
/// meanwhile, which fewer pixels would blur) or any preview would ([`PROXY_SIZE`]: a link whose file was
/// never read shows a smaller stand-in), never more than the file has. A scale over 1 is a missing-file
/// tile's, whose file may have any size.
fn size_for(file: (u32, u32), scale: f64, preview: Option<(u32, u32)>) -> (u32, u32) {
    let (w, h) = file;
    if scale > 1.0 {
        let side = |pixels: u32| (f64::from(pixels) * step_over(scale)).ceil().clamp(1.0, MAX_UNKNOWN_SIDE) as u32;
        return (side(w), side(h));
    }
    let least = preview.map_or(0.0, |(pw, ph)| (f64::from(pw) / f64::from(w.max(1))).max(f64::from(ph) / f64::from(h.max(1))));
    let scale = stepped(scale).max(least).max(f64::from(PROXY_SIZE) / f64::from(w.max(h).max(1))).min(1.0);
    (((f64::from(w) * scale).ceil() as u32).clamp(1, w.max(1)), ((f64::from(h) * scale).ceil() as u32).clamp(1, h.max(1)))
}

/// Use the same measure as the preview and the URL's `{side}`. The short
/// dimension can round to a pixel at very different resolutions.
fn long_side((width, height): (u32, u32)) -> u32 {
    width.max(height)
}

/// Allow one pixel of rounding when a host scales the original.
fn covers(kept: u32, asked: u32) -> bool {
    kept.saturating_add(1) >= asked
}

/// The URL of `source` for `width` × `height` pixels.
fn url_for(source: &LinkSource, width: u32, height: u32) -> String {
    source.url.replace("{width}", &width.to_string()).replace("{height}", &height.to_string()).replace("{side}", &width.max(height).to_string())
}

/// Fetch and display the same linked previews. An object's private
/// pixels and a stored original both take precedence over a supply.
fn each_preview<'a>(d: &'a Document, wanted: impl Fn(&str) -> bool, mut visit: impl FnMut(&'a ImageObject, &'a vectorcraft_doc::LinkInfo)) {
    d.visit_images(|_, im| {
        if let Some(link) = &im.link
            && im.pixels.is_none()
            && wanted(&im.key)
            && !d.mounted_picture(&im.key)
            && d.stored_picture(&im.key).is_some_and(ImageBlob::is_proxy)
        {
            visit(im, link);
        }
    });
}

fn paths(s: &Sources, d: &Document, wanted: impl Fn(&str) -> bool) -> BTreeMap<String, BTreeSet<String>> {
    let mut images: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    each_preview(d, wanted, |im, link| {
        let paths = images.entry(im.key.clone()).or_default();
        paths.extend(sources_of(s, link).map(|(path, _)| path.to_string()));
    });
    images
}

/// Drawing and loading choose the same answer. Only loading retries dropped
/// files, paying for the bytes they add out of the room left for this document.
fn request_pictures(
    s: &mut Sources,
    d: &Document,
    images: &BTreeMap<String, BTreeSet<String>>,
    need: &Placements,
    mut room: Option<usize>,
    out: &mut Vec<SourceRequest>,
) -> Loading {
    // Different picture keys can name the same path. Decide its largest
    // request first so a smaller placement can share that fetch.
    let mut result = Loading::default();
    let mut requests = Vec::new();
    for (key, paths) in images {
        let Some(&(file, scale)) = need.get(key) else {
            result.loaded += 1;
            continue;
        };
        let shape = proportions(d, key, file);
        let size = size_for(file, scale, preview_size(d, key));
        requests.push((paths, shape, size));
    }
    requests.sort_by_key(|&(_, _, size)| std::cmp::Reverse(long_side(size)));
    let mut over = HashSet::new();
    for (paths, shape, (width, height)) in requests {
        let side = width.max(height);
        let sources = || paths.iter().filter_map(|p| Some((p, s.by_path.get(p)?)));
        if sources().any(|(_, src)| src.shows(shape).is_some_and(|k| k.answers(shape, side))) {
            result.loaded += 1;
            continue;
        }
        if room.is_some() && !FETCHER.load(Ordering::Relaxed) {
            result.failed += 1;
            continue;
        }
        if sources().any(|(_, src)| matches!(src.fetch, Fetch::Pending { side: pending } if pending >= side)) {
            result.loading += 1;
            continue;
        }
        let mut blocked = false;
        let next = sources()
            .filter_map(|(path, src)| {
                if src.fetch == Fetch::Failed || src.kept.as_ref().is_some_and(|k| k.answers(shape, side)) {
                    return None;
                }
                let extra = src.retry_cost(side).saturating_sub(src.reserved());
                // With no room, don't bypass this document's blocked
                // larger request. A drop in another document alone must
                // still let us replace oversized files with smaller ones.
                if room.map_or_else(|| src.dropped(side), |left| extra > left || (left == 0 && over.contains(path))) {
                    over.insert(path);
                    blocked = true;
                    return None;
                }
                Some((path, extra, src))
            })
            .min_by_key(|(_, _, src)| (src.fetch == Fetch::Idle, src.kept.is_none()));
        let Some((path, extra, src)) = next else {
            result.failed += 1;
            result.over_budget += usize::from(blocked);
            continue;
        };
        let url = url_for(&src.link, width, height);
        if let Some(left) = &mut room {
            *left -= extra;
        }
        if let Some(src) = s.by_path.get_mut(path) {
            s.requests += 1;
            src.request = s.requests;
            src.fetch = Fetch::Pending { side };
            out.push(SourceRequest { id: s.requests, path: path.clone(), url, width, height });
            result.loading += 1;
        }
    }
    result
}

/// The requests of `list` whose paths still wait for them.
fn awaited(s: &Sources, mut list: Vec<SourceRequest>) -> Vec<SourceRequest> {
    list.retain(|r| s.by_path.get(&r.path).is_some_and(|src| src.waits_for(r)));
    list
}

/// The files to fetch now: those `links.loadSources` asked for, and for each linked image with a
/// source that was drawn magnified past the pixels it shows since the last call (or before its
/// source was given) and shows fewer than its placements need, its file at the size they need; each
/// path once until it is supplied or fails, and again when a larger size is needed. Files the
/// budget dropped are not asked for again by being drawn (each fetch could drop another, forever):
/// `links.loadSources` asks for them when they fit.
pub fn requests(session: &Session) -> Vec<SourceRequest> {
    let mut keys = link_notes::take_wanted();
    let mut s = sources();
    s.note_shown();
    // What loadSources asked for, unless a new URL or a larger request has overtaken it.
    let mut out = std::mem::take(&mut s.outbox);
    // Those drawn before their source came, looked at again once sources are given.
    if std::mem::take(&mut s.given) {
        keys.append(&mut std::mem::take(&mut s.waiting));
    }
    if keys.is_empty() {
        return awaited(&s, out);
    }
    if s.by_path.is_empty() {
        for key in keys {
            if s.waiting.len() >= MAX_SOURCES {
                break;
            }
            s.waiting.insert(key);
        }
        return awaited(&s, out);
    }
    // Mounting and measuring can read pictures. Neither may hold the sources.
    drop(s);
    for st in session.documents() {
        let d = with_matching_brushes(&st.doc, &|key| keys.contains(key));
        request_drawn(&d, &keys, &mut out);
    }
    // A larger placement in another document can supersede an earlier request.
    awaited(&sources(), out)
}

/// Only paths in this document can supply its pixels. Another package may
/// link the same picture by a different path, even with the same content key.
fn request_drawn(d: &Document, keys: &BTreeSet<String>, out: &mut Vec<SourceRequest>) {
    let mut s = sources();
    let mut found = paths(&s, d, |key| keys.contains(key));
    // A missing or failed source needs no placement measurement until the host gives it again.
    found.retain(|key, paths| {
        let available = paths.iter().any(|p| s.by_path.get(p).is_some_and(|src| src.fetch != Fetch::Failed));
        if !available && s.waiting.len() < MAX_SOURCES {
            s.waiting.insert(key.clone());
        }
        available
    });
    if found.is_empty() {
        return;
    }
    let resolution = s.resolution.unwrap_or(DEFAULT_RESOLUTION);
    drop(s);
    let need = needs(d, resolution);
    request_pictures(&mut sources(), d, &found, &need, None, out);
}

/// Were linked images drawn larger than the pixels they show since [`requests`] last looked? (A web
/// shell asks for another frame then, whose [`requests`] fetches them.)
pub fn drawn_since() -> bool {
    link_notes::has_wanted()
}

/// The most bytes one supplied file may have.
pub const MAX_SUPPLIED: usize = 256 << 20;

/// The image `bytes` hold, kept as they are, and its pixel size: a format the image decoder reads
/// (PNG, JPEG, GIF, WebP, TIFF, BMP), not one Open converts first (PSD, TGA, HEIC, JPEG XL, ...). A picture whose EXIF orientation
/// turns or flips it is refused: a supplied file is drawn and printed as its pixels are stored, so
/// a host supplies it upright. Its pixels are decoded once whole, within the decode allowance
/// (`MAX_RASTER_ALLOC`, as Open's), so a file whose header reads but whose pixels are cut short is
/// refused, not drawn or printed in part; a picture past the allowance is kept, and the renderer
/// draws it at reduced size as it does an opened one.
fn checked(bytes: Vec<u8>) -> Result<((u32, u32), ImageBlob), String> {
    if let Some(o) = vectorcraft_doc::cmyk::exif_orientation(&bytes) {
        return Err(format!("supply the picture upright (its EXIF orientation is {})", o.to_exif()));
    }
    let reader =
        image::ImageReader::new(std::io::Cursor::new(&bytes[..])).with_guessed_format().map_err(|e| format!("the file does not read: {e}"))?;
    let format = reader.format().ok_or("the file is no picture format VectorCraft reads")?;
    let size = reader.into_dimensions().map_err(|e| format!("the picture's header does not read: {e}"))?;
    if size.0 == 0 || size.1 == 0 {
        return Err("the picture has no pixels".into());
    }
    let blob = ImageBlob::new(format.to_mime_type(), bytes).checked_with_proxy(false).ok_or("the picture's pixels do not read")?;
    Ok((size, blob))
}

/// An imported missing-file tile has no intrinsic proportions. A real preview
/// (even one of this same size) still tells us the shape of the original.
fn proportions(d: &Document, key: &str, size: (u32, u32)) -> (u32, u32) {
    if size == (MISSING_SIDE, MISSING_SIDE) && d.stored_picture(key).is_some_and(ImageBlob::is_missing_placeholder) { (0, 0) } else { size }
}

/// Is `im` an imported missing-file tile, whose file's size isn't known?
fn is_tile(d: &Document, im: &ImageObject) -> bool {
    proportions(d, &im.key, (im.width, im.height)) == (0, 0)
}

// Recheck on lookup too. A document opened after a tile was supplied
// can have a finer preview of the same file.
fn covers_preview(size: (u32, u32), file: (u32, u32)) -> bool {
    long_side(size) >= PROXY_SIZE.min(long_side(file))
}

/// Do pixels of `size` show a file of `file` pixels in its proportions, to the pixel either way?
fn same_shape(size: (u32, u32), file: (u32, u32)) -> bool {
    let (sw, sh, w, h) = (u64::from(size.0), u64::from(size.1), u64::from(file.0), u64::from(file.1));
    (sw * h).abs_diff(sh * w) <= w.max(h)
}

/// The file at `path` (a source) as the host supplied it: kept for the linked images of the open
/// documents that link it, shown in their previews' place and used for output. Returns how many
/// images (by key) it is kept for and its pixel size. Not an edit. Supplied by hand, it answers for
/// its own resolution.
pub fn supply(session: &mut Session, path: &str, bytes: Vec<u8>) -> Result<(usize, (u32, u32)), String> {
    supply_as(session, path, bytes, None)
}

/// What a fetch for request `req` brought ([`supply`]). The fetch the path waits for settles it:
/// what it brought is kept, unless it is fewer pixels than are kept already (more than a pixel
/// fewer than it asked for are kept, but the source fails: asked again, the host would send no
/// more), refused for the budget, or no picture (the source fails, what was kept stays). One it no
/// longer waits for can improve an idle source only if it is still the latest request for
/// this URL assignment. A change of URL or a newer request invalidates it permanently.
pub fn supply_fetched(session: &mut Session, req: &SourceRequest, bytes: Vec<u8>) -> Result<(usize, (u32, u32)), String> {
    // Before the file is decoded: a reply nothing waits for costs no decode.
    fetch_taken(&sources(), &req.path, req)?;
    supply_as(session, &req.path, bytes, Some(req))
}

/// Is a fetch for `req` taken for `path` now: `Ok(true)` when it is the one the path waits for,
/// `Ok(false)` when it may still settle an idle source or add pixels to those kept?
fn fetch_taken(s: &Sources, path: &str, req: &SourceRequest) -> Result<bool, String> {
    let src = s.by_path.get(path).ok_or_else(|| no_source(path))?;
    if url_for(&src.link, req.width, req.height) != req.url {
        return Err(format!("{path}: its source has moved since it was asked for"));
    }
    if src.waits_for(req) {
        return Ok(true);
    }
    if src.request == req.id && src.fetch == Fetch::Idle && src.kept.as_ref().is_none_or(|k| req.width.max(req.height) > long_side(k.size)) {
        return Ok(false);
    }
    Err(format!("{path}: its source no longer waits for this fetch"))
}

fn no_source(path: &str) -> String {
    format!("{path} is no link source: give it with links.addSources first")
}

fn supply_as(session: &mut Session, path: &str, bytes: Vec<u8>, req: Option<&SourceRequest>) -> Result<(usize, (u32, u32)), String> {
    let read = if bytes.len() > MAX_SUPPLIED { Err(format!("larger than {} MB", MAX_SUPPLIED >> 20)) } else { checked(bytes) };
    // The images linking it, by key, with their files' sizes.
    let mut images: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for st in &session.docs {
        with_brush_art(&st.doc).visit_images(|_, im| {
            if im.link.as_ref().is_some_and(|l| paths_of(l).any(|p| p == path)) {
                images.insert(im.key.clone(), proportions(&st.doc, &im.key, (im.width, im.height)));
            }
        });
    }
    let read = read.and_then(|(size, blob)| {
        let matching = images.values().filter(|file| same_shape(size, **file));
        let of = format!("its {} × {} pixels are", size.0, size.1);
        match matching.clone().filter(|file| covers_preview(size, **file)).count() {
            0 if !images.is_empty() && matching.count() == 0 => Err(format!("{of} not in the linked file's proportions")),
            // What is kept is what is shown: never coarser than the preview.
            0 if !images.is_empty() => Err(format!("{of} fewer than the link's preview has")),
            count => Ok((size, blob, count)),
        }
    });
    let mut s = sources();
    // Looked at again: the source may have moved while the file was decoded.
    let awaited = match req {
        Some(r) => fetch_taken(&s, path, r)?,
        None => false,
    };
    let limit = s.budget;
    let tick = s.tick;
    let src = s.by_path.get_mut(path).ok_or_else(|| no_source(path))?;
    let (size, blob, count) = match read {
        Ok(found) => found,
        Err(e) => {
            // Bad bytes supplied by hand fail the source whatever is on its way.
            if awaited || req.is_none() {
                src.fetch = Fetch::Failed;
                moved();
            }
            return Err(format!("{path}: {e}"));
        }
    };
    // Kept pixels never give way to fewer: the reply the path waited for fails it, others are let be.
    if let Some(k) = src.kept.as_ref().filter(|k| !covers(long_side(size), long_side(k.size))) {
        let reason = format!("its {} pixels on the longer side are fewer than the {} kept", long_side(size), long_side(k.size));
        if awaited {
            src.fetch = Fetch::Failed;
            moved();
        }
        return Err(format!("{path}: {reason}"));
    }
    // The fetch the path waits for settles it, and so does a file supplied by hand, unless a fetch for
    // more pixels than it has is on its way, which will.
    if awaited || (req.is_none() && !matches!(src.fetch, Fetch::Pending { side } if !covers(long_side(size), side))) {
        src.fetch = Fetch::Idle;
    }
    if count == 0 {
        // No open document links it: nothing is kept.
        moved();
        return Ok((0, size));
    }
    let bytes = blob.bytes.len();
    let short = req.filter(|r| awaited && !covers(long_side(size), r.width.max(r.height)));
    // Only a tile can ask for more than the file has. A known placement
    // of the same file can confirm its full size, or disprove it.
    let whole = short.is_some()
        && images.values().any(|file| *file == (0, 0))
        && images.values().filter(|file| same_shape(size, **file)).all(|file| covers(long_side(size), long_side(*file)));
    let short = short.filter(|_| !whole);
    let requested = req.filter(|r| r.url != src.link.url).map_or(0, |r| r.width.max(r.height));
    let kept = Kept { size, blob, whole, used: tick + 1 };
    let side = short.map_or_else(|| kept.coverage(), |r| r.width.max(r.height));
    src.costs.retain(|c| c.requested != requested);
    src.costs.push(Cost { side, requested, bytes });
    if bytes > limit {
        // Those kept before stay.
        src.record_drop(side);
        moved();
        return Err(format!("{path} is larger than the linked images' budget ({} MB, view.imageCache linked): it shows its preview", limit >> 20));
    }
    src.kept = Some(kept);
    if short.is_some() {
        src.fetch = Fetch::Failed;
    }
    s.changed();
    s.evict(Some(path));
    s.tick += 1;
    match short {
        Some(r) => Err(format!("{path}: its {} × {} pixels are fewer than the {} × {} asked for", size.0, size.1, r.width, r.height)),
        None => Ok((count, size)),
    }
}

/// The fetch for request `req` failed: when it is the one its path waits for, the path's file is
/// not asked for again until the host gives its source again, and its images show, and print, what
/// was kept before (their previews when nothing was); counted failed by `links.loadSources`. One
/// its path no longer waits for (its source moved, or a larger fetch overtook it) says nothing of
/// the source now and is let be (false).
pub fn fetch_failed(req: &SourceRequest) -> bool {
    let mut s = sources();
    let Some(src) = s.by_path.get_mut(&req.path).filter(|src| src.waits_for(req)) else { return false };
    src.fetch = Fetch::Failed;
    moved();
    true
}

/// Does a host fetch what [`requests`] asks for (the web shell)? Without one (the desktop, a
/// headless host), nothing is asked for: a host supplies files by hand ([`supply`]).
static FETCHER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Say whether a host fetches what [`requests`] asks for: the web shell does, once it runs.
pub fn set_fetcher(fetches: bool) {
    if fetches {
        link_notes::note_shown_files();
    }
    FETCHER.store(fetches, Ordering::Relaxed);
}

/// Does the source still wait for this particular request, even across retries? A fetch
/// it no longer waits for is not started, or is given up.
pub fn awaits(req: &SourceRequest) -> bool {
    sources().by_path.get(&req.path).is_some_and(|src| src.waits_for(req))
}

/// Has `path`'s source failed?
pub fn is_failed(path: &str) -> bool {
    sources().by_path.get(path).is_some_and(|src| src.fetch == Fetch::Failed)
}

/// A kept file's size in pixels and its bytes.
#[cfg(test)]
type KeptFile = ((u32, u32), Arc<Vec<u8>>);

/// The size in pixels and the bytes of the file kept for `path`.
#[cfg(test)]
pub(crate) fn kept(path: &str) -> Option<KeptFile> {
    sources().by_path.get(path)?.kept.as_ref().map(|k| (k.size, k.blob.bytes.clone()))
}

/// Drop the file kept for `path`, as the budget does.
#[cfg(test)]
pub(crate) fn drop_kept(path: &str) {
    let mut s = sources();
    if let Some(src) = s.by_path.get_mut(path) {
        src.evict();
    }
    s.changed();
}

/// How the active document's linked images with sources stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loading {
    /// Images that show the pixels their placements need.
    pub loaded: usize,
    /// Images still to be supplied.
    pub loading: usize,
    /// Images whose source failed, or whose file the budget leaves out: they show, and print, their
    /// previews (or fewer pixels than they need).
    pub failed: usize,
    /// Of those failed, the images whose files do not fit the budget (`view.imageCache` linked)
    /// beside the others kept.
    pub over_budget: usize,
}

/// Ask for every linked image of `d` that has a source and lacks the pixels its placements need,
/// drawn or not (a host does this before printing), the requests handed out by the next
/// [`requests`]; tells how they stand. Files the budget dropped, or refused, are asked for again
/// only while they fit beside the document's own files kept and asked for again before them (other
/// documents' files give way): otherwise each would drop another, and the host is told they are
/// over budget. Without a host that fetches ([`set_fetcher`]) nothing is asked for: what lacks its
/// pixels is failed until supplied by hand.
pub fn load_all(d: &Document) -> Loading {
    let resolution = summary().1;
    // Not while the sources are held: measuring the document may read a picture, which asks them.
    let d = &*with_brush_art(d);
    let need = needs(d, resolution);
    let mut s = sources();
    let mut images = paths(&s, d, |_| true);
    images.retain(|_, paths| !paths.is_empty());
    // The document's own files are the last to go for the budget.
    s.tick += 1;
    let tick = s.tick;
    let mut room = s.budget;
    for path in images.values().flatten().collect::<BTreeSet<_>>() {
        if let Some(src) = s.by_path.get_mut(path) {
            room = room.saturating_sub(src.reserved());
            if let Some(k) = &mut src.kept {
                k.used = tick;
            }
        }
    }
    let earlier = std::mem::take(&mut s.outbox);
    let mut outbox = awaited(&s, earlier);
    let result = request_pictures(&mut s, d, &images, &need, Some(room), &mut outbox);
    s.outbox = outbox;
    result
}

/// `d` with the art of its stored brushes set on it ([`with_brush_art`]) when that art names the picture
/// `key`, or, without one, any preview. Mounting reads every brush, so the stored library is searched
/// for the names first.
pub(crate) fn with_brushes_showing<'a>(d: &'a Document, key: Option<&str>) -> Cow<'a, Document> {
    with_matching_brushes(d, &|s| key.is_none_or(|key| key == s) && d.stored_picture(s).is_some_and(ImageBlob::is_proxy))
}

fn with_matching_brushes<'a>(d: &'a Document, wanted: &dyn Fn(&str) -> bool) -> Cow<'a, Document> {
    fn names(v: &serde_json::Value, wanted: &dyn Fn(&str) -> bool) -> bool {
        match v {
            serde_json::Value::String(s) => wanted(s),
            serde_json::Value::Array(a) => a.iter().any(|v| names(v, wanted)),
            serde_json::Value::Object(o) => o.values().any(|v| names(v, wanted)),
            _ => false,
        }
    }
    if d.unknown.get(vectorcraft_brush::DOC_KEY).is_some_and(|stored| names(stored, wanted)) { with_brush_art(d) } else { Cow::Borrowed(d) }
}

/// The linked images of `d` that show their previews and whose files a source supplied, with the
/// blobs they show then: the file's pixels, the preview kept beside them, as once a file is read.
fn supplied_for(s: &Sources, d: &Document, key: Option<&str>) -> BTreeMap<String, ImageBlob> {
    // Several placements can link the same picture by different paths. Use the
    // largest matching answer across all of them, just as load_all does.
    let mut best: BTreeMap<&str, &Kept> = BTreeMap::new();
    each_preview(
        d,
        |k| key.is_none_or(|wanted| wanted == k),
        |im, link| {
            let shape = proportions(d, &im.key, (im.width, im.height));
            for k in sources_of(s, link).filter_map(|(_, src)| src.shows(shape)) {
                let current = best.entry(&im.key).or_insert(k);
                if long_side(k.size) > long_side(current.size) {
                    *current = k;
                }
            }
        },
    );
    best.into_iter()
        .filter_map(|(key, k)| {
            let preview = d.stored_picture(key)?;
            Some((key.to_owned(), ImageBlob { proxy: Some(preview.bytes.clone()), ..k.blob.clone() }))
        })
        .collect()
}

/// `d` as it is shown: each linked image whose bytes are its preview shows its file as a source
/// supplied it, when one did. `d` itself where none did, and the same document until `d` or the
/// files kept change, so what a renderer keeps of it stays good.
pub fn shown(d: &Arc<Document>) -> Arc<Document> {
    let s = sources();
    if let Some((_, view)) = s.views.iter().find(|(of, _)| std::ptr::eq(of.as_ptr(), Arc::as_ptr(d))) {
        return view.clone();
    }
    if s.keeps_none() || !d.images.values().any(ImageBlob::is_proxy) {
        return d.clone();
    }
    drop(s);
    let art = with_brushes_showing(d, None);
    let mut s = sources();
    let swap = supplied_for(&s, &art, None);
    let view = if swap.is_empty() { return d.clone() } else { Arc::new(with_images(d, swap)) };
    s.views.retain(|(of, _)| of.strong_count() > 0);
    if s.views.len() >= MAX_VIEWS {
        s.views.remove(0);
    }
    s.views.push((Arc::downgrade(d), view.clone()));
    view
}

/// `d` with `images` in place of its own.
fn with_images(d: &Document, images: BTreeMap<String, ImageBlob>) -> Document {
    let mut out = d.clone();
    out.images.extend(images);
    out.use_stored_pictures();
    out
}

/// `d` for output: as [`shown`] shows it.
pub fn for_output(d: &Document) -> Cow<'_, Document> {
    d.drawing_snapshot().map_or(Cow::Borrowed(d), |view| Cow::Owned(*view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_step_up_by_root_two_to_at_most_one() {
        assert_eq!(stepped(1.5), 1.0);
        assert_eq!(stepped(0.5), 0.5);
        assert!((stepped(0.6) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        assert_eq!(stepped(f64::NAN), 1.0);
    }

    /// A picture past the decode allowance is kept as Open keeps one (the renderer draws it at
    /// reduced size), not refused by the image decoder's own default limit.
    #[test]
    fn a_picture_past_the_decode_allowance_is_kept() {
        // A PNG that says it is 23 200 × 23 200 gray pixels: more than the allowance counts as RGBA.
        let png = crate::tests::linkspanel::png_header(23_200, 23_200);
        assert_eq!(checked(png).map(|(size, _)| size), Ok((23_200, 23_200)));
    }

    #[test]
    fn a_source_s_url_takes_the_size_asked_for() {
        let s = LinkSource { url: "p.png?w={width}&h={height}&s={side}".into(), sidecar: None };
        assert_eq!(url_for(&s, 30, 40), "p.png?w=30&h=40&s=40");
    }
}
