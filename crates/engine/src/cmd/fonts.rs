//! Type → Find Font: the fonts a document uses (flagging missing ones), replacing one font with
//! another everywhere or in the selection, and selecting the text that uses a font. Also the fonts
//! available (the bundled and installed ones) and rescanning the installed fonts.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};
use vectorcraft_color::Paint;
use vectorcraft_doc::{AppearanceItem, Document, Node, NodeId, NodeKind, TextKind, TextObject, TextRun};
use vectorcraft_geom::Rect;

use super::panelcmds::listed_artboards;
use super::select::on_artboard;
use super::typecmd::refresh_bounds;
use super::{CommandSpec, Result, Session, always, bad, bool_or, cmd, has_doc, str_param};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "text.fonts",
            "Fonts in Document",
            [],
            None,
            "{selectionOnly?} (the type in the opacity masks of the objects in scope and in the art of the symbols and patterns in scope included: all of the document's, a pattern swatch that nothing paints included, or those the selected objects show through their instances and paints; disabled masks too) → [{family, style, runs, objects, missing, status: exact|substitute|missing, resolved: {family, style}, missingGlyphs, version?: the installed version the type names (when it names one), activation?: pending|failed}] sorted by name. A font is found by any of its names (ヒラギノ角ゴシック = Hiragino Sans) among the loaded and installed fonts; substitute: the family is there but not the style (resolved names the stand-in); missing: the family is unknown (the fallback family stands in); missingGlyphs: characters of its text the resolved font lacks (drawn by a fallback font). For a composite font, status is the worst among the parts its characters are drawn in, and missingGlyphs counts the characters their part's font lacks. activation: for a face of a font index the host gives (RFC-0034; the web build), pending while it is on its way and failed when it couldn't be loaded (text.activateFont asks again); its type draws in the fallback meanwhile",
            has_doc,
            fonts
        ),
        cmd!(
            "text.replaceFont",
            "Replace Font",
            [],
            None,
            "{from: {family, style?}, to: {family (any of its names; stored as the font's own family name, a composite font's as its own name), style?}, selectionOnly?} (style omitted: every style of the family / keep the closest style); the type in the opacity masks of the objects in scope (disabled masks too) and in the art of the symbols and patterns in scope changes too (all of the document's, or those the selected objects show through their instances and paints, so every instance of a symbol and every object a pattern paints follows); text that is hidden or locked, in a hidden or locked group or layer (or group of a symbol's, pattern's or mask's art), in the mask of a hidden or locked object, or on a locked artboard keeps its font; when no run changes (text already set in the new font, or none to change), the document and its undo history stay as they are → {runs: the runs changed, skipped?: the text objects left in the font, warning?: text (some text was left in its font, or the style set isn't available: its type is drawn in the family's closest style)}",
            has_doc,
            replace
        ),
        cmd!(
            "select.font",
            "Select Text by Font",
            [],
            None,
            "{family, style?, scope?: \"document\" (default) | {artboards: [index, …] (0-based whole numbers)} | {layers: [id, …] (layers or sublayers)}} select the text objects using the font, the instances of the symbols whose art uses it, the text whose inline graphics draw such a symbol, the objects painted with a pattern whose art uses it (by a visible fill or stroke whose opacity is above 0, a stroke wider than 0) and the objects whose opacity mask uses it (in type that is not hidden or locked in that art), that are not hidden or locked, in a hidden or locked group or layer, or on a locked artboard; a pattern swatch that nothing paints, or a layer's mask, selects nothing; with scope, only those on one of the artboards (as All on Active Artboard takes them: their bounds overlap it or their center is on it) or in one of the layers → {count}",
            has_doc,
            select_font
        ),
        cmd!(
            query "text.fontList",
            "Font List",
            [],
            None,
            "{family?, style?} → {families: [names]} sorted: the bundled fonts, fonts added and the fonts installed on the system (none on the web), each the family's English (canonical) name for `text.setStyle` and documents (without the system's hidden families, whose names start with a dot; they still resolve by name). Preferences › Type › Show Font Names in English only changes the UI menu labels, not this list; with family: {family, styles: [names] (upright styles by weight, then italics; an error when the family isn't available), axes: [{tag, name, min, default, max, value, hidden}] (a variable font's variation axes, the Character panel's Variable Font sliders, with `value` the setting of `style`, else of the first style; empty for a static font; `hidden`: the font asks for the axis not to be shown)}",
            always,
            font_list
        ),
        cmd!(
            query "text.similarFonts",
            "Show Similar Fonts",
            [],
            None,
            "{family (any of its names), limit?: whole number 1..100000 (default: all)} → {family: the family's own name, families: [names]}: the families `text.fontList` lists, ordered as a font menu's Show Similar Fonts orders them: the family itself first, then those that set the same script (Japanese, Thai or neither), then the others, each group nearest first by VectorCraft's own measure of the faces nearest an upright Regular (OS/2 PANOSE digits, weight and width classes, x-height, cap height and average character width, the italic angle, and the kind; a family that shares none of these numbers with it comes after those that share one); an error when the family isn't available or the font menus don't list it, or `limit` is not a whole number from 1 to 100000",
            always,
            similar_fonts
        ),
        cmd!(
            query "text.glyphCategories",
            "Glyph Categories",
            [],
            None,
            "{family, style?} the OpenType categories of the font's glyphs, what the Glyphs panel's Show menu lists after Alternates for Current Selection: from the font's GSUB table, the glyphs that the single, alternate, multiple and ligature substitutions of each kind's features give, each glyph once by id, in this order: `ligatures` (liga, dlig, hlig), `swashes` (swsh, cswh), `stylisticAlternates` (salt), `ss01` to `ss20`, `smallCaps` (smcp, c2sc), `ornaments` (ornm), `fractions` (frac, afrc, numr, dnom) and `figures` (lnum, onum, pnum, tnum); a kind without glyphs is left out; contextual lookups are not followed → {family, style, categories: [{id, name?: a stylistic set's name in the font, glyphs: [glyph id]}]} (style omitted: the family's first style; an error when the family or style isn't available)",
            always,
            glyph_categories
        ),
        cmd!(
            query "text.activateFont",
            "Activate Font",
            [],
            None,
            "{family, style?: \"Regular\"} ask again for a face of a font index the host gave (RFC-0034) that couldn't be fetched or failed its checks: Missing Fonts' Activate, a retry. Type set in it draws in it once it arrives; until then it is missing. Not an edit → {activating: true}; an error when that face didn't fail",
            always,
            activate_font
        ),
        cmd!(
            "text.rescanFonts",
            "Refresh Font List",
            [],
            None,
            "{} scan the system font folders again, for fonts installed or removed since the app started; text in a font that became available redraws in it, and text in a family that was removed redraws in the fallback font (no fonts are installed on the web) → {families, faces} (families listed, installed faces found)",
            always,
            rescan
        ),
    ]
}

/// Text objects in scope: the selection's (and their descendants') or the whole document's, and
/// the objects among them that have an opacity mask (not the object whose mask is being edited:
/// its art is on the editing layer).
fn scope(s: &Session, selection_only: bool, selected: Option<&[NodeId]>) -> Result<(Vec<NodeId>, Vec<NodeId>)> {
    let st = s.doc()?;
    let editing = st.doc.mask_edit.map(|m| m.object);
    let (mut texts, mut masked) = (vec![], vec![]);
    let mut seen = HashSet::new();
    let mut add = |n: &vectorcraft_doc::Node| {
        n.walk(&mut |c| {
            if seen.insert(c.id) {
                if matches!(c.kind, NodeKind::Text(_)) {
                    texts.push(c.id);
                }
                if c.extras().mask.is_some() && Some(c.id) != editing {
                    masked.push(c.id);
                }
            }
        })
    };
    if selection_only {
        for id in selected.unwrap_or(&st.selection.objects) {
            if let Some(n) = st.doc.node(*id) {
                add(n);
            }
        }
    } else {
        for l in &st.doc.layers {
            add(l);
        }
    }
    Ok((texts, masked))
}

/// Whether `name` is the symbol being edited, whose art is on the editing layer.
fn being_edited(d: &Document, name: &str) -> bool {
    d.symbol_edit.as_ref().is_some_and(|e| e.symbol == name)
}

/// Whether `name` is the pattern being edited, whose tile art is on the editing layer.
fn pattern_being_edited(d: &Document, name: &str) -> bool {
    d.pattern_edit.as_ref().is_some_and(|e| e.pattern == name)
}

/// Whether fill or stroke `i` paints: it is visible, its opacity is above 0 and, a stroke, it is
/// wider than 0.
fn paints(i: &AppearanceItem) -> bool {
    i.visible() && i.opacity() > 0.0 && !matches!(i, AppearanceItem::Stroke(s) if s.width <= 0.0)
}

/// The name of pattern paint `p`.
fn pattern_name(p: &Paint) -> Option<&str> {
    match p {
        Paint::Pattern { pattern, .. } => Some(pattern.as_str()),
        _ => None,
    }
}

/// Whether `r` is laid out as an inline graphic: it has one and holds only its character.
fn draws_inline(r: &TextRun) -> bool {
    r.inline.is_some() && vectorcraft_text::edit::is_inline_text(&r.text)
}

/// The fill and, when it is wider than 0, the stroke of the characters of `r`.
fn run_paints(r: &TextRun) -> impl Iterator<Item = &Paint> {
    [Some(&r.style.fill), (r.style.stroke_width > 0.0).then_some(&r.style.stroke)].into_iter().flatten()
}

/// [`run_paints`] of run `r` of `t` when its characters draw with them. The characters of an
/// inline graphic draw no glyph: their fill and stroke paint only their underline and
/// strikethrough (not on a path or in vertical type, see `vectorcraft_text::decorations`) and the
/// ruby readings that layout draws with their run (`ruby`, as [`ruby_runs`] finds them).
fn drawn_run_paints<'a>(t: &TextObject, ruby: &HashSet<*const TextRun>, r: &'a TextRun) -> impl Iterator<Item = &'a Paint> {
    let drawn = !draws_inline(r) || inline_decorated(t, ruby, r);
    run_paints(r).filter(move |_| drawn)
}

/// The inline graphic runs of `t` that layout draws a ruby reading with. A reading takes the run
/// of the first base character on its line, and type on a path has no ruby. `t` is laid out only
/// when it has ruby and an inline graphic painted with a pattern.
fn ruby_runs(t: &TextObject) -> HashSet<*const TextRun> {
    let patterned = |r: &TextRun| draws_inline(r) && run_paints(r).any(|p| pattern_name(p).is_some());
    if t.ruby.is_empty() || !t.runs.iter().any(patterned) {
        return HashSet::new();
    }
    let lay = vectorcraft_text::layout(vectorcraft_text::FontDb::global(), t);
    lay.ruby.iter().filter_map(|g| t.runs.get(g.run)).filter(|r| draws_inline(r)).map(std::ptr::from_ref).collect()
}

/// Whether inline graphic run `r` of `t` has an underline or strikethrough that draws, or a ruby
/// reading that layout draws with it (it is in `ruby`).
fn inline_decorated(t: &TextObject, ruby: &HashSet<*const TextRun>, r: &TextRun) -> bool {
    let bars = !t.vertical && !matches!(t.kind, TextKind::OnPath { .. });
    if bars && (r.style.underline || r.style.strikethrough) {
        return true;
    }
    ruby.contains(&std::ptr::from_ref(r))
}

/// The patterns that the fills and strokes `n` draws name (of a text object, also those of its
/// characters): those that [`paints`] holds for, and the character paints of the runs that draw
/// (as [`drawn_runs`] finds them: not the overset runs of area type or type on a path) where they
/// draw (as [`drawn_run_paints`] says).
fn paint_patterns(n: &Node) -> Vec<&str> {
    let mut out: Vec<&str> = n.appearance.items.iter().filter(|i| paints(i)).filter_map(|i| pattern_name(i.paint())).collect();
    if let NodeKind::Text(t) = &n.kind
        && t.runs.iter().flat_map(run_paints).any(|p| pattern_name(p).is_some())
    {
        let ruby = ruby_runs(t);
        out.extend(drawn_runs(t).0.into_iter().flat_map(|r| drawn_run_paints(t, &ruby, r)).filter_map(pattern_name));
    }
    out
}

/// The symbols that the inline graphics in the type of `n` draw (as [`drawn_runs`] finds them: not
/// those in the overset runs of area type or type on a path).
fn inline_symbols(n: &Node) -> Vec<&str> {
    match &n.kind {
        NodeKind::Text(t) if t.runs.iter().any(draws_inline) => {
            drawn_runs(t).0.into_iter().filter(|r| draws_inline(r)).filter_map(|r| r.inline.as_ref().map(|art| art.symbol.as_str())).collect()
        }
        _ => vec![],
    }
}

/// Symbols and patterns, by name: those whose art is in scope.
#[derive(Clone, Debug, Default)]
struct Resources {
    symbols: BTreeSet<String>,
    patterns: BTreeSet<String>,
}

impl Resources {
    /// Adds what `n` itself shows: the symbol of an instance, the symbols of the inline graphics in
    /// its type, the patterns its paints name, and what the art of its opacity mask shows (not
    /// hidden or locked objects of that art).
    fn add_own(&mut self, n: &Node) {
        if let NodeKind::SymbolInstance { symbol, .. } = &n.kind {
            self.symbols.insert(symbol.clone());
        }
        self.symbols.extend(inline_symbols(n).into_iter().map(str::to_string));
        self.patterns.extend(paint_patterns(n).into_iter().map(str::to_string));
        if let Some(m) = n.extras().mask.as_deref() {
            self.add(&m.art);
        }
    }

    /// Adds what `n` and its descendants show, leaving out hidden or locked objects and what they
    /// hold.
    fn add(&mut self, n: &Node) {
        if !n.visible || n.locked {
            return;
        }
        self.add_own(n);
        for c in n.children().map(Vec::as_slice).unwrap_or_default() {
            self.add(c);
        }
    }

    /// Adds what the art of the symbols and patterns named shows, until nothing more is added; each
    /// symbol and pattern is read once, so art that shows itself ends.
    fn expand(&mut self, d: &Document) {
        let mut symbols: Vec<String> = self.symbols.iter().cloned().collect();
        let mut patterns: Vec<String> = self.patterns.iter().cloned().collect();
        let boxes = d.symbol_boxes();
        while !symbols.is_empty() || !patterns.is_empty() {
            let mut more = Resources::default();
            for name in symbols.drain(..) {
                if let Some(sym) = boxes.symbol(&name) {
                    more.add(&sym.art);
                }
            }
            for name in patterns.drain(..) {
                for art in d.pattern(&name).map(|p| p.art.as_slice()).unwrap_or_default() {
                    more.add(art);
                }
            }
            symbols.extend(more.symbols.into_iter().filter(|name| self.symbols.insert(name.clone())));
            patterns.extend(more.patterns.into_iter().filter(|name| self.patterns.insert(name.clone())));
        }
    }

    /// The symbols and patterns of `self` that are not in `other`.
    fn difference(&self, other: &Self) -> Self {
        Self {
            symbols: self.symbols.difference(&other.symbols).cloned().collect(),
            patterns: self.patterns.difference(&other.patterns).cloned().collect(),
        }
    }
}

/// The symbols and patterns that the selected objects of `s` show: those of the instances among
/// them and their descendants and the patterns their paints name (also in the art of their
/// opacity masks), and those that the art of these symbols and patterns shows through objects that
/// are not hidden or locked, nor in a hidden or locked group of the art. Returned as (all of them,
/// those shown by objects the Selection tool can reach: not hidden or locked, as
/// `Document::editable` says).
fn selected_art(s: &Session, selected: Option<&[NodeId]>) -> Result<(Resources, Resources)> {
    let st = s.doc()?;
    let (mut all, mut open) = (Resources::default(), Resources::default());
    let editable = st.doc.editable();
    for id in selected.unwrap_or(&st.selection.objects) {
        if let Some(n) = st.doc.node(*id) {
            n.walk(&mut |c| {
                all.add_own(c);
                if editable(c.id) {
                    open.add_own(c);
                }
            });
        }
    }
    drop(editable);
    all.expand(&st.doc);
    open.expand(&st.doc);
    Ok((all, open))
}

/// A text object found in art: its id, the text and whether it is open (neither it nor a group
/// around it, nor an object whose opacity mask holds it, is hidden or locked).
pub(super) type ArtText<'a> = (NodeId, &'a TextObject, bool);

/// Adds the text objects of `n` and its descendants, the art of their opacity masks included, to
/// `out`; each is open when `open` holds and [`ArtText`] says so.
fn art_texts<'a>(n: &'a Node, open: bool, out: &mut Vec<ArtText<'a>>) {
    let open = open && n.visible && !n.locked;
    if let NodeKind::Text(t) = &n.kind {
        out.push((n.id, &**t, open));
    }
    if let Some(m) = n.extras().mask.as_deref() {
        art_texts(&m.art, open, out);
    }
    for c in n.children().map(Vec::as_slice).unwrap_or_default() {
        art_texts(c, open, out);
    }
}

/// The text objects in the art of the opacity masks of the objects `masked` (each with whether
/// the object is open: when it isn't, none of its mask's text is).
fn mask_texts<'a>(d: &'a Document, masked: &[(NodeId, bool)]) -> Vec<ArtText<'a>> {
    let mut out = vec![];
    for (id, open) in masked {
        if let Some(m) = d.node(*id).and_then(|n| n.extras().mask.as_deref()) {
            art_texts(&m.art, *open, &mut out);
        }
    }
    out
}

/// The text objects in the art of `d`'s symbols and patterns (with `only`, of those it names, a
/// pattern's art read once however many objects it paints), opacity masks in that art included.
/// The symbol and the pattern being edited are left out: their art is on the editing layer.
fn resource_texts<'a>(d: &'a Document, only: Option<&Resources>) -> Vec<ArtText<'a>> {
    let mut out = vec![];
    for s in d.symbols.iter().filter(|s| !being_edited(d, &s.name) && only.is_none_or(|o| o.symbols.contains(&s.name))) {
        art_texts(&s.art, true, &mut out);
    }
    for p in d.patterns.iter().filter(|p| !pattern_being_edited(d, &p.name) && only.is_none_or(|o| o.patterns.contains(&p.name))) {
        for art in &p.art {
            art_texts(art, true, &mut out);
        }
    }
    out
}

/// The text objects in the art of `d`'s symbols (with `only`, of those it names), as
/// [`resource_texts`] finds them, each with whether it is open.
#[cfg(test)]
pub(super) fn symbol_texts<'a>(d: &'a Document, only: Option<&BTreeSet<String>>) -> Vec<(&'a TextObject, bool)> {
    let mut out = vec![];
    for s in d.symbols.iter().filter(|s| !being_edited(d, &s.name) && only.is_none_or(|o| o.contains(&s.name))) {
        art_texts(&s.art, true, &mut out);
    }
    out.into_iter().map(|(_, t, open)| (t, open)).collect()
}

/// Whether `n` or a descendant (the art of their opacity masks included) holds a text object for
/// which `wants(text, open)` holds, open as [`ArtText`] says.
fn wanted(n: &Node, open: bool, wants: &impl Fn(&TextObject, bool) -> bool) -> bool {
    let open = open && n.visible && !n.locked;
    matches!(&n.kind, NodeKind::Text(t) if wants(t, open))
        || n.extras().mask.as_deref().is_some_and(|m| wanted(&m.art, open, wants))
        || n.children().is_some_and(|ch| ch.iter().any(|c| wanted(c, open, wants)))
}

/// Calls `f` on each text object of `n` and its descendants (the art of their opacity masks
/// included) for which `wants(text, open)` holds; only the nodes on the way to such text are
/// copied.
fn edit_art(n: &mut Node, open: bool, wants: &impl Fn(&TextObject, bool) -> bool, f: &mut impl FnMut(&mut TextObject)) {
    let open = open && n.visible && !n.locked;
    if let NodeKind::Text(t) = &mut n.kind
        && wants(t, open)
    {
        f(t);
    }
    if let Some(m) = n.extras_if_any().and_then(|e| e.mask.as_mut())
        && wanted(&m.art, open, wants)
    {
        edit_art(Arc::make_mut(&mut m.art), open, wants, f);
    }
    for c in n.children_mut().into_iter().flatten() {
        if wanted(c, open, wants) {
            edit_art(Arc::make_mut(c), open, wants, f);
        }
    }
}

/// Calls `f` on each text object in the opacity masks of the objects `masked` (as [`mask_texts`]
/// finds them) for which `wants(text, open)` holds. Masks without such text are left as they are.
fn edit_mask_texts(d: &mut Document, masked: &[(NodeId, bool)], wants: &impl Fn(&TextObject, bool) -> bool, f: &mut impl FnMut(&mut TextObject)) {
    for (id, open) in masked {
        if d.node(*id).and_then(|n| n.extras().mask.as_deref()).is_some_and(|m| wanted(&m.art, *open, wants))
            && let Some(m) = d.node_mut(*id).and_then(|n| n.extras_if_any()).and_then(|e| e.mask.as_mut())
        {
            edit_art(Arc::make_mut(&mut m.art), *open, wants, f);
        }
    }
}

/// Calls `f` on each text object in the art of `d`'s symbols and patterns (as [`resource_texts`]
/// finds them) for which `wants(text, open)` holds. Art without such text is left as it is.
fn edit_resource_texts(d: &mut Document, only: Option<&Resources>, wants: &impl Fn(&TextObject, bool) -> bool, f: &mut impl FnMut(&mut TextObject)) {
    let symbol = d.symbol_edit.as_ref().map(|e| e.symbol.clone());
    let pattern = d.pattern_edit.as_ref().map(|e| e.pattern.clone());
    for s in &mut d.symbols {
        if symbol.as_ref() != Some(&s.name) && only.is_none_or(|o| o.symbols.contains(&s.name)) && wanted(&s.art, true, wants) {
            edit_art(Arc::make_mut(&mut s.art), true, wants, f);
        }
    }
    for p in &mut d.patterns {
        if pattern.as_ref() != Some(&p.name) && only.is_none_or(|o| o.patterns.contains(&p.name)) {
            for art in &mut p.art {
                if wanted(art, true, wants) {
                    edit_art(Arc::make_mut(art), true, wants, f);
                }
            }
        }
    }
}

/// Every text object of `d` outside the objects of its layers: in the opacity masks of the
/// objects on its layers, and in the art of its symbols and patterns (as [`mask_texts`] and
/// [`resource_texts`] find them, each mask's text open).
pub(super) fn art_texts_of(d: &Document) -> Vec<ArtText<'_>> {
    let masked = masked_objects(d);
    let mut out = mask_texts(d, &masked);
    out.extend(resource_texts(d, None));
    out
}

/// Calls `f` on each text object of [`art_texts_of`] for which `wants(text)` holds.
pub(super) fn edit_art_texts_of(d: &mut Document, wants: &impl Fn(&TextObject) -> bool, f: &mut impl FnMut(&mut TextObject)) {
    let masked = masked_objects(d);
    edit_mask_texts(d, &masked, &|t, _| wants(t), f);
    edit_resource_texts(d, None, &|t, _| wants(t), f);
}

/// The objects on the layers of `d` that have an opacity mask (not the object whose mask is being
/// edited), each as open.
fn masked_objects(d: &Document) -> Vec<(NodeId, bool)> {
    let editing = d.mask_edit.map(|m| m.object);
    let mut out = vec![];
    d.walk(|n| {
        if n.extras().mask.is_some() && Some(n.id) != editing {
            out.push((n.id, true));
        }
    });
    out
}

/// A font as type names it: family, style and, when it names one, the installed version.
pub(super) type UsedFont = (String, String, Option<String>);

/// How a font is named in reports: family and style, then the version the type names, if any.
pub(super) fn font_label((family, style, version): &UsedFont) -> String {
    match version {
        Some(v) => format!("{family} {style} ({v})"),
        None => format!("{family} {style}"),
    }
}

/// The fonts (family, style, version) run `r` is drawn in: its own, or, set in a composite font,
/// the fonts of the parts its characters fall in ([`vectorcraft_text::FontDb::composite_fonts_for`]).
pub(super) fn run_fonts(r: &TextRun) -> Vec<UsedFont> {
    let parts = if r.inline.is_some() { None } else { vectorcraft_text::FontDb::global().composite_fonts_for(&r.style.font_family, &r.text) };
    match parts {
        Some(parts) => parts.into_iter().map(|(family, style)| (family, style, None)).collect(),
        None => vec![font_of(&r.style)],
    }
}

/// The fonts (family, style, version) the type in the layers, symbols and patterns of `d` is drawn
/// in, the type in opacity masks included, a composite font's parts in place of its name
/// ([`run_fonts`]).
pub(super) fn used_fonts(d: &Document) -> BTreeSet<UsedFont> {
    art_fonts(d, &[])
}

/// The fonts (family, style, version) of the type in the layers, symbols and patterns of `d` and
/// in `art` (art read from a file, its resources in `d`), the type in opacity masks included. The
/// pattern being edited is read from the editing layer only.
pub(super) fn art_fonts(d: &Document, art: &[Node]) -> BTreeSet<UsedFont> {
    fonts_of(d, art, false)
}

/// [`art_fonts`]; `drawn`: only those the type is drawn in, not the fonts of runs drawn in a font
/// their file carried ([`in_file_fonts`]).
fn fonts_of(d: &Document, art: &[Node], drawn: bool) -> BTreeSet<UsedFont> {
    let mut fonts = BTreeSet::new();
    let mut add = |n: &Node| {
        if let NodeKind::Text(t) = &n.kind {
            let file = if drawn { in_file_fonts(t) } else { vec![] };
            fonts.extend(t.runs.iter().filter(|r| !file.contains(&(r.style.font_family.as_str(), r.style.font_style.as_str()))).flat_map(run_fonts));
        }
    };
    let patterns = d.patterns.iter().filter(|p| !pattern_being_edited(d, &p.name)).flat_map(|p| p.art.iter().map(|a| &**a));
    for n in d.layers.iter().map(|l| &**l).chain(d.symbols.iter().map(|s| &*s.art)).chain(patterns).chain(art) {
        vectorcraft_doc::swatches::walk_with_masks(n, &mut add);
    }
    fonts
}

/// The type of `d` that prints on pages showing `areas` (document space): the fonts (family, style,
/// version) it is set in, and the ids of the area type and type on a path among the objects of the
/// document whose text doesn't fit (not those in the art of symbols, opacity masks, patterns,
/// brushes or placed documents).
/// The type that prints is visible type on `layers` (the layers that print) but not on a template
/// layer (of area type and type on a path that don't fit, the runs that their layout draws),
/// where what it paints ([`vectorcraft_render::painted_bounds`], its effects applied) meets an area
/// inside the clipping paths around it, the type in the opacity masks and patterns of the objects
/// that print and in the pieces their brushes draw, and the type of the symbols that their
/// instances and inline graphics show.
/// The objects of a blend, envelope, repeat or compound path, or of a layer or group with effects,
/// fills or strokes of its own, are taken with it when what it paints meets an area, and so is the
/// art of a placed document (`d` as [`Document::with_placed_art`] gives it, for that art's
/// resources).
pub(super) fn printed_type(d: &Document, layers: &[Arc<Node>], areas: &[Rect]) -> (BTreeSet<UsedFont>, BTreeSet<NodeId>) {
    let mut walk = Printed::new(d);
    for l in layers {
        walk.node(l, Some(areas));
    }
    (walk.fonts, walk.overflow)
}

/// The warning of an export that draws `layers` of `d` over `areas` (document space; `None`: the
/// whole of them) about the area type and type on a path that it draws and whose text doesn't fit,
/// found as [`printed_type`] finds them for Print: visible objects of the document that aren't on
/// a template layer.
pub(super) fn export_overflow_warning(d: &Document, layers: &[Arc<Node>], areas: Option<&[Rect]>) -> Option<String> {
    let mut walk = Printed::new(d);
    for l in layers {
        walk.node(l, areas);
    }
    let overflow: Vec<NodeId> = walk.overflow.into_iter().collect();
    super::typecmd::export_overflow_warning(&overflow)
}

/// The objects behind production findings. Resource art points to its first visible owner on
/// the canvas, so a finding can be located without selecting an id outside the layer tree.
#[derive(Default)]
pub(super) struct PreflightType {
    pub fonts: BTreeMap<UsedFont, BTreeSet<NodeId>>,
    pub overflow: BTreeSet<NodeId>,
    pub images: BTreeMap<NodeId, NodeId>,
}

pub(super) fn preflight_type(d: &Document, layers: &[Arc<Node>], areas: &[Rect]) -> PreflightType {
    let mut walk = Printed::new(d);
    walk.preflight = Some(PreflightType::default());
    for l in layers {
        walk.node(l, Some(areas));
    }
    walk.preflight.unwrap_or_default()
}

/// The walk of [`printed_type`].
struct Printed<'a> {
    d: &'a Document,
    /// `d`'s symbols, found by name. Each object is measured in boxes of its own made from these
    /// ([`vectorcraft_doc::SymbolBoxes::unmeasured`]).
    boxes: vectorcraft_doc::SymbolBoxes<'a>,
    /// Whether the walk is among the objects of the document, not in art drawn for one.
    own: bool,
    fonts: BTreeSet<UsedFont>,
    /// The objects of the document whose text doesn't fit.
    overflow: BTreeSet<NodeId>,
    /// The symbols and patterns whose art was walked.
    symbols: BTreeSet<String>,
    patterns: BTreeSet<String>,
    preflight: Option<PreflightType>,
    owner: Option<NodeId>,
}

impl<'a> Printed<'a> {
    /// A walk of `d` among its own objects, nothing found yet.
    fn new(d: &'a Document) -> Self {
        let boxes = d.symbol_boxes();
        Self {
            d,
            boxes,
            own: true,
            fonts: BTreeSet::new(),
            overflow: BTreeSet::new(),
            symbols: BTreeSet::new(),
            patterns: BTreeSet::new(),
            preflight: None,
            owner: None,
        }
    }

    /// Adds the fonts of `n` and its descendants that print, and the ids of those that don't fit
    /// while [`Printed::own`] is set: those whose bounds meet one of `areas`, or with `None` (in the
    /// art of a symbol, opacity mask, pattern or placed document, in brush pieces, or in a live
    /// object) all of them but those outside the clipping path of a clip group.
    fn node(&mut self, n: &Node, areas: Option<&[Rect]>) {
        let previous = self.owner;
        if self.own {
            self.owner = Some(n.id);
        }
        self.node_contents(n, areas);
        self.owner = previous;
    }

    fn node_contents(&mut self, n: &Node, areas: Option<&[Rect]>) {
        if !n.visible || matches!(n.kind, NodeKind::Layer { template: true, .. }) {
            return;
        }
        // A layer or group with effects, fills or strokes of its own prints where they paint (moved,
        // shadowed…), drawn from its members' shapes.
        let moved = vectorcraft_render::effects::has_container_appearance(n);
        let open = !moved && matches!(n.kind, NodeKind::Layer { clip: false, .. } | NodeKind::Group { clip: false, .. });
        if let Some(a) = areas
            && !open
            && !self.meets(n, a)
        {
            // An entirely overset frame paints nothing, but is still a delivery problem. Keep
            // the export walk unchanged; only preflight checks the frame itself in this case.
            if let (Some(p), Some(owner), NodeKind::Text(t)) = (&mut self.preflight, self.owner, &n.kind)
                && n.geometric_bounds().is_some_and(|b| a.iter().any(|r| r.intersect(b).area() > 0.0 || r.contains_rect(b)))
                && vectorcraft_text::layout(vectorcraft_text::FontDb::global(), t).overflow
            {
                p.overflow.insert(owner);
            }
            return;
        }
        // The art that its opacity mask, pattern paints and brushed strokes draw.
        let mask = n.extras().mask.as_deref().filter(|m| !m.disabled);
        let (runs, overflows) = match &n.kind {
            NodeKind::Text(t) => drawn_runs(t),
            _ => (vec![], false),
        };
        let items: Vec<&AppearanceItem> = n.appearance.items.iter().filter(|i| paints(i)).collect();
        let ruby = match &n.kind {
            NodeKind::Text(t) => ruby_runs(t),
            _ => HashSet::new(),
        };
        let run_patterns = runs.iter().flat_map(|r| match &n.kind {
            NodeKind::Text(t) => Some(drawn_run_paints(t, &ruby, r)),
            _ => None,
        });
        let patterns: Vec<&str> = items.iter().map(|i| i.paint()).chain(run_patterns.flatten()).filter_map(pattern_name).collect();
        let brushed = vectorcraft_brush::has_brush(n);
        if (mask.is_some() || !patterns.is_empty() || brushed) && areas.is_none_or(|a| !open || self.meets(n, a)) {
            if let Some(m) = mask {
                self.art(&m.art);
            }
            let d = self.d;
            for name in patterns {
                if self.patterns.insert(name.to_string())
                    && let Some(p) = d.pattern(name)
                {
                    for art in &p.art {
                        self.art(art);
                    }
                }
            }
            // The pieces its brushes draw along the path (art and pattern brushes leave type out).
            if brushed {
                for piece in vectorcraft_brush::node_pieces(d, n).unwrap_or_default() {
                    self.art(&piece);
                }
            }
        }
        match &n.kind {
            NodeKind::Text(t) => {
                if overflows && self.own {
                    self.overflow.insert(n.id);
                }
                if overflows && let (Some(p), Some(owner)) = (&mut self.preflight, self.owner) {
                    p.overflow.insert(owner);
                }
                let file = in_file_fonts(t);
                for r in runs {
                    // Drawn in a font its file carried: printed as the file drew it.
                    if !file.contains(&(r.style.font_family.as_str(), r.style.font_style.as_str())) {
                        let fonts = run_fonts(r);
                        if let (Some(p), Some(owner)) = (&mut self.preflight, self.owner) {
                            for font in &fonts {
                                p.fonts.entry(font.clone()).or_default().insert(owner);
                            }
                        }
                        self.fonts.extend(fonts);
                    }
                    // Inline graphics draw their symbols' art.
                    if let Some(art) = r.inline.as_ref().filter(|_| draws_inline(r)) {
                        self.symbol(&art.symbol);
                    }
                }
            }
            NodeKind::Image(_) => {
                if let (Some(p), Some(owner)) = (&mut self.preflight, self.owner) {
                    p.images.entry(n.id).or_insert(owner);
                }
            }
            NodeKind::SymbolInstance { symbol, .. } => self.symbol(symbol),
            NodeKind::PlacedDocument(p) => {
                if let (Some(report), Some(owner)) = (&mut self.preflight, self.owner) {
                    report.images.entry(n.id).or_insert(owner);
                }
                for art in p.art(n) {
                    self.art(&art);
                }
            }
            NodeKind::Layer { children, clip, .. } | NodeKind::Group { children, clip } if !moved => {
                // Each object prints where it lies, inside the clipping path of a clip group.
                let clipped = match (clip, areas) {
                    (false, _) => None,
                    (true, Some(a)) => Some(self.clip(n, a)),
                    (true, None) => vectorcraft_render::painted_bounds_with(&self.boxes.unmeasured(), n).map(|c| vec![c]),
                };
                for c in children {
                    self.node(c, clipped.as_deref().or(areas));
                }
            }
            _ => {
                for c in n.children().map(Vec::as_slice).unwrap_or_default() {
                    self.node(c, None);
                }
            }
        }
    }

    /// Adds the fonts of symbol `name`'s art, the first time it is shown.
    fn symbol(&mut self, name: &str) {
        if self.symbols.insert(name.to_string())
            && let Some(s) = self.boxes.symbol(name)
        {
            self.art(&s.art);
        }
    }

    /// Adds the fonts of `art`, drawn for an object of the document but not one of its objects (the
    /// art of a symbol, opacity mask, pattern or placed document, or a brush piece), with
    /// [`Printed::node`]'s `None`.
    fn art(&mut self, art: &Node) {
        let own = std::mem::replace(&mut self.own, false);
        self.node(art, None);
        self.own = own;
    }

    /// Whether what `n` paints, its effects applied, meets one of `areas`.
    fn meets(&self, n: &Node, areas: &[Rect]) -> bool {
        vectorcraft_render::painted_bounds_with(&self.boxes.unmeasured(), n)
            .is_some_and(|b| areas.iter().any(|r| b.intersect(*r).area() > 0.0 || r.contains_rect(b)))
    }

    /// The parts of `areas` inside the bounds of clip group `n` (its clipping path's).
    fn clip(&self, n: &Node, areas: &[Rect]) -> Vec<Rect> {
        let Some(c) = vectorcraft_render::painted_bounds_with(&self.boxes.unmeasured(), n) else { return areas.to_vec() };
        areas.iter().filter(|r| c.intersect(**r).area() > 0.0 || r.contains_rect(c)).map(|r| r.intersect(c)).collect()
    }
}

/// The runs of `t` that print, and whether its text doesn't fit: all of them, or of area type and
/// type on a path that don't fit, the runs that their layout draws glyphs or inline graphics of.
fn drawn_runs(t: &vectorcraft_doc::TextObject) -> (Vec<&TextRun>, bool) {
    let drawn: Option<BTreeSet<usize>> = (!matches!(t.kind, TextKind::Point))
        .then(|| vectorcraft_text::layout(vectorcraft_text::FontDb::global(), t))
        .filter(|lay| lay.overflow)
        .map(|lay| lay.glyphs.iter().map(|g| g.run).chain(lay.inlines.iter().map(|i| i.run)).collect());
    let runs = t.runs.iter().enumerate().filter(|(i, _)| drawn.as_ref().is_none_or(|d| d.contains(i))).map(|(_, r)| r).collect();
    (runs, drawn.is_some())
}

/// What an export that draws type (as outlines, embedded fonts or pixels) says when `d` uses font
/// families that aren't available (their type is drawn in the fallback font, not the font it
/// names) or styles that its family doesn't have (the closest style is drawn). Type drawn in a
/// font its file carried isn't substituted.
pub(super) fn substitution_warning(d: &Document) -> Option<String> {
    substitution_warning_of(fonts_of(d, &[], true))
}

/// The families and styles of the runs of `t` drawn in a font its file carried
/// ([`vectorcraft_text::FontDb::file_faces`]): drawn as the file drew them, not in a substitute,
/// though the font they name isn't available.
fn in_file_fonts(t: &vectorcraft_doc::TextObject) -> Vec<(&str, &str)> {
    let faces = vectorcraft_text::FontDb::global().file_faces(t);
    t.runs.iter().zip(faces).filter(|(_, f)| f.is_some()).map(|(r, _)| (r.style.font_family.as_str(), r.style.font_style.as_str())).collect()
}

/// [`substitution_warning`] for type set in `fonts`.
pub(super) fn substitution_warning_of(fonts: BTreeSet<UsedFont>) -> Option<String> {
    substitutions(fonts, ("were written", "was drawn"))
}

/// The font (family, style, version) of character style `st`.
pub(super) fn font_of(st: &vectorcraft_doc::CharStyle) -> UsedFont {
    (st.font_family.clone(), st.font_style.clone(), st.font_version.clone())
}

/// What `text.create`, `text.setStyle`, `text.setRangeStyle` and `text.replaceFont` say when the
/// fonts they set type in (`fonts`) don't draw it: the family isn't available (the fallback font
/// is drawn) or doesn't have that style (its closest style is drawn). `None` when all draw it.
pub(super) fn set_font_warning(fonts: BTreeSet<UsedFont>) -> Option<String> {
    substitutions(fonts, ("are drawn", "is drawn"))
}

/// The warning for type set in `fonts`, with the verbs `written` and `drawn` (an export's are
/// `were written` and `was drawn`).
fn substitutions(fonts: BTreeSet<UsedFont>, (written, drawn): (&str, &str)) -> Option<String> {
    let db = vectorcraft_text::FontDb::global();
    let mut missing: Vec<String> = Vec::new();
    let mut styles: BTreeSet<String> = BTreeSet::new();
    for (family, style, _) in fonts {
        match db.resolve(&family, &style) {
            None | Some((_, vectorcraft_text::FontMatch::Missing)) => missing.push(family),
            Some((face, vectorcraft_text::FontMatch::Style)) => {
                styles.insert(format!("{family} {style} {drawn} in {} {}", face.family, face.style));
            }
            Some(_) => {}
        }
    }
    // Sorted by family: its styles and versions are neighbours.
    missing.dedup();
    let mut parts = Vec::new();
    if !missing.is_empty() {
        parts.push(format!(
            "fonts that aren't available {written} in the fallback font, {}: {} (install them, or replace them with Find Font)",
            vectorcraft_text::FALLBACK_FAMILY,
            missing.join(", ")
        ));
    }
    if !styles.is_empty() {
        parts.push(format!(
            "font styles that aren't available {written} in the closest style: {} (pick a style the family has)",
            styles.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

fn text(d: &Document, id: NodeId) -> Option<&vectorcraft_doc::TextObject> {
    match d.node(id).map(|n| &n.kind) {
        Some(NodeKind::Text(t)) => Some(t),
        _ => None,
    }
}

fn fonts(s: &mut Session, p: &Value) -> Result<Value> {
    if bool_or(p, "selectionOnly", false) {
        let selected = s.doc()?.selection.objects.clone();
        font_inventory(s, Some(&selected))
    } else {
        font_inventory(s, None)
    }
}

impl Session {
    /// List the fonts in the document, or in the given objects and their symbols.
    pub fn font_inventory(&self, selected: Option<&[NodeId]>) -> Result<Value> {
        font_inventory(self, selected)
    }

    /// List text currently unavailable to a Replace Font request in its original selection.
    pub fn skipped_font_ids(&self, params: &Value, selected: Option<&[NodeId]>) -> Result<Vec<NodeId>> {
        let (family, style) = font_param(params, "from", "text.replaceFont")?;
        let selection_only = bool_or(params, "selectionOnly", false);
        let in_scope = ReplaceScope::read(self, selection_only, selected)?;
        let uses = |t: &TextObject| {
            t.runs.iter().any(|r| {
                r.style.font_family.eq_ignore_ascii_case(&family) && style.as_ref().is_none_or(|name| r.style.font_style.eq_ignore_ascii_case(name))
            })
        };
        Ok(in_scope.skipped(&self.doc()?.doc, &uses))
    }
}

/// What Replace Font looks at: the text objects in scope that the Selection tool can reach and
/// those it can't, the objects with an opacity mask (each with whether it can reach them), and the
/// symbols and patterns whose art is in scope (`None`: all of the document's) with those shown
/// only by hidden or locked objects of the selection.
struct ReplaceScope {
    ids: Vec<NodeId>,
    other: Vec<NodeId>,
    masked: Vec<(NodeId, bool)>,
    resources: Option<Resources>,
    closed: Resources,
}

impl ReplaceScope {
    fn read(s: &Session, selection_only: bool, selected: Option<&[NodeId]>) -> Result<Self> {
        // With selectionOnly: the symbols and patterns the selection shows; those shown only by
        // hidden or locked objects keep their type, counted in `skipped`.
        let (resources, closed) = if selection_only {
            let (all, open) = selected_art(s, selected)?;
            let closed = all.difference(&open);
            (Some(open), closed)
        } else {
            (None, Resources::default())
        };
        let d = &s.doc()?.doc;
        let editable = d.editable();
        let (texts, masked) = scope(s, selection_only, selected)?;
        let (ids, other): (Vec<NodeId>, Vec<NodeId>) = texts.into_iter().partition(|id| editable(*id));
        let masked = masked.into_iter().map(|id| (id, editable(id))).collect();
        Ok(Self { ids, other, masked, resources, closed })
    }

    /// The text objects in the art of opacity masks, symbols and patterns in scope.
    fn art<'a>(&self, d: &'a Document) -> Vec<ArtText<'a>> {
        let mut texts = mask_texts(d, &self.masked);
        texts.extend(resource_texts(d, self.resources.as_ref()));
        texts
    }

    /// The text objects in scope set in a font `uses` matches that Replace Font leaves as they are:
    /// those the Selection tool can't reach, hidden or locked text in art, and the text of the
    /// symbols and patterns shown only by hidden or locked objects of the selection.
    fn skipped(&self, d: &Document, uses: &impl Fn(&TextObject) -> bool) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = self.other.iter().copied().filter(|id| text(d, *id).is_some_and(uses)).collect();
        ids.extend(self.art(d).into_iter().filter(|(_, t, open)| !open && uses(t)).map(|(id, ..)| id));
        if !self.closed.symbols.is_empty() || !self.closed.patterns.is_empty() {
            ids.extend(resource_texts(d, Some(&self.closed)).into_iter().filter(|(_, t, _)| uses(t)).map(|(id, ..)| id));
        }
        ids
    }
}

fn font_inventory(s: &Session, selected: Option<&[NodeId]>) -> Result<Value> {
    let (ids, masked) = scope(s, selected.is_some(), selected)?;
    let d = &s.doc()?.doc;
    let db = vectorcraft_text::FontDb::global();
    // The type in the art of the opacity masks of the objects in scope, and of the symbols and
    // patterns in scope: all of them, or those the selection shows.
    let resources = if selected.is_some() { Some(selected_art(s, selected)?.0) } else { None };
    let mut texts: Vec<&TextObject> = ids.iter().filter_map(|id| text(d, *id)).collect();
    let masked: Vec<(NodeId, bool)> = masked.into_iter().map(|id| (id, true)).collect();
    texts.extend(mask_texts(d, &masked).into_iter().map(|(_, t, _)| t));
    texts.extend(resource_texts(d, resources.as_ref()).into_iter().map(|(_, t, _)| t));
    // Each font's runs, objects and the text of its runs.
    let mut found: BTreeMap<UsedFont, (usize, usize, Vec<&str>)> = BTreeMap::new();
    for t in texts {
        let mut seen = BTreeSet::new();
        for r in &t.runs {
            let font = (r.style.font_family.clone(), r.style.font_style.clone(), r.style.font_version.clone());
            let e = found.entry(font.clone()).or_default();
            e.0 += 1;
            e.2.push(&r.text);
            if seen.insert(font) {
                e.1 += 1;
            }
        }
    }
    let list: Vec<Value> = found
        .into_iter()
        .map(|((family, style, version), (runs, objects, texts))| {
            // The face the type is set in: the version it names when that one is installed.
            let mut resolved = db.resolve(&family, &style).map(|(f, m)| (db.face_version(&family, &style, version.as_deref()).unwrap_or(f), m));
            let (status, lacking) = match db.composite_coverage(&family, &texts) {
                // A composite font: each character is drawn by the font of the part it falls in, and
                // the row names the face of the first part that isn't there as named.
                Some(c) => {
                    if c.status != vectorcraft_text::FontMatch::Exact {
                        resolved = c.face.map(|f| (f, c.status));
                    }
                    (c.status, c.lacking)
                }
                None => {
                    let status = resolved.as_ref().map(|(_, m)| *m).unwrap_or(vectorcraft_text::FontMatch::Missing);
                    let mut lacking: Vec<char> = texts.concat().chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
                    lacking.sort_unstable();
                    lacking.dedup();
                    lacking.retain(|c| !resolved.as_ref().is_some_and(|(f, _)| f.covers(*c)));
                    (status, lacking)
                }
            };
            let mut row = json!({
                "family": family, "style": style, "runs": runs, "objects": objects,
                "missing": status == vectorcraft_text::FontMatch::Missing,
                "status": status.as_str(),
                "resolved": resolved.as_ref().map(|(f, _)| json!({ "family": f.family, "style": f.style })),
                "missingGlyphs": lacking.len(),
            });
            if let Some(v) = version {
                row["version"] = json!(v);
            }
            if let Some(a) = super::fontfiles::activation(&family, &style) {
                row["activation"] = json!(a);
            }
            row
        })
        .collect();
    Ok(json!(list))
}

fn font_param(p: &Value, k: &str, c: &str) -> Result<(String, Option<String>)> {
    let v = p.get(k).ok_or_else(|| bad(c, format!("missing `{k}`")))?;
    let family =
        v.get("family").and_then(Value::as_str).filter(|f| !f.trim().is_empty()).ok_or_else(|| bad(c, format!("`{k}.family` is required")))?;
    Ok((family.to_string(), v.get("style").and_then(Value::as_str).map(str::to_string)))
}

/// `text.replaceFont`: the type in one family and style (in the selection, or the whole document)
/// set in another, which is available, installed or a font source.
fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "text.replaceFont";
    let (ff, fs) = font_param(p, "from", C)?;
    let (tf, mut ts) = font_param(p, "to", C)?;
    let db = vectorcraft_text::FontDb::global();
    // Any name of the family (ヒラギノ角ゴシック) is stored as its own name (Hiragino Sans), and a
    // composite font as its own name.
    let composite = db.composite_font(&tf).is_some();
    let tf = match db.stored_family(&tf, ts.as_deref().unwrap_or("Regular")) {
        Some(f) => f,
        // A family of a host's font index, as the index names it: the type takes it now and draws
        // in it once its face arrives (RFC-0034 section 5.1).
        None => match db.source_family(&tf) {
            Some(f) => f,
            None => return Err(bad(C, format!("font family `{tf}` is not available"))),
        },
    };
    // A style given, of a family only a host's index supplies, must be one the family lists, by
    // any name its face is found by (`700`, `Semi Bold`), whether or not a face of it has loaded; it
    // is stored as the family lists it. An installed or bundled family's is kept as given, as
    // before, whether or not an index lists the family too.
    if !composite
        && db.is_source(&tf)
        && !db.has_own_face(&tf)
        && let Some(style) = ts.clone()
    {
        match db.listed_style(&tf, &style, vectorcraft_text::Fit::Exact) {
            Some(listed) => ts = Some(listed.style),
            None => return Err(bad(C, format!("no style `{tf} {style}`"))),
        }
    }
    let matches = |st: &vectorcraft_doc::CharStyle| {
        st.font_family.eq_ignore_ascii_case(&ff) && fs.as_ref().is_none_or(|x| st.font_style.eq_ignore_ascii_case(x))
    };
    // The style a matching run is set in after the change, or `None` when the run doesn't match or
    // is already set in that family and style with no version or Variable Font settings.
    let new_style = |st: &vectorcraft_doc::CharStyle| {
        if !matches(st) {
            return None;
        }
        // An explicit style, else the closest the new family has to the old one (a composite font's
        // parts name their own styles: the run keeps its style).
        // The closest is among the styles the family lists, its installed ones and its index's,
        // whatever of it has loaded (`fit_font_style`'s rule).
        let closest = || {
            if composite {
                return None;
            }
            db.listed_style(&tf, &st.font_style, vectorcraft_text::Fit::Closest).map(|l| l.style)
        };
        let style = ts.clone().or_else(closest).unwrap_or_else(|| st.font_style.clone());
        (st.font_family != tf || st.font_style != style || st.font_version.is_some() || !st.font_axes.is_empty()).then_some(style)
    };
    // Only text the Selection tool can reach changes: not hidden or locked, in a hidden or locked
    // group or layer, or on a locked artboard. The text left in the font is counted. The type in
    // the opacity masks of the objects in scope, and in the art of the symbols and patterns in
    // scope (all of them, or those the selection shows), changes too, unless it, a group around it
    // in the art or the object whose mask holds it is hidden or locked.
    let selection_only = bool_or(p, "selectionOnly", false);
    let uses = |t: &TextObject| t.runs.iter().any(|r| matches(&r.style));
    // Whether a run of `t` changes.
    let changes = |t: &TextObject| t.runs.iter().any(|r| new_style(&r.style).is_some());
    let in_scope = ReplaceScope::read(s, selection_only, None)?;
    let (ids, skipped, in_art) = {
        let d = &s.doc()?.doc;
        let skipped = in_scope.skipped(d, &uses).len();
        // The text that changes: when none does, the document and its undo history stay as they are.
        let ids: Vec<NodeId> = in_scope.ids.iter().copied().filter(|id| text(d, *id).is_some_and(changes)).collect();
        let in_art = in_scope.art(d).iter().any(|(_, t, open)| *open && changes(t));
        (ids, skipped, in_art)
    };
    // The fonts the replaced runs are set in, for the warning.
    let mut set = BTreeSet::new();
    let n = if ids.is_empty() && !in_art {
        0
    } else {
        s.edit("Replace Font", |d, _| {
            let mut n = 0;
            let mut replace_in = |t: &mut TextObject| {
                let mut changed = false;
                for r in &mut t.runs {
                    if let Some(style) = new_style(&r.style) {
                        r.style.font_family = tf.clone();
                        r.style.font_style = style;
                        // Another font: none of the old one's versions or Variable Font settings.
                        r.style.font_version = None;
                        r.style.font_axes.clear();
                        set.extend(run_fonts(r));
                        changed = true;
                        n += 1;
                    }
                }
                if changed {
                    vectorcraft_text::edit::normalize(&mut t.runs);
                    refresh_bounds(t);
                }
            };
            for id in &ids {
                if let Some(NodeKind::Text(t)) = d.node_mut(*id).map(|n| &mut n.kind) {
                    replace_in(t);
                }
            }
            let wants = |t: &TextObject, open: bool| open && changes(t);
            edit_mask_texts(d, &in_scope.masked, &wants, &mut replace_in);
            edit_resource_texts(d, in_scope.resources.as_ref(), &wants, &mut replace_in);
            Ok(n)
        })?
    };
    let mut out = json!({ "runs": n });
    let mut warnings = Vec::new();
    if skipped > 0 {
        out["skipped"] = json!(skipped);
        warnings.push(REPLACE_SKIPPED.to_string());
    }
    warnings.extend(set_font_warning(set));
    if !warnings.is_empty() {
        out["warning"] = json!(warnings.join("; "));
    }
    Ok(out)
}

/// Whether `n` or a descendant that is not hidden or locked, nor in a hidden or locked group,
/// shows type in a font `uses` matches: text set in it, an instance of a symbol in `found`, an
/// inline graphic of a symbol in `found`, a paint naming a pattern in `found`, or such type in the
/// art of its opacity mask.
fn reaches(n: &Node, uses: &impl Fn(&TextObject) -> bool, found: &Resources) -> bool {
    n.visible
        && !n.locked
        && (matches!(&n.kind, NodeKind::Text(t) if uses(t))
            || matches!(&n.kind, NodeKind::SymbolInstance { symbol, .. } if found.symbols.contains(symbol))
            || inline_symbols(n).into_iter().any(|sym| found.symbols.contains(sym))
            || paint_patterns(n).into_iter().any(|p| found.patterns.contains(p))
            || n.extras().mask.as_deref().is_some_and(|m| reaches(&m.art, uses, found))
            || n.children().is_some_and(|ch| ch.iter().any(|c| reaches(c, uses, found))))
}

/// What Replace Font says when it left text in the font that it can't reach.
const REPLACE_SKIPPED: &str = "some text is hidden or locked, so its font wasn't replaced";

fn select_font(s: &mut Session, p: &Value) -> Result<Value> {
    let family = str_param(p, "family").ok_or_else(|| bad("select.font", "missing `family`"))?.to_string();
    let style = str_param(p, "style").map(str::to_string);
    let (ids, masked) = scope(s, false, None)?;
    let d = &s.doc()?.doc;
    let within = FontScope::read(d, p)?;
    // Only text the Selection tool can reach: not hidden or locked, in a hidden or locked group
    // or layer, or on a locked artboard.
    let editable = d.editable();
    let uses = |t: &TextObject| {
        t.runs
            .iter()
            .any(|r| r.style.font_family.eq_ignore_ascii_case(&family) && style.as_ref().is_none_or(|x| r.style.font_style.eq_ignore_ascii_case(x)))
    };
    let mut hits: Vec<NodeId> = ids.into_iter().filter(|id| editable(*id) && text(d, *id).is_some_and(uses)).collect();
    // The symbols and patterns whose art uses the font in type that is not hidden or locked, nor in
    // a hidden or locked group of the art, also through the instances, patterns and opacity masks
    // it holds. The pattern being edited is left out: its art is on the editing layer.
    let mut found = Resources::default();
    loop {
        let symbols: Vec<String> = d
            .symbols
            .iter()
            .filter(|sym| !found.symbols.contains(&sym.name) && reaches(&sym.art, &uses, &found))
            .map(|sym| sym.name.clone())
            .collect();
        let patterns: Vec<String> = d
            .patterns
            .iter()
            .filter(|p| !pattern_being_edited(d, &p.name) && !found.patterns.contains(&p.name) && p.art.iter().any(|a| reaches(a, &uses, &found)))
            .map(|p| p.name.clone())
            .collect();
        if symbols.is_empty() && patterns.is_empty() {
            break;
        }
        found.symbols.extend(symbols);
        found.patterns.extend(patterns);
    }
    // The objects the Selection tool can reach that show such type: the instances of those
    // symbols, the text whose inline graphics draw them, the objects that those patterns paint,
    // and the objects whose opacity mask holds it (not layers, which the Selection tool doesn't
    // select).
    let masked: HashSet<NodeId> = masked.into_iter().collect();
    if !found.symbols.is_empty() || !found.patterns.is_empty() || !masked.is_empty() {
        let texts: HashSet<NodeId> = hits.iter().copied().collect();
        d.walk(&mut |n: &Node| {
            let shows = matches!(&n.kind, NodeKind::SymbolInstance { symbol, .. } if found.symbols.contains(symbol))
                || inline_symbols(n).into_iter().any(|sym| found.symbols.contains(sym))
                || paint_patterns(n).into_iter().any(|p| found.patterns.contains(p))
                || (masked.contains(&n.id) && n.extras().mask.as_deref().is_some_and(|m| reaches(&m.art, &uses, &found)));
            if shows && !n.is_layer() && !texts.contains(&n.id) && editable(n.id) {
                hits.push(n.id);
            }
        });
    }
    drop(editable);
    let symbols = d.symbol_boxes();
    hits.retain(|id| within.holds(d, &symbols, *id));
    drop(symbols);
    let n = hits.len();
    s.select(|_, sel| sel.set(hits))?;
    Ok(json!({ "count": n }))
}

/// Where Select Text by Font looks: its `scope`.
enum FontScope {
    Document,
    /// The artboards' rectangles.
    Artboards(Vec<Rect>),
    /// The layers and sublayers, with what they hold.
    Layers(BTreeSet<NodeId>),
}

impl FontScope {
    fn read(d: &Document, p: &Value) -> Result<Self> {
        const C: &str = "select.font";
        let expected = || bad(C, "`scope` must be \"document\", {artboards: [index, …]} or {layers: [id, …]}");
        let scope = match p.get("scope") {
            None | Some(Value::Null) => return Ok(Self::Document),
            Some(Value::String(v)) if v == "document" => return Ok(Self::Document),
            Some(Value::Object(m)) if m.len() == 1 => m,
            Some(_) => return Err(expected()),
        };
        let list = |key: &str| -> Result<Option<&Vec<Value>>> {
            match scope.get(key) {
                None => Ok(None),
                Some(Value::Array(a)) if !a.is_empty() => Ok(Some(a)),
                Some(_) => Err(bad(C, format!("`scope.{key}` must be a non-empty array"))),
            }
        };
        if let (Some(v), Some(_)) = (scope.get("artboards"), list("artboards")?) {
            let indices = listed_artboards(d, v, "scope.artboards", C)?;
            return Ok(Self::Artboards(indices.into_iter().filter_map(|i| d.artboards.get(i)).map(|b| b.rect).collect()));
        }
        if let Some(a) = list("layers")? {
            let layer = |v: &Value| v.as_u64().map(NodeId).filter(|id| d.node(*id).is_some_and(Node::is_layer));
            return a
                .iter()
                .map(|v| layer(v).ok_or_else(|| bad(C, format!("{v} names no layer or sublayer"))))
                .collect::<Result<_>>()
                .map(Self::Layers);
        }
        Err(expected())
    }

    /// Is object `id` in the scope.
    fn holds(&self, d: &Document, symbols: &vectorcraft_doc::SymbolBoxes, id: NodeId) -> bool {
        match self {
            Self::Document => true,
            Self::Artboards(rects) => d.node(id).is_some_and(|n| rects.iter().any(|r| on_artboard(n, symbols, *r))),
            Self::Layers(layers) => d.ancestry(id).is_some_and(|a| a.iter().any(|i| layers.contains(i))),
        }
    }
}

/// `text.fontList`: every family the font menus list and the families a host's index lists that no
/// face of has arrived yet, as the font pickers list them, or one family's styles and the axes of
/// one style (none for a font source not loaded yet).
fn font_list(_: &mut Session, p: &Value) -> Result<Value> {
    let db = vectorcraft_text::FontDb::global();
    match str_param(p, "family") {
        Some(family) => {
            // A font source not loaded yet is listed, though no font of it is available yet.
            if !db.has_family(family) && !db.is_source(family) {
                return Err(bad("text.fontList", format!("font family `{family}` is not available")));
            }
            // The name as the font spells it, a host's family as its index does by any spelling
            // [`vectorcraft_text::FontDb::is_source`] takes.
            let served = || db.source_family(family).filter(|f| db.served_families().contains(f));
            let name =
                db.family_list().iter().find(|f| f.eq_ignore_ascii_case(family)).cloned().or_else(served).unwrap_or_else(|| family.to_string());
            let styles = db.styles(family);
            let style = str_param(p, "style").map(str::to_string).or_else(|| styles.first().cloned()).unwrap_or_else(|| "Regular".into());
            // A host's family has no axes to tell for a style whose face isn't loaded (on its way,
            // failed or never asked for), nor in another family's face standing in for it; listing
            // it asks for nothing (only type set in it does).
            let host = db.is_source(family) && db.composite_font(family).is_none();
            let own = |f: &std::sync::Arc<vectorcraft_text::FontFace>| f.family.eq_ignore_ascii_case(&db.canonical(family, "").0);
            let face = db.face(family, &style).filter(|f| !host || (!db.is_unloaded_host_style(family, &style) && own(f)));
            let axes: Vec<Value> = face
                .map(|face| {
                    let axes = face.axes();
                    axes.iter()
                        .map(|a| {
                            json!({
                                "tag": String::from_utf8_lossy(&a.tag), "name": a.name, "min": a.min, "default": a.default, "max": a.max,
                                "value": face.axis_value(a.tag).unwrap_or(a.default), "hidden": a.hidden,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({ "family": name, "styles": styles, "axes": axes }))
        }
        None => {
            // The composite fonts first, as the menus list them, then every other family by name.
            let menu = db.menu_family_list();
            let composites = db.composite_font_names().len().min(menu.len());
            let mut families: Vec<String> = menu[composites..].iter().chain(db.served_families().iter()).cloned().collect();
            families.sort_by_key(|f| f.to_lowercase());
            let families: Vec<String> = menu[..composites].iter().cloned().chain(families).collect();
            Ok(json!({ "families": families }))
        }
    }
}

/// The most families `text.similarFonts` takes as its `limit`.
const MAX_SIMILAR: u64 = 100_000;

fn similar_fonts(_: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "text.similarFonts";
    let db = vectorcraft_text::FontDb::global();
    let family = match p.get("family") {
        Some(Value::String(f)) if !f.trim().is_empty() => f.as_str(),
        Some(Value::String(_)) | None => return Err(bad(C, "`family` is required")),
        Some(_) => return Err(bad(C, "`family` must be a string")),
    };
    let limit = match p.get("limit") {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=MAX_SIMILAR).contains(n))
                .ok_or_else(|| bad(C, format!("`limit` must be a whole number from 1 to {MAX_SIMILAR}")))?,
        ),
    };
    // Any of the family's names, spelled as the font menus list it; a family they don't list is not available.
    let menu = db.menu_family_list();
    let listed = db.has_family(family).then(|| db.canonical(family, "").0).and_then(|c| menu.iter().find(|f| f.eq_ignore_ascii_case(&c)).cloned());
    let Some(family) = listed else {
        // A host's family `text.fontList` lists before a face of it arrives has no face to compare.
        if db.source_family(family).is_some_and(|f| db.served_families().contains(&f)) {
            return Err(bad(C, format!("font family `{family}` isn't loaded yet: set type in it to load it")));
        }
        return Err(bad(C, format!("font family `{family}` is not available")));
    };
    let mut families = db.similar_families(&family, &menu);
    if let Some(n) = limit.and_then(|n| usize::try_from(n).ok()) {
        families.truncate(n);
    }
    Ok(json!({ "family": family, "families": families }))
}

/// `text.glyphCategories`: the OpenType categories of a font's glyphs
/// ([`vectorcraft_text::FontFace::glyph_categories`]).
fn glyph_categories(_: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "text.glyphCategories";
    let text = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(bad(C, format!("`{key}` must be a string"))),
    };
    let family = text("family")?.ok_or_else(|| bad(C, "missing `family`"))?;
    let db = vectorcraft_text::FontDb::global();
    if !db.has_family(family) {
        return Err(bad(C, format!("font family `{family}` is not available")));
    }
    let styles = db.styles(family);
    let style = match text("style")? {
        Some(style) => styles
            .iter()
            .find(|s| s.eq_ignore_ascii_case(style))
            .cloned()
            .ok_or_else(|| bad(C, format!("style `{style}` of `{family}` is not available")))?,
        None => styles.first().cloned().unwrap_or_else(|| "Regular".into()),
    };
    let face = db.face(family, &style).ok_or_else(|| bad(C, format!("style `{style}` of `{family}` is not available")))?;
    let categories: Vec<Value> = face
        .glyph_categories()
        .iter()
        .map(|c| {
            let mut v = json!({"id": c.kind.id(), "glyphs": c.glyphs});
            if let Some(name) = &c.name {
                v["name"] = json!(name);
            }
            v
        })
        .collect();
    Ok(json!({"family": face.family, "style": face.style, "categories": categories}))
}

/// `text.rescanFonts`: the font folders scanned again, and the type laid out in the fonts available now.
pub(crate) fn rescan(s: &mut Session, _: &Value) -> Result<Value> {
    let db = vectorcraft_text::FontDb::global();
    #[cfg(not(target_arch = "wasm32"))]
    let faces = db.load_system_fonts();
    #[cfg(target_arch = "wasm32")]
    let faces = 0;
    relayout_text(s);
    Ok(json!({ "families": db.menu_family_list().len(), "faces": faces }))
}

/// `text.activateFont`: a face of a host's font index that failed, asked for again.
fn activate_font(_: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "text.activateFont";
    let family = str_param(p, "family").ok_or_else(|| bad(C, "give the font's family"))?;
    let style = str_param(p, "style").unwrap_or("Regular");
    if !vectorcraft_text::FontDb::global().activate_source(family, style) {
        return Err(bad(C, format!("{family} {style} is no font a font index lists that failed to load")));
    }
    Ok(json!({ "activating": true }))
}

/// The font indexes the host gives (RFC-0034), in place of those it gave before: each `(id, bytes)`
/// read as the source `host:<id>` ([`vectorcraft_text::FontDb::set_host_indexes`]), all or nothing, and the type of every open
/// document laid out again, so type set in their families asks for its faces. Only the host calls
/// this: it is no command, so no control channel, MCP server, script or plug-in can give an index
/// (RFC-0034 section 7). Not an edit. Answers `{families}`: the names of those the indexes list,
/// each once.
pub(crate) fn set_host_indexes(s: &mut Session, list: Vec<(String, Vec<u8>)>) -> std::result::Result<Value, String> {
    let families = vectorcraft_text::FontDb::global().set_host_indexes(list)?;
    relayout_text(s);
    Ok(json!({ "families": families }))
}

/// The canvas redraws type in the fonts available now (renderers lay it out again when the fonts
/// change), and the bounds follow, also of the type in opacity masks and in the art of symbols and
/// patterns; that isn't an edit to save. The type in art is laid out first, and the inline graphics
/// of the type on the layers then take the new bounds of their symbols' art.
///
/// An open drag or dialog preview's snapshot is laid out too: the next preview starts from it and
/// Cancel goes back to it, which would otherwise bring back the bounds of the fonts before.
pub(crate) fn relayout_text(s: &mut Session) {
    for d in &mut s.docs {
        // No preview yet: the snapshot is the document, and stays it.
        let snapshot_is_doc = d.interaction.as_ref().is_some_and(|it| std::sync::Arc::ptr_eq(&it.doc, &d.doc));
        let before = d.doc.clone();
        if has_type(&d.doc) {
            let saved = d.saved_doc.clone();
            d.change_unsaved(|doc| relayout_doc(std::sync::Arc::make_mut(doc)));
            // Still unmodified as against the document saved before, it stays the saved one: a
            // saved document laid out again isn't a save, which leaving opacity mask editing tells
            // by the saved document ([`super::maskedit::leave`]).
            if !std::sync::Arc::ptr_eq(&saved, &d.saved_doc) {
                let now = std::mem::replace(&mut d.saved_doc, saved);
                if d.is_dirty() {
                    d.saved_doc = now;
                }
            }
        }
        if snapshot_is_doc {
            if let Some(it) = &mut d.interaction {
                it.doc = d.doc.clone();
            }
        } else if d.interaction.as_ref().is_some_and(|it| has_type(&it.doc)) {
            // The snapshot laid out again has the content it had: Cancel, or an Undo after the
            // interaction is kept, leaves a saved document unmodified.
            d.change_snapshot_unsaved(|doc| relayout_doc(std::sync::Arc::make_mut(doc)));
        }
        if let Some(it) = &mut d.interaction {
            // The box a move drag measured once is measured again, in the type's new bounds.
            it.move_box = std::sync::OnceLock::new();
        }
        // The documents of the undo and redo steps are laid out as undo and redo bring them back
        // ([`relayout_restored`]): laying out every step now would copy each one.
        let h = &mut d.history;
        for e in h.undo.iter_mut().chain(h.redo.iter_mut()).chain(h.set_aside.iter_mut().flatten()) {
            e.relayout = true;
        }
        // The redo steps leaving symbol or opacity mask editing mode brings back, and the documents
        // an undo scope kept to go back to ([`DocState::relayouts`]).
        d.symbol_edit_return.relayout_later(&before, &d.doc);
        d.mask_edit_return.relayout_later(&before, &d.doc);
        d.relayouts += 1;
        d.revision += 1;
    }
}

/// Undo or redo, leaving symbol editing mode, or canceling an undo group or scope brought back a
/// document laid out before fonts changed: its type laid out in the fonts available now, as
/// [`relayout_text`] lays out the document. A saved document stays saved.
pub(crate) fn relayout_restored(d: &mut crate::DocState) {
    if has_type(&d.doc) {
        d.change_unsaved(|doc| relayout_doc(std::sync::Arc::make_mut(doc)));
    }
}

/// A copy of a document laid out before fonts changed, its type laid out in the fonts available
/// now ([`relayout_restored`]), as New Document from State makes it.
pub(crate) fn relayout_copy(doc: &mut vectorcraft_doc::Document) {
    if has_type(doc) {
        relayout_doc(doc);
    }
}

/// Whether `doc` has type, on its layers or in art.
fn has_type(doc: &vectorcraft_doc::Document) -> bool {
    let mut found = false;
    doc.walk(|n| found |= matches!(n.kind, NodeKind::Text(_)));
    found || !art_texts_of(doc).is_empty()
}

/// The type of `doc` laid out in the fonts available now ([`relayout_text`]).
fn relayout_doc(doc: &mut vectorcraft_doc::Document) {
    let mut texts = vec![];
    doc.walk(|n| {
        if matches!(n.kind, NodeKind::Text(_)) {
            texts.push(n.id);
        }
    });
    edit_art_texts_of(doc, &|_| true, &mut refresh_bounds);
    doc.resolve_inline_art_with(&mut refresh_bounds);
    for id in texts {
        if let Some(NodeKind::Text(t)) = doc.node_mut(id).map(|n| &mut n.kind) {
            refresh_bounds(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use vectorcraft_text::test_fonts::{IndexFile, add_host_index, host_index};

    /// A host's index of `family` with a Regular and a Bold file (Source Sans 3's, renamed
    /// `family`, 13 bytes long), and the Regular file's bytes.
    fn two_styles(family: &str) -> (Vec<u8>, Vec<u8>) {
        let regular = vectorcraft_testkit::fonts::renamed(family);
        let bold = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/SourceSans3-Bold.ttf")).unwrap();
        let index = host_index(&[(
            family,
            &[
                IndexFile { path: "f/Regular.ttf", bytes: &regular, italic: false, weight: 400 },
                IndexFile { path: "f/Bold.ttf", bytes: &bold, italic: false, weight: 700 },
            ],
        )]);
        (index, regular)
    }

    /// The id of the first run's style of text `id`: (family, style).
    fn run_font(s: &Session, id: u64) -> (String, String) {
        match &s.doc().unwrap().doc.node(NodeId(id)).unwrap().kind {
            NodeKind::Text(t) => (t.runs[0].style.font_family.clone(), t.runs[0].style.font_style.clone()),
            other => panic!("not text: {other:?}"),
        }
    }

    /// RFC-0034 acceptance tests 2 and 4: a family of a host's index is listed at once and listing
    /// it fetches nothing; type set in it asks for its face once; the face's arrival draws the type
    /// in it, leaves the document unmodified and adds no undo step.
    #[test]
    fn a_host_family_is_listed_fetched_for_type_and_drawn_once_it_arrives() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Host Family 1";
        let (index, regular) = two_styles(FAMILY);
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let db = vectorcraft_text::FontDb::global();
        // Taken away again when the test ends, also when a check below fails.
        let _index = vectorcraft_text::test_fonts::HostIndexRemoved("engine-test-1".into());
        assert_eq!(set_host_indexes(&mut s, vec![("engine-test-1".into(), index)]).unwrap()["families"], json!([FAMILY]));
        let list = s.execute("text.fontList", &json!({})).unwrap();
        assert!(list["families"].as_array().unwrap().iter().any(|f| f == FAMILY), "listed before it is loaded");
        assert_eq!(s.execute("text.fontList", &json!({"family": FAMILY})).unwrap()["styles"], json!(["Regular", "Bold"]));
        assert!(db.take_source_requests_of(FAMILY).is_empty(), "listing a family fetches nothing");

        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Hosted", "font": FAMILY})).unwrap();
        s.execute("text.fonts", &json!({})).unwrap();
        let asked: Vec<_> = db.take_source_requests_of(FAMILY);
        assert_eq!(asked.len(), 1, "asked for once type names it");
        assert_eq!(asked[0].urls, ["https://fonts.test/f/Regular.ttf"]);
        let status = |s: &mut Session| s.execute("text.fonts", &json!({})).unwrap()[0]["status"].clone();
        assert_eq!(status(&mut s), "missing", "drawn in the fallback face until it arrives");
        assert_eq!(s.execute("text.fonts", &json!({})).unwrap()[0]["activation"], "pending", "on its way");

        s.doc_mut().unwrap().mark_saved();
        let undo = s.doc().unwrap().history.undo.len();
        assert!(matches!(db.settle(&asked[0], Ok(regular)), vectorcraft_text::Settled::Added(_)));
        crate::cmd::fontfiles::relayout_type(&mut s);
        assert_eq!(status(&mut s), "exact", "drawn in it once it arrives");
        assert!(s.execute("text.fonts", &json!({})).unwrap()[0].get("activation").is_none(), "loaded");
        assert!(!s.doc().unwrap().is_dirty(), "its arrival is no edit");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo, "and adds no undo step");
    }

    /// RFC-0034 acceptance test 5: a face that fails is drawn in the fallback and reported missing;
    /// `text.activateFont` (Missing Fonts' Activate) asks for it again, and refuses a face that
    /// didn't fail.
    #[test]
    fn a_failed_face_is_missing_and_activate_asks_again() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Failed Face 1";
        let (index, _) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-2", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fails", "font": FAMILY})).unwrap();
        s.execute("text.fonts", &json!({})).unwrap();
        let src = db.take_source_requests_of(FAMILY).remove(0);
        assert!(matches!(db.settle(&src, Ok(b"not a font".to_vec())), vectorcraft_text::Settled::Refused(_)));
        assert_eq!(s.execute("text.fonts", &json!({})).unwrap()[0]["status"], "missing");
        let missing = s.execute("text.missingFonts", &json!({})).unwrap();
        let row = missing["fonts"].as_array().unwrap().iter().find(|f| f["family"] == FAMILY).cloned().expect("reported missing");
        assert_eq!(row["activation"], "failed", "with Activate");
        assert_eq!(s.execute("text.activateFont", &json!({"family": FAMILY})).unwrap(), json!({"activating": true}));
        assert_eq!(db.take_source_requests_of(FAMILY).len(), 1, "fetched again");
        assert!(s.execute("text.activateFont", &json!({"family": FAMILY})).is_err(), "it is on its way, not failed");
        assert!(s.execute("text.activateFont", &json!({"family": FAMILY, "style": "Bold"})).is_err(), "Bold never failed");
    }

    /// Replace Font to a host family not loaded yet takes it by name in a style its index lists,
    /// and refuses one it doesn't list without fetching anything (RFC-0034 sections 2.2 and 5.1).
    #[test]
    fn replacing_with_a_host_family_takes_its_name_and_listed_styles() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Replace Hst 1";
        let (index, regular) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-3", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let id = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Swap", "font": "Source Sans 3", "style": "Bold"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        db.take_source_requests_of(FAMILY);
        // A bundled family an index lists too keeps a style given as given, as any installed one.
        let _bundled = add_host_index(
            "engine-test-3b",
            host_index(&[("Source Sans 3", &[IndexFile { path: "s/Thin.ttf", bytes: b"thin", italic: false, weight: 100 }])]),
        )
        .unwrap();
        let to = json!({"family": "Source Sans 3", "style": "Book"});
        s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": to})).unwrap();
        assert_eq!(run_font(&s, id), ("Source Sans 3".to_string(), "Book".to_string()), "an installed family's style, as given");
        s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Source Sans 3", "style": "Bold"}})).unwrap();
        let to = json!({"family": FAMILY, "style": "Thin"});
        let e = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": to})).unwrap_err().to_string();
        assert!(e.contains("no style"), "{e}");
        assert!(db.take_source_requests_of(FAMILY).is_empty(), "a refused replacement fetches nothing");
        s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": FAMILY.to_uppercase()}})).unwrap();
        assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "the index lists Bold: kept");
        // A style by another name its face is found by is taken, as the index names it.
        let to = json!({"family": FAMILY, "style": "400"});
        s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap();
        assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Regular".to_string()), "400 is the index's Regular");
        // Design test 12: the same once a face of the family has loaded (review round 2, item 5).
        s.execute("text.fonts", &json!({})).unwrap();
        let src = db.take_source_requests_of(FAMILY).into_iter().find(|r| r.file.weight == 400).expect("Regular asked for");
        assert!(matches!(db.settle(&src, Ok(regular)), vectorcraft_text::Settled::Added(_)));
        let to = json!({"family": FAMILY, "style": "700"});
        s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap();
        assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "700 is Bold, loaded or not");
        let to = json!({"family": FAMILY, "style": "Thin"});
        let e = s.execute("text.replaceFont", &json!({"from": {"family": FAMILY}, "to": to})).unwrap_err().to_string();
        assert!(e.contains("no style"), "an unlisted style is refused once a face has loaded too: {e}");
    }

    /// Type set in a host family takes the style the index lists closest to its own, whatever of
    /// the family has loaded: the document saved doesn't depend on which faces arrived first
    /// (review round 1, item 6). Only that style is fetched, never a stand-in for it (RFC-0034
    /// section 5.4).
    #[test]
    fn setting_a_host_family_takes_its_index_s_closest_style() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Style Kept 01";
        let (index, regular) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-4", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let semibold = |s: &mut Session| {
            s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fit", "font": "Source Sans 3", "style": "Semibold"})).unwrap()["id"]
                .as_u64()
                .unwrap()
        };
        let id = semibold(&mut s);
        db.take_source_requests_of(FAMILY);
        s.execute("text.setStyle", &json!({"ids": [id], "font": FAMILY})).unwrap();
        s.execute("text.fonts", &json!({})).unwrap();
        assert_eq!(run_font(&s, id), (FAMILY.to_string(), "Bold".to_string()), "600 is nearer Bold's 700 than Regular's 400");
        let asked: Vec<_> = db.take_source_requests_of(FAMILY);
        assert_eq!(asked.iter().map(|r| r.file.weight).collect::<Vec<_>>(), [700], "only Bold is fetched");
        // With the Regular face arrived, the same type takes the same style.
        assert!(db.add_font(regular) > 0);
        let again = semibold(&mut s);
        s.execute("text.setStyle", &json!({"ids": [again], "font": FAMILY})).unwrap();
        assert_eq!(run_font(&s, again), (FAMILY.to_string(), "Bold".to_string()), "what has loaded doesn't decide it");
    }

    /// RFC-0034 acceptance test 6: a document's composite font that shares a host family's name
    /// wins in that document, and its type asks for nothing from the index.
    #[test]
    fn a_composite_font_wins_over_a_host_family_of_its_name() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Shared Name 1";
        let (index, _) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-5", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let part = json!({"font": "Source Sans 3"});
        let fonts = json!([{"name": FAMILY, "parts": {"kanji": part}}]);
        s.execute("type.compositeFonts.set", &json!({ "fonts": fonts })).unwrap();
        db.take_source_requests_of(FAMILY);
        let id = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Own", "font": FAMILY})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.fonts", &json!({})).unwrap();
        assert!(db.take_source_requests_of(FAMILY).is_empty(), "the composite font draws it");
        assert_eq!(run_font(&s, id).0, FAMILY);
        let listed = s.execute("type.compositeFonts.list", &json!({})).unwrap();
        assert_eq!(listed["fonts"][0]["name"], FAMILY, "its definition is kept");
        // Design test 11: type fitted to it keeps its style, which the index doesn't list, and
        // asks the index for nothing (review round 2, item 7).
        let other = s.execute("text.create", &json!({"x": 10, "y": 80, "text": "Fit", "font": "Source Sans 3", "style": "Semibold"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("text.setStyle", &json!({"ids": [other], "font": FAMILY})).unwrap();
        s.execute("text.fonts", &json!({})).unwrap();
        assert_eq!(run_font(&s, other), (FAMILY.to_string(), "Semibold".to_string()), "the composite font keeps the style");
        assert!(db.take_source_requests_of(FAMILY).is_empty(), "and asks for nothing");
        // Listed once, as the composite font, with none of the index's styles (review round 6).
        let families = s.execute("text.fontList", &json!({})).unwrap()["families"].clone();
        let named: Vec<&Value> = families.as_array().unwrap().iter().filter(|f| *f == FAMILY).collect();
        assert_eq!(named.len(), 1, "{families}");
        assert!(!db.styles(FAMILY).iter().any(|s| s == "Bold"), "{:?}", db.styles(FAMILY));
    }

    /// A face that arrives during a move drag lays the drag's snapshot out, and the box the drag
    /// measured once is measured again, so the drag doesn't keep the fallback's bounds (review
    /// round 1, item 9).
    #[test]
    fn fonts_added_during_a_move_drag_measure_its_box_again() {
        let _fonts = crate::adding_fonts();
        let db = vectorcraft_text::FontDb::global();
        const FAMILY: &str = "Drag Box Fnt1";
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        let text = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": FAMILY, "style": "Bold"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("select.set", &json!({"ids": [text]})).unwrap();
        s.begin_interaction("Move").unwrap();
        let measured = |s: &Session| s.doc().unwrap().interaction.as_ref().unwrap().move_box.get().cloned();
        s.doc().unwrap().interaction.as_ref().unwrap().move_box.get_or_init(|| None);
        assert!(measured(&s).is_some(), "measured once");
        assert!(db.add_font(vectorcraft_testkit::fonts::renamed(FAMILY)) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        assert_eq!(measured(&s), None, "measured again on the next step");
        s.cancel_interaction().unwrap();
    }

    /// A fresh folder of this test's own, under the testkit's private temporary root.
    fn folder(tag: &str) -> std::path::PathBuf {
        vectorcraft_testkit::temp_dir(&format!("host-fonts-{tag}"))
    }

    /// RFC-0034 acceptance test 2: opening a document whose type uses a host family asks for only
    /// the faces its type uses, as the index lists them; a style the index doesn't list asks for
    /// nothing, and the index's other faces aren't fetched.
    #[test]
    fn opening_a_document_fetches_only_the_listed_faces_its_type_uses() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Opened Font 1";
        let dir = folder("open");
        let path = dir.join("hosted.vectorcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 40, "text": "Listed", "font": FAMILY, "style": "Bold"})).unwrap();
        // Light: the index's nearest is Regular, which no type uses, so nothing may fetch it.
        s.execute("text.create", &json!({"x": 10, "y": 80, "text": "Unlisted", "font": FAMILY, "style": "Light"})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

        let (index, _) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-6", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        db.take_source_requests_of(FAMILY);
        let mut opened = Session::new();
        opened.execute("document.open", &json!({"path": path.to_string_lossy()})).unwrap();
        opened.execute("text.fonts", &json!({})).unwrap();
        let asked: Vec<_> = db.take_source_requests_of(FAMILY);
        assert_eq!(asked.iter().map(|r| (r.style.as_str(), r.file.weight)).collect::<Vec<_>>(), [("Bold", 700)], "only Bold: {asked:?}");
        let fonts = opened.execute("text.fonts", &json!({})).unwrap();
        assert!(fonts.as_array().unwrap().iter().all(|f| f["status"] == "missing"), "both draw in the fallback meanwhile: {fonts}");
    }

    /// Opening a document whose type is set in a style the font's name table names (Roboto Slab's
    /// `Weight 450`, PostScript `RobotoSlab-450`) asks for the file whose entry lists that name
    /// (craft-font-index 1.3's style names), as RFC-0034 acceptance test 2 asks for a listed face.
    #[test]
    fn opening_a_document_fetches_a_face_by_its_own_style_name() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Opened Slab 1";
        let dir = folder("open-names");
        let path = dir.join("named.vectorcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 40, "text": "Named", "font": FAMILY, "style": "Weight 450"})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

        let index = host_index(&[(FAMILY, &[IndexFile { path: "s/W450.ttf", bytes: b"a face", italic: false, weight: 450 }])]);
        let index = String::from_utf8(index).unwrap().replacen(
            r#""weight": 450}"#,
            r#""weight": 450, "names": ["Weight 450"], "postscript": ["OpenedSlab1-450"]}"#,
            1,
        );
        let _index = add_host_index("engine-test-names", index.into_bytes()).unwrap();
        let db = vectorcraft_text::FontDb::global();
        db.take_source_requests_of(FAMILY);
        let mut opened = Session::new();
        opened.execute("document.open", &json!({"path": path.to_string_lossy()})).unwrap();
        opened.execute("text.fonts", &json!({})).unwrap();
        let asked: Vec<_> = db.take_source_requests_of(FAMILY);
        assert_eq!(asked.iter().map(|r| (r.style.as_str(), r.file.path.as_str())).collect::<Vec<_>>(), [("Weight 450", "s/W450.ttf")], "{asked:?}");
    }

    /// RFC-0034 acceptance test 6: a document's composite font that shares a host family's name
    /// keeps its definition through save, reopen, an edit and save again, and its type never asks
    /// the index for that family.
    #[test]
    fn a_composite_font_of_a_host_family_s_name_survives_save_and_reopen() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Kept Compos 1";
        let (index, _) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-7", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        let dir = folder("composite");
        let path = dir.join("composite.vectorcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let fonts = json!([{"name": FAMILY, "parts": {"kanji": {"font": "Source Sans 3"}}}]);
        s.execute("type.compositeFonts.set", &json!({ "fonts": fonts })).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Own", "font": FAMILY})).unwrap();
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        db.take_source_requests_of(FAMILY);
        for round in ["reopened", "edited and saved again"] {
            let mut t = Session::new();
            t.execute("document.open", &json!({"path": path.to_string_lossy()})).unwrap();
            t.execute("text.fonts", &json!({})).unwrap();
            let listed = t.execute("type.compositeFonts.list", &json!({})).unwrap();
            assert_eq!(listed["fonts"].as_array().map(Vec::len), Some(1), "{round}: {listed}");
            assert_eq!(listed["fonts"][0]["name"], FAMILY, "{round}");
            assert_eq!(listed["fonts"][0]["parts"]["kanji"]["font"], "Source Sans 3", "{round}");
            assert!(db.take_source_requests_of(FAMILY).is_empty(), "{round}: the composite font draws it");
            t.execute("text.create", &json!({"x": 10, "y": 80, "text": "More", "font": FAMILY})).unwrap();
            t.execute("document.save", &json!({})).unwrap();
        }
    }

    /// RFC-0034 acceptance test 7: no command gives an index (only the host's Rust call does), so
    /// the control channel, the MCP server, scripts and plug-ins can't; the commands the earlier
    /// form had are gone.
    #[test]
    fn no_command_gives_a_font_index() {
        let mut s = Session::new();
        for id in ["text.addFont", "text.addFontSources", "text.addFontIndexes"] {
            assert!(s.execute(id, &json!({})).is_err(), "{id}");
        }
    }

    /// Fonts a host adds while a drag or a dialog's preview is open lay out the interaction's
    /// snapshot too: the next preview starts from it and Cancel goes back to it, so the type keeps
    /// the bounds of the font it now draws in rather than the fallback's.
    /// A face that arrives while a drag previews on a saved document lays the drag's snapshot out
    /// again as saved content: Cancel, or the drag kept and undone, leaves the document unmodified.
    #[test]
    fn a_face_arriving_mid_drag_leaves_a_saved_document_unmodified() {
        let _fonts = crate::adding_fonts();
        let db = vectorcraft_text::FontDb::global();
        for (family, end) in [("Saved Drag F1", "cancel"), ("Saved Drag F2", "undo")] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
            s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": family})).unwrap();
            let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
            s.execute("select.set", &json!({"ids": [rect]})).unwrap();
            s.doc_mut().unwrap().mark_saved();
            s.begin_interaction("Move").unwrap();
            s.preview("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
            assert!(db.add_font(vectorcraft_testkit::fonts::renamed(family)) > 0);
            crate::cmd::fontfiles::relayout_type(&mut s);
            match end {
                "cancel" => s.cancel_interaction().unwrap(),
                _ => {
                    s.commit_interaction().unwrap();
                    s.execute("edit.undo", &json!({})).unwrap();
                }
            }
            assert!(!s.doc().unwrap().is_dirty(), "{family}: after {end}, the saved document is unmodified");
        }
    }

    /// `text.fontList {family, style}` of a host's family tells no axes for a style whose face isn't
    /// loaded: not those of another face standing in for it.
    #[test]
    fn a_host_style_not_loaded_lists_no_axes() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Axes Host Fm1";
        let regular = vectorcraft_text::test_fonts::variable_font().unwrap();
        let regular = vectorcraft_text::test_fonts::restyled_font(&regular, FAMILY, "Regular", 400, "AxesHostFm1-Regular").unwrap();
        let bold = vectorcraft_text::test_fonts::host_face(FAMILY, "Bold", 700).unwrap();
        let index = host_index(&[(FAMILY, &[IndexFile { path: "f/Bold.ttf", bytes: &bold, italic: false, weight: 700 }])]);
        let _index = add_host_index("engine-test-axes", index).unwrap();
        let db = vectorcraft_text::FontDb::global();
        assert!(db.add_font(regular) > 0);
        let mut s = Session::new();
        let axes = |s: &mut Session, style: &str| s.execute("text.fontList", &json!({"family": FAMILY, "style": style})).unwrap()["axes"].clone();
        assert!(axes(&mut s, "Regular").as_array().is_some_and(|a| !a.is_empty()), "the loaded variable face's axes");
        assert_eq!(axes(&mut s, "Bold"), json!([]), "Bold isn't loaded: no axes of the Regular standing in for it");
        assert_eq!(axes(&mut s, "Black"), json!([]), "a style the index doesn't list: none either");
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Fails", "font": FAMILY, "style": "Bold"})).unwrap();
        let src = db.take_source_requests_of(FAMILY).remove(0);
        assert!(matches!(db.settle(&src, Err("HTTP 503".into())), vectorcraft_text::Settled::Refused(_)));
        assert_eq!(axes(&mut s, "Bold"), json!([]), "nor once Bold failed");
    }

    /// A face that arrives after edits lays out the documents Undo and Redo bring back too: their
    /// type has the arrived face's bounds, not the fallback's, and undoing back to the saved state
    /// leaves the document unmodified.
    #[test]
    fn undo_and_redo_bring_back_type_laid_out_in_a_face_that_arrived() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Undo Relay F1";
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        // Bold: the fallback draws it in Source Sans 3 Bold, the added file (a Regular) narrower.
        let text = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": FAMILY, "style": "Bold"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
        s.doc_mut().unwrap().mark_saved();
        s.execute("select.set", &json!({"ids": [rect]})).unwrap();
        s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
        let bounds = |s: &Session| s.doc().unwrap().doc.bounds_of(&[NodeId(text)], false).unwrap();
        let fallback = bounds(&s);
        assert!(db.add_font(vectorcraft_testkit::fonts::renamed(FAMILY)) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        let laid_out = bounds(&s);
        assert_ne!(laid_out, fallback, "the added face is narrower");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(bounds(&s), laid_out, "undone: the type keeps the added face's bounds");
        assert!(!s.doc().unwrap().is_dirty(), "back at the saved state: unmodified");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(bounds(&s), laid_out, "redone too");
    }

    /// New Document from State of a state laid out before a face arrived lays out the copy's type
    /// in that face, as undo would bring the state back (review round 6).
    #[test]
    fn a_new_document_from_an_earlier_state_lays_out_type_in_a_face_that_arrived() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "NewDoc Rel F1";
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        let text = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": FAMILY, "style": "Bold"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
        s.execute("select.set", &json!({"ids": [rect]})).unwrap();
        s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
        let bounds = |s: &Session| s.doc().unwrap().doc.bounds_of(&[NodeId(text)], false).unwrap();
        let fallback = bounds(&s);
        assert!(db.add_font(vectorcraft_testkit::fonts::renamed(FAMILY)) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        let laid_out = bounds(&s);
        assert_ne!(laid_out, fallback, "the added face is narrower");
        let row = s.doc().unwrap().history.undo.len() - 1;
        s.execute("edit.newDocumentFromState", &json!({"index": row})).unwrap();
        assert_eq!(bounds(&s), laid_out, "the copy's type has the added face's bounds");
    }

    /// A face that arrives while symbol editing mode, an undo group or an undo scope is open lays
    /// out the documents leaving the mode, canceling the group or the scope and a Redo after leaving
    /// bring back: their type has the arrived face's bounds, and a saved document stays unmodified.
    fn brings_back_laid_out_type(family: &str, end: &str) {
        let _fonts = crate::adding_fonts();
        let db = vectorcraft_text::FontDb::global();
        {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
            // Bold: the fallback draws it in Source Sans 3 Bold, the added file (a Regular) narrower.
            let text =
                s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": family, "style": "Bold"})).unwrap()["id"]
                    .as_u64()
                    .unwrap();
            let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
            s.execute("select.set", &json!({"ids": [rect]})).unwrap();
            if matches!(end, "symbol" | "redo") {
                s.execute("symbol.new", &json!({"name": family})).unwrap();
            }
            if matches!(end, "mask" | "mask redo") {
                let white = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 10, "height": 20})).unwrap()["id"].clone();
                s.execute("paint.setFill", &json!({"color": "#ffffff", "ids": [white]})).unwrap();
                s.execute("select.set", &json!({"ids": [rect, white]})).unwrap();
                s.execute("transparency.makeOpacityMask", &json!({})).unwrap();
            }
            if matches!(end, "redo" | "mask redo") {
                // A redo step that entering symbol or opacity mask editing mode keeps aside.
                s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
                s.execute("edit.undo", &json!({})).unwrap();
            }
            s.doc_mut().unwrap().mark_saved();
            let bounds = |s: &Session| s.doc().unwrap().doc.bounds_of(&[NodeId(text)], false).unwrap();
            let fallback = bounds(&s);
            let scope = match end {
                "symbol" | "redo" => {
                    s.execute("symbol.edit", &json!({})).unwrap();
                    None
                }
                "mask" | "mask redo" => {
                    s.execute("transparency.editOpacityMask", &json!({"id": rect})).unwrap();
                    None
                }
                "group" => {
                    s.begin_undo_group();
                    s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
                    None
                }
                _ => {
                    s.begin_undo_group();
                    s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
                    let scope = s.begin_undo_scope();
                    s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
                    scope
                }
            };
            assert!(db.add_font(vectorcraft_testkit::fonts::renamed(family)) > 0);
            crate::cmd::fontfiles::relayout_type(&mut s);
            let laid_out = bounds(&s);
            assert_ne!(laid_out, fallback, "{end}: the added face is narrower");
            match end {
                "symbol" | "redo" => {
                    s.execute("symbol.exitEditing", &json!({})).unwrap();
                    assert!(s.doc().unwrap().doc.symbol_edit.is_none());
                }
                "mask" | "mask redo" => {
                    s.execute("transparency.stopEditingOpacityMask", &json!({})).unwrap();
                    assert!(s.doc().unwrap().doc.mask_edit.is_none());
                }
                "group" => s.end_undo_group(true),
                _ => {
                    s.end_undo_scope(scope.unwrap(), true);
                    s.end_undo_group(true);
                }
            }
            assert_eq!(bounds(&s), laid_out, "{end}: the type brought back keeps the added face's bounds");
            assert!(!s.doc().unwrap().is_dirty(), "{end}: the saved document is unmodified");
            if matches!(end, "redo" | "mask redo") {
                s.execute("edit.redo", &json!({})).unwrap();
                assert_eq!(bounds(&s), laid_out, "the step redone after leaving too");
            }
        }
    }

    /// Saved while editing an opacity mask that holds type, then laid out again with a face added:
    /// leaving keeps the document saved, as leaving after a save does.
    #[test]
    fn saved_while_editing_a_mask_of_type_stays_saved_through_a_relayout() {
        let _fonts = crate::adding_fonts();
        let db = vectorcraft_text::FontDb::global();
        let family = "Restore Rl F7";
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 300, "height": 100})).unwrap()["id"].clone();
        let text = s
            .execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": family, "style": "Bold", "color": "#ffffff"}))
            .unwrap()["id"]
            .clone();
        s.execute("select.set", &json!({"ids": [rect, text]})).unwrap();
        s.execute("transparency.makeOpacityMask", &json!({})).unwrap();
        s.execute("transparency.editOpacityMask", &json!({"id": rect})).unwrap();
        s.doc_mut().unwrap().mark_saved();
        assert!(db.add_font(vectorcraft_testkit::fonts::renamed(family)) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        assert!(!s.doc().unwrap().is_dirty(), "laid out again: still saved");
        s.execute("transparency.stopEditingOpacityMask", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.mask_edit.is_none());
        assert!(!s.doc().unwrap().is_dirty(), "saved while editing, leaving keeps it saved");
    }

    #[test]
    fn leaving_symbol_editing_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F1", "symbol");
    }

    #[test]
    fn a_redo_after_leaving_symbol_editing_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F2", "redo");
    }

    #[test]
    fn leaving_opacity_mask_editing_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F5", "mask");
    }

    #[test]
    fn a_redo_after_leaving_opacity_mask_editing_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F6", "mask redo");
    }

    #[test]
    fn canceling_an_undo_group_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F3", "group");
    }

    #[test]
    fn canceling_an_undo_scope_brings_back_laid_out_type() {
        brings_back_laid_out_type("Restore Rl F4", "scope");
    }

    /// A host's family no face of which has arrived is listed by `text.fontList`, as the font
    /// pickers list it, and `text.similarFonts` says it isn't loaded yet: it has no face to compare.
    #[test]
    fn an_unloaded_host_family_is_listed_and_similar_fonts_says_it_isnt_loaded() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Listed Sim 01";
        let (index, _) = two_styles(FAMILY);
        let _index = add_host_index("engine-test-similar", index).unwrap();
        let mut s = Session::new();
        let listed = s.execute("text.fontList", &json!({})).unwrap();
        assert!(listed["families"].as_array().unwrap().iter().any(|f| f == FAMILY), "listed");
        let e = s.execute("text.similarFonts", &json!({"family": FAMILY})).unwrap_err().to_string();
        assert!(e.contains("isn't loaded yet"), "{e}");
        // By any spelling the index takes, as type set in it would (review round 6).
        let squeezed = FAMILY.replace(' ', "");
        let e = s.execute("text.similarFonts", &json!({"family": squeezed})).unwrap_err().to_string();
        assert!(e.contains("isn't loaded yet"), "{e}");
        let one = s.execute("text.fontList", &json!({"family": squeezed})).unwrap();
        assert_eq!(one["family"], FAMILY, "spelled as the index does");
    }

    /// A drag's snapshot laid out again has the saved content when it had it, also after a
    /// background save that a face arrived since was marked saved: Cancel leaves the document
    /// unmodified.
    #[test]
    fn a_drag_canceled_after_two_faces_arrived_on_a_background_save_leaves_it_unmodified() {
        let _fonts = crate::adding_fonts();
        const FAMILY: &str = "Saved Twice 1";
        let db = vectorcraft_text::FontDb::global();
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": FAMILY, "style": "Bold"})).unwrap();
        let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
        s.execute("select.set", &json!({"ids": [rect]})).unwrap();
        s.doc_mut().unwrap().mark_saved();
        // A background save takes the document; a face arrives before it ends.
        let saving = s.doc().unwrap().doc.clone();
        assert!(db.add_font(vectorcraft_testkit::fonts::renamed(FAMILY)) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        s.doc_mut().unwrap().mark_saved_as(&saving);
        assert!(!s.doc().unwrap().is_dirty(), "the save holds the content laid out since");
        s.begin_interaction("Move").unwrap();
        s.preview("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
        // Copies held of the preview and the snapshot (a recovery copy, a renderer's) make laying
        // them out again replace them.
        let held = (s.doc().unwrap().doc.clone(), s.doc().unwrap().interaction.as_ref().unwrap().doc.clone());
        let bold = vectorcraft_text::test_fonts::host_face(FAMILY, "Bold", 700).unwrap();
        assert!(db.add_font(bold) > 0);
        crate::cmd::fontfiles::relayout_type(&mut s);
        s.cancel_interaction().unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "canceled: the saved document is unmodified");
        drop(held);
    }

    #[test]
    fn fonts_added_during_an_interaction_lay_out_its_snapshot() {
        let _fonts = crate::adding_fonts();
        let db = vectorcraft_text::FontDb::global();
        for (family, end) in [("Mid Drag Fnt1", "cancel"), ("Mid Drag Fnt2", "preview")] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
            // Bold: the fallback draws it in Source Sans 3 Bold, the added file (a Regular) narrower.
            let text =
                s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Wide words here", "font": family, "style": "Bold"})).unwrap()["id"]
                    .as_u64()
                    .unwrap();
            let rect = s.execute("shape.rectangle", &json!({"x": 10, "y": 120, "width": 20, "height": 20})).unwrap()["id"].clone();
            s.execute("select.set", &json!({"ids": [rect]})).unwrap();
            let bounds = |s: &Session| s.doc().unwrap().doc.bounds_of(&[NodeId(text)], false).unwrap();
            let fallback = bounds(&s);
            s.begin_interaction("Move").unwrap();
            s.preview("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
            assert!(db.add_font(vectorcraft_testkit::fonts::renamed(family)) > 0);
            crate::cmd::fontfiles::relayout_type(&mut s);
            let laid_out = bounds(&s);
            assert_ne!(laid_out, fallback, "{family}: the added face is narrower");
            match end {
                "cancel" => s.cancel_interaction().unwrap(),
                _ => {
                    s.preview("object.move", &json!({"dx": 10, "dy": 0})).unwrap();
                    s.commit_interaction().unwrap();
                }
            }
            assert_eq!(bounds(&s), laid_out, "{family}: after {end}, the type keeps the added face's bounds");
        }
    }

    /// Type › Options › Additional Fonts Folder (#683) adds its folder to the system font scan,
    /// trimmed; clearing it takes the folder out again.
    #[test]
    fn the_additional_fonts_folder_joins_the_font_scan() {
        let mut s = Session::new();
        let dir = std::env::temp_dir().join("vectorcraft-fonts-folder-pref");
        s.execute("prefs.set", &json!({"key": "fontsFolder", "value": format!("  {}  ", dir.display())})).unwrap();
        assert_eq!(vectorcraft_text::user_font_dirs(), std::slice::from_ref(&dir));
        if !cfg!(target_arch = "wasm32") {
            assert!(vectorcraft_text::system_font_dirs().contains(&dir));
        }
        s.execute("prefs.set", &json!({"key": "fontsFolder", "value": ""})).unwrap();
        assert!(vectorcraft_text::user_font_dirs().is_empty() && !vectorcraft_text::system_font_dirs().contains(&dir));
    }

    #[test]
    fn list_flag_missing_replace_and_select() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let a = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "Gone", "font": "No Such Font Family"})).unwrap()["id"].as_u64().unwrap();
        let list = s.execute("text.fonts", &json!({})).unwrap();
        let missing: Vec<&str> = list.as_array().unwrap().iter().filter(|f| f["missing"] == true).map(|f| f["family"].as_str().unwrap()).collect();
        assert_eq!(missing, ["No Such Font Family"]);
        assert_eq!(s.execute("select.font", &json!({"family": "No Such Font Family"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(b)]);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "No Such Font Family"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r["runs"], 1);
        let fams: Vec<String> =
            s.execute("text.fonts", &json!({})).unwrap().as_array().unwrap().iter().map(|f| f["family"].as_str().unwrap().to_string()).collect();
        assert_eq!(fams, ["Source Sans 3", "Source Serif 4"]);
        assert!(s.execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Nope"}})).is_err());
        let _ = a;
    }

    /// Select Text by Font leaves out hidden and locked text, and text inside a hidden or locked
    /// group or layer. Text on a visible, unlocked template layer is selected.
    #[test]
    fn select_font_skips_hidden_and_locked_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, y: i32, font: &str| {
            s.execute("text.create", &json!({"x": 10, "y": y, "text": "Serif", "font": font})).unwrap()["id"].as_u64().unwrap()
        };
        let mut ids = vec![];
        for y in [20, 40, 60, 80, 100] {
            ids.push(text(&mut s, y, "Source Serif 4"));
        }
        // Inter is used only by hidden or locked text.
        let only_hidden = text(&mut s, 120, "Inter");
        for (id, group, cmd) in [
            (ids[1], false, "object.hide"),
            (ids[2], false, "object.lock"),
            (ids[3], true, "object.hide"),
            (ids[4], true, "object.lock"),
            (only_hidden, false, "object.hide"),
        ] {
            s.execute("select.set", &json!({"ids": [id]})).unwrap();
            if group {
                s.execute("object.group", &json!({})).unwrap();
            }
            s.execute(cmd, &json!({})).unwrap();
        }
        let mut layer_text = |props: &[Value]| {
            let layer = s.execute("layer.new", &json!({})).unwrap()["id"].as_u64().unwrap();
            let id = text(&mut s, 140, "Source Serif 4");
            for p in props {
                let mut p = p.clone();
                p["id"] = json!(layer);
                s.execute("layer.setProps", &p).unwrap();
            }
            id
        };
        layer_text(&[json!({"visible": false})]);
        layer_text(&[json!({"locked": true})]);
        // Template on locks the layer; unlocking it makes its text selectable again.
        let template = layer_text(&[json!({"template": true}), json!({"locked": false})]);
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 2);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(ids[0]), NodeId(template)]);
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 0);
        assert!(s.doc().unwrap().selection.objects.is_empty());
    }

    /// Select Text by Font with an artboard scope takes the text on the artboards, as All on
    /// Active Artboard does: overlapping one, or centered on it, a straddling one included.
    #[test]
    fn select_font_in_artboards() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        s.execute("artboard.new", &json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap();
        s.execute("artboard.new", &json!({"x": 600, "y": 0, "width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, x: i32| {
            NodeId(s.execute("text.create", &json!({"x": x, "y": 50, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap())
        };
        let first = text(&mut s, 10);
        let straddling = text(&mut s, 180);
        let second = text(&mut s, 350);
        let third = text(&mut s, 650);
        let _off = text(&mut s, 1000);
        let select = |s: &mut Session, scope: Value| {
            s.execute("select.font", &json!({"family": "Source Serif 4", "scope": scope})).unwrap();
            s.doc().unwrap().selection.objects.clone()
        };
        assert_eq!(select(&mut s, json!({"artboards": [0]})), [first, straddling]);
        assert_eq!(select(&mut s, json!({"artboards": [1, 2]})), [second, third]);
        assert_eq!(select(&mut s, json!("document")).len(), 5);
        // The same objects All on Active Artboard takes.
        s.execute("select.allOnArtboard", &json!({"artboard": 0})).unwrap();
        assert_eq!(s.doc().unwrap().selection.objects, [first, straddling]);
        // Hidden text stays out.
        s.execute("select.set", &json!({"ids": [third.0]})).unwrap();
        s.execute("object.hide", &json!({})).unwrap();
        assert_eq!(select(&mut s, json!({"artboards": [1, 2]})), [second]);
        for bad in [json!({"artboards": [3]}), json!({"artboards": []}), json!({"artboards": ["x"]}), json!({"pages": [0]}), json!("all"), json!(7)] {
            assert!(s.execute("select.font", &json!({"family": "Source Serif 4", "scope": bad})).is_err(), "{bad}");
        }
    }

    /// Select Text by Font refuses a `scope.artboards` entry that is not a whole number, naming the
    /// parameter, before it looks at the artboards, and leaves the selection as it was; a whole
    /// number past the last artboard is `no such artboard`.
    #[test]
    fn select_font_refuses_artboards_that_are_not_whole_numbers() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        s.execute("artboard.new", &json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, x: i32| {
            NodeId(s.execute("text.create", &json!({"x": x, "y": 50, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap())
        };
        let first = text(&mut s, 10);
        let second = text(&mut s, 350);
        let run =
            |s: &mut Session, artboards: Value| s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"artboards": artboards}}));
        let malformed = "invalid parameters for `select.font`: `scope.artboards` must contain whole numbers";
        for (artboards, want) in [
            (json!(["1"]), malformed),
            (json!([-1]), malformed),
            (json!([1.5]), malformed),
            (json!([true]), malformed),
            (json!([null]), malformed),
            (json!([9, "1"]), malformed),
            (json!([9]), "no such artboard"),
            (json!([1, 9]), "no such artboard"),
        ] {
            s.execute("select.set", &json!({"ids": [first.0]})).unwrap();
            assert_eq!(run(&mut s, artboards.clone()).unwrap_err().to_string(), want, "{artboards}");
            assert_eq!(s.doc().unwrap().selection.objects, [first], "{artboards}");
        }
        run(&mut s, json!([1, 1])).unwrap();
        assert_eq!(s.doc().unwrap().selection.objects, [second]);
    }

    /// Select Text by Font with a layer scope takes the text in the layers, their sublayers
    /// included, and still leaves out hidden and locked text.
    #[test]
    fn select_font_in_layers() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, y: i32| {
            NodeId(s.execute("text.create", &json!({"x": 10, "y": y, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap())
        };
        let first_layer = s.doc().unwrap().doc.layers[0].id;
        let a = text(&mut s, 20);
        let second_layer = s.execute("layer.new", &json!({})).unwrap()["id"].as_u64().unwrap();
        let b = text(&mut s, 40);
        let sub = s.execute("layer.newSublayer", &json!({"parent": second_layer})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.setCurrent", &json!({"id": sub})).unwrap();
        let in_sub = text(&mut s, 60);
        let locked = text(&mut s, 80);
        s.execute("select.set", &json!({"ids": [locked.0]})).unwrap();
        s.execute("object.lock", &json!({})).unwrap();
        let select = |s: &mut Session, layers: Value| {
            s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"layers": layers}})).unwrap();
            let mut v = s.doc().unwrap().selection.objects.clone();
            v.sort();
            v
        };
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.ancestry(in_sub).unwrap()[1], NodeId(sub), "the text is in the sublayer");
        assert_eq!(select(&mut s, json!([first_layer.0])), [a]);
        assert_eq!(select(&mut s, json!([second_layer])), [b, in_sub]);
        assert_eq!(select(&mut s, json!([sub])), [in_sub]);
        assert_eq!(select(&mut s, json!([first_layer.0, sub])), [a, in_sub]);
        // Not a layer: an error, the selection as it was.
        assert!(s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"layers": [a.0]}})).is_err());
        assert!(s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"layers": [u64::MAX]}})).is_err());
        assert_eq!(s.doc().unwrap().selection.objects.len(), 2);
    }

    /// A symbol instance whose art uses the font is selected when the instance is in scope.
    #[test]
    fn select_font_scope_takes_symbol_instances_in_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        s.execute("artboard.new", &json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap();
        let id = s.execute("text.create", &json!({"x": 10, "y": 50, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [id]})).unwrap();
        let instance = s.doc().unwrap().selection.objects[0];
        let select = |s: &mut Session, i: u64| {
            s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"artboards": [i]}})).unwrap()["count"].clone()
        };
        assert_eq!(select(&mut s, 0), 1);
        assert_eq!(s.doc().unwrap().selection.objects, [instance]);
        assert_eq!(select(&mut s, 1), 0);
    }

    /// Replace Font leaves hidden and locked text in its font, and text inside a hidden or locked
    /// group or layer, and says so. Text on a visible, unlocked template layer is changed.
    #[test]
    fn replace_font_skips_hidden_and_locked_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, y: i32| {
            s.execute("text.create", &json!({"x": 10, "y": y, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap()
        };
        let mut ids = vec![];
        for y in [20, 40, 60, 80, 100] {
            ids.push(text(&mut s, y));
        }
        for (id, group, cmd) in
            [(ids[1], false, "object.hide"), (ids[2], false, "object.lock"), (ids[3], true, "object.hide"), (ids[4], true, "object.lock")]
        {
            s.execute("select.set", &json!({"ids": [id]})).unwrap();
            if group {
                s.execute("object.group", &json!({})).unwrap();
            }
            s.execute(cmd, &json!({})).unwrap();
        }
        let mut layer_text = |props: &[Value]| {
            let layer = s.execute("layer.new", &json!({})).unwrap()["id"].as_u64().unwrap();
            let id = text(&mut s, 140);
            for p in props {
                let mut p = p.clone();
                p["id"] = json!(layer);
                s.execute("layer.setProps", &p).unwrap();
            }
            id
        };
        ids.push(layer_text(&[json!({"visible": false})]));
        ids.push(layer_text(&[json!({"locked": true})]));
        // Template on locks the layer; unlocking it makes its text editable again.
        let template = layer_text(&[json!({"template": true}), json!({"locked": false})]);
        let family = |s: &Session, id: u64| text_family(s, id);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r["runs"], 2, "{r}");
        assert_eq!(r["skipped"], 6, "{r}");
        assert_eq!(r["warning"], REPLACE_SKIPPED, "{r}");
        assert_eq!(family(&s, ids[0]), "Source Sans 3");
        assert_eq!(family(&s, template), "Source Sans 3");
        for id in &ids[1..] {
            assert_eq!(family(&s, *id), "Source Serif 4", "object {id}");
        }
        // The font stays in the document's list while the skipped text uses it.
        let fams: Vec<String> =
            s.execute("text.fonts", &json!({})).unwrap().as_array().unwrap().iter().map(|f| f["family"].as_str().unwrap().to_string()).collect();
        assert_eq!(fams, ["Source Sans 3", "Source Serif 4"]);
        // Only skipped text left: nothing changes, and the warning says why.
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!((r["runs"].clone(), r["skipped"].clone(), r["warning"].clone()), (json!(0), json!(6), json!(REPLACE_SKIPPED)), "{r}");
        // A plain replacement carries no warning.
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}})).unwrap();
        assert_eq!(r, json!({"runs": 2}));
    }

    /// Replace Font adds no undo step when no run changes: only locked text uses the font, no text
    /// uses it, or the text is already set in the new font and style.
    #[test]
    fn replace_font_that_changes_nothing_adds_no_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let serif = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        let sans = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "Sans", "font": "Source Sans 3"})).unwrap()["id"].as_u64().unwrap();
        s.execute("select.set", &json!({"ids": [serif]})).unwrap();
        s.execute("object.lock", &json!({})).unwrap();
        let steps = |s: &Session| s.doc().unwrap().history.undo.len();
        let before = steps(&s);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r, json!({"runs": 0, "skipped": 1, "warning": REPLACE_SKIPPED}));
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Nothing Uses This"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r, json!({"runs": 0}));
        let style = text(&s.doc().unwrap().doc, NodeId(sans)).unwrap().runs[0].style.font_style.clone();
        let r =
            s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Source Sans 3", "style": style}})).unwrap();
        assert_eq!(r, json!({"runs": 0}));
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r, json!({"runs": 0}));
        assert_eq!(steps(&s), before);
        // A change is still one step.
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(steps(&s), before + 1);
        assert_eq!(text_family(&s, sans), "Inter");
    }

    /// Change and Change All add no undo step when the type in a symbol's art already has the new
    /// font, and a change to that type is still one step.
    #[test]
    fn replace_font_in_symbols_that_changes_nothing_adds_no_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let id = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Sans", "font": "Source Sans 3"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [id]})).unwrap();
        let mut on_layers = 0;
        s.doc().unwrap().doc.walk(|n| on_layers += usize::from(matches!(n.kind, NodeKind::Text(_))));
        assert_eq!(on_layers, 0, "the type is only in the symbol");
        let family = |s: &Session| symbol_texts(&s.doc().unwrap().doc, None)[0].0.runs[0].style.font_family.clone();
        let style = symbol_texts(&s.doc().unwrap().doc, None)[0].0.runs[0].style.font_style.clone();
        let steps = |s: &Session| s.doc().unwrap().history.undo.len();
        let before = steps(&s);
        // New Symbol selects the instance: Change (the selection) and Change All.
        for selection_only in [true, false] {
            for to in [json!({"family": "Source Sans 3"}), json!({"family": "Source Sans 3", "style": style})] {
                let p = json!({"from": {"family": "Source Sans 3"}, "to": to, "selectionOnly": selection_only});
                assert_eq!(s.execute("text.replaceFont", &p).unwrap(), json!({"runs": 0}), "{p}");
            }
        }
        assert_eq!(steps(&s), before);
        // A change is still one step, with the instance selected and without.
        let r =
            s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}, "selectionOnly": true})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(steps(&s), before + 1);
        assert_eq!(family(&s), "Inter");
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Inter"}, "to": {"family": "Source Serif 4"}})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(steps(&s), before + 2);
        assert_eq!(family(&s), "Source Serif 4");
    }

    /// The fonts of the symbols' art: Find Font lists them, and Change All replaces them, leaving
    /// hidden or locked type in the art as it is.
    #[test]
    fn find_font_reaches_the_type_in_symbols() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let mut ids = vec![];
        for y in [20, 40, 60] {
            ids.push(s.execute("text.create", &json!({"x": 10, "y": y, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].clone());
        }
        s.execute("symbol.new", &json!({"name": "Mark", "ids": ids})).unwrap();
        s.edit("Hide and lock", |d, _| {
            let art = Arc::make_mut(&mut d.symbols[0].art);
            let members = art.children_mut().unwrap();
            Arc::make_mut(&mut members[1]).visible = false;
            Arc::make_mut(&mut members[2]).locked = true;
            Ok(())
        })
        .unwrap();
        let mut on_layers = 0;
        s.doc().unwrap().doc.walk(|n| on_layers += usize::from(matches!(n.kind, NodeKind::Text(_))));
        assert_eq!(on_layers, 0, "the type is only in the symbol");
        let fonts = s.execute("text.fonts", &json!({})).unwrap();
        assert_eq!(
            (fonts[0]["family"].as_str(), fonts[0]["runs"].as_u64(), fonts[0]["objects"].as_u64()),
            (Some("Source Serif 4"), Some(3), Some(3)),
            "{fonts}"
        );
        // New Symbol selects the instance, which shows the symbol's type.
        assert_eq!(s.execute("text.fonts", &json!({"selectionOnly": true})).unwrap(), fonts);
        s.execute("select.set", &json!({"ids": []})).unwrap();
        assert_eq!(s.execute("text.fonts", &json!({"selectionOnly": true})).unwrap(), json!([]));
        // Find selects the symbol's instance, also when it is inside another symbol's instance.
        let mut instances = vec![];
        s.doc().unwrap().doc.walk(|n| {
            if matches!(n.kind, NodeKind::SymbolInstance { .. }) {
                instances.push(n.id);
            }
        });
        assert_eq!(instances.len(), 1);
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, instances);
        s.execute("symbol.new", &json!({"name": "Outer", "ids": [instances[0].0]})).unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        assert_ne!(s.doc().unwrap().selection.objects, instances);
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 0);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!((r["runs"].as_u64(), r["skipped"].as_u64()), (Some(1), Some(2)), "{r}");
        let family = |s: &Session| symbol_texts(&s.doc().unwrap().doc, None)[0].0.runs[0].style.font_family.clone();
        let families: Vec<String> = symbol_texts(&s.doc().unwrap().doc, None).iter().map(|(t, _)| t.runs[0].style.font_family.clone()).collect();
        assert_eq!(families, ["Source Sans 3", "Source Serif 4", "Source Serif 4"]);
        // Find leaves out instances whose symbol uses the font only in hidden or locked type.
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        // Only the selection: with nothing selected, the symbols' art stays as it is.
        let sans_to_inter = json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}, "selectionOnly": true});
        assert_eq!(s.execute("text.replaceFont", &sans_to_inter).unwrap(), json!({"runs": 0}));
        assert_eq!(family(&s), "Source Sans 3");
        // With the instance that Find selects, the selection's fonts and Change reach its symbols' type.
        assert_eq!(s.execute("select.font", &json!({"family": "Source Sans 3"})).unwrap()["count"], 1);
        let fonts = s.execute("text.fonts", &json!({"selectionOnly": true})).unwrap();
        let rows: Vec<(&str, u64)> = fonts.as_array().unwrap().iter().map(|f| (f["family"].as_str().unwrap(), f["runs"].as_u64().unwrap())).collect();
        assert_eq!(rows, [("Source Sans 3", 1), ("Source Serif 4", 2)]);
        assert_eq!(s.execute("text.replaceFont", &sans_to_inter).unwrap()["runs"].as_u64(), Some(1));
        assert_eq!(family(&s), "Inter");
        // While the symbol is edited, its type on the editing layer is counted once.
        s.execute("symbol.edit", &json!({"name": "Mark"})).unwrap();
        let fonts = s.execute("text.fonts", &json!({})).unwrap();
        let serif = fonts.as_array().unwrap().iter().find(|f| f["family"] == "Source Serif 4").unwrap();
        assert_eq!((serif["runs"].as_u64(), serif["objects"].as_u64()), (Some(2), Some(2)), "{fonts}");
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Inter"}, "to": {"family": "Source Serif 4"}})).unwrap();
        assert_eq!(r["runs"].as_u64(), Some(1), "{r}");
        s.execute("symbol.exitEditing", &json!({})).unwrap();
        // A selected locked instance: its symbols' fonts are listed, and Change leaves them, counted.
        let mut outer = vec![];
        s.doc().unwrap().doc.walk(|n| {
            if matches!(&n.kind, NodeKind::SymbolInstance { symbol, .. } if symbol == "Outer") {
                outer.push(n.id.0);
            }
        });
        assert_eq!(outer.len(), 1);
        s.execute("select.set", &json!({"ids": outer})).unwrap();
        s.execute("object.lock", &json!({})).unwrap();
        s.execute("select.set", &json!({"ids": outer})).unwrap();
        assert_eq!(s.execute("text.fonts", &json!({"selectionOnly": true})).unwrap()[0]["runs"], 3);
        let serif_to_sans = json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}, "selectionOnly": true});
        let r = s.execute("text.replaceFont", &serif_to_sans).unwrap();
        assert_eq!((r["runs"].as_u64(), r["skipped"].as_u64()), (Some(0), Some(3)), "{r}");
        // A hidden instance in a symbol's art does not bring its symbol into the selection's scope.
        s.execute("object.unlockAll", &json!({})).unwrap();
        s.edit("Hide the inner instance", |d, _| {
            let i = d.symbols.iter().position(|sym| sym.name == "Outer").unwrap();
            let art = Arc::make_mut(&mut d.symbols[i].art);
            match art.children_mut() {
                Some(members) => Arc::make_mut(&mut members[0]).visible = false,
                None => art.visible = false,
            }
            Ok(())
        })
        .unwrap();
        s.execute("select.set", &json!({"ids": outer})).unwrap();
        assert_eq!(s.execute("text.fonts", &json!({"selectionOnly": true})).unwrap(), json!([]));
        assert_eq!(s.execute("text.replaceFont", &serif_to_sans).unwrap(), json!({"runs": 0}));
    }

    /// Moves object `art` of the layers into the opacity mask of `owner` (a layer or an object).
    fn mask_with(s: &mut Session, owner: u64, art: u64) {
        s.edit("Mask", |d, _| {
            let art = d.remove(NodeId(art))?;
            d.node_mut(NodeId(owner)).unwrap().extras_mut().mask = Some(Box::new(vectorcraft_doc::OpacityMask::new((*art).clone(), true)));
            Ok(())
        })
        .unwrap();
    }

    /// The font families of the first runs of the text in the opacity mask of `owner`.
    fn mask_families(s: &Session, owner: u64) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        mask_texts(d, &[(NodeId(owner), true)]).iter().map(|(_, t, _)| t.runs[0].style.font_family.clone()).collect()
    }

    /// The font families of the first runs of the text in the art of pattern `name`.
    fn pattern_families(s: &Session, name: &str) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        let mut out = vec![];
        for art in &d.pattern(name).unwrap().art {
            art_texts(art, true, &mut out);
        }
        out.iter().map(|(_, t, _)| t.runs[0].style.font_family.clone()).collect()
    }

    /// The rows of `text.fonts` with `p`: family, runs and objects.
    fn font_rows(s: &mut Session, p: Value) -> Vec<(String, u64, u64)> {
        let fonts = s.execute("text.fonts", &p).unwrap();
        fonts
            .as_array()
            .unwrap()
            .iter()
            .map(|f| (f["family"].as_str().unwrap().to_string(), f["runs"].as_u64().unwrap(), f["objects"].as_u64().unwrap()))
            .collect()
    }

    /// Find Font lists, selects and changes the type in opacity masks: on objects, on a layer,
    /// disabled and inside the art of another mask. The type in the mask of a locked object is
    /// listed and left in its font; Find selects the objects whose mask holds the type.
    #[test]
    fn find_font_reaches_the_type_in_opacity_masks() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let text = |s: &mut Session, y: i32| {
            s.execute("text.create", &json!({"x": 10, "y": y, "text": "Serif", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap()
        };
        let rect = |s: &mut Session, y: i32| {
            s.execute("shape.rectangle", &json!({"x": 0, "y": y, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap()
        };
        let mut owners = vec![];
        for y in [20, 50, 80] {
            let owner = rect(&mut s, y);
            let t = text(&mut s, y);
            mask_with(&mut s, owner, t);
            owners.push(owner);
        }
        let (open, locked, disabled) = (owners[0], owners[1], owners[2]);
        s.execute("select.set", &json!({"ids": [locked]})).unwrap();
        s.execute("object.lock", &json!({})).unwrap();
        s.execute("select.set", &json!({"ids": [disabled]})).unwrap();
        s.execute("transparency.disableOpacityMask", &json!({})).unwrap();
        // A mask whose art is an object with a mask of its own, and a layer's mask.
        let nested = rect(&mut s, 110);
        let inner = rect(&mut s, 110);
        let t = text(&mut s, 110);
        mask_with(&mut s, inner, t);
        mask_with(&mut s, nested, inner);
        let layer = s.doc().unwrap().doc.layers[0].id.0;
        let t = text(&mut s, 140);
        mask_with(&mut s, layer, t);
        let mut on_layers = 0;
        s.doc().unwrap().doc.walk(|n| on_layers += usize::from(matches!(n.kind, NodeKind::Text(_))));
        assert_eq!(on_layers, 0, "the type is only in masks");
        assert_eq!(font_rows(&mut s, json!({})), [("Source Serif 4".to_string(), 5, 5)]);
        s.execute("select.set", &json!({"ids": [open]})).unwrap();
        assert_eq!(font_rows(&mut s, json!({"selectionOnly": true})), [("Source Serif 4".to_string(), 1, 1)]);
        // Find selects the objects whose mask holds the type, not the locked one or the layer.
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 3);
        let mut selected = s.doc().unwrap().selection.objects.clone();
        selected.sort();
        assert_eq!(selected, [NodeId(open), NodeId(disabled), NodeId(nested)]);
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4", "scope": {"artboards": [0]}})).unwrap()["count"], 3);
        // Change All: one undo step, the locked object's mask left in its font and counted.
        let steps = |s: &Session| s.doc().unwrap().history.undo.len();
        let before = steps(&s);
        let serif_to_sans = json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}});
        let r = s.execute("text.replaceFont", &serif_to_sans).unwrap();
        assert_eq!((r["runs"].as_u64(), r["skipped"].as_u64()), (Some(4), Some(1)), "{r}");
        assert_eq!(steps(&s), before + 1);
        for owner in [open, disabled, nested, layer] {
            assert_eq!(mask_families(&s, owner), ["Source Sans 3"], "the mask of {owner}");
        }
        assert_eq!(mask_families(&s, locked), ["Source Serif 4"]);
        let r = s.execute("text.replaceFont", &serif_to_sans).unwrap();
        assert_eq!(r, json!({"runs": 0, "skipped": 1, "warning": REPLACE_SKIPPED}));
        assert_eq!(steps(&s), before + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        for owner in [open, disabled, nested, layer] {
            assert_eq!(mask_families(&s, owner), ["Source Serif 4"], "the mask of {owner} after Undo");
        }
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(mask_families(&s, nested), ["Source Sans 3"]);
        // While a mask is edited, its type on the editing layer is counted and changed once.
        s.execute("transparency.editOpacityMask", &json!({"id": open})).unwrap();
        assert_eq!(font_rows(&mut s, json!({})), [("Source Sans 3".to_string(), 4, 4), ("Source Serif 4".to_string(), 1, 1)]);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}})).unwrap();
        assert_eq!(r["runs"].as_u64(), Some(4), "{r}");
        let families: Vec<String> = used_fonts(&s.doc().unwrap().doc).into_iter().map(|(family, ..)| family).collect();
        assert_eq!(families, ["Inter", "Source Serif 4"], "the edited mask is written back after each edit");
        s.execute("transparency.stopEditingOpacityMask", &json!({})).unwrap();
        assert_eq!(mask_families(&s, open), ["Inter"]);
    }

    /// Find Font lists the type in pattern swatches once, also when nothing paints with them;
    /// Find selects the objects the pattern paints, and Change changes the pattern's art once for
    /// every object it paints. While a pattern is edited, its type is taken from the editing layer.
    #[test]
    fn find_font_reaches_the_type_in_patterns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let pattern = |s: &mut Session, name: &str, font: &str| {
            let t = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Ab", "font": font})).unwrap()["id"].as_u64().unwrap();
            s.execute("object.pattern.make", &json!({"ids": [t], "name": name, "edit": false})).unwrap();
            s.execute("select.set", &json!({"ids": [t]})).unwrap();
            s.execute("edit.clear", &json!({})).unwrap();
        };
        pattern(&mut s, "Dots", "Source Serif 4");
        pattern(&mut s, "Unused", "Inter");
        let mut on_layers = 0;
        s.doc().unwrap().doc.walk(|n| on_layers += usize::from(matches!(n.kind, NodeKind::Text(_))));
        assert_eq!(on_layers, 0, "the type is only in patterns");
        let all = [("Inter".to_string(), 1, 1), ("Source Serif 4".to_string(), 1, 1)];
        assert_eq!(font_rows(&mut s, json!({})), all);
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        let mut painted = vec![];
        for y in [20, 60] {
            painted.push(s.execute("shape.rectangle", &json!({"x": 0, "y": y, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("paint.setFill", &json!({"swatch": "Dots", "ids": painted})).unwrap();
        assert_eq!(font_rows(&mut s, json!({})), all, "a pattern's type counts once");
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 2);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(painted[0]), NodeId(painted[1])]);
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 0);
        // Only the selection: the patterns the selected objects paint with.
        s.execute("select.set", &json!({"ids": [painted[0]]})).unwrap();
        assert_eq!(font_rows(&mut s, json!({"selectionOnly": true})), [("Source Serif 4".to_string(), 1, 1)]);
        let steps = |s: &Session| s.doc().unwrap().history.undo.len();
        let before = steps(&s);
        let r = s
            .execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}, "selectionOnly": true}))
            .unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(steps(&s), before + 1);
        assert_eq!(pattern_families(&s, "Dots"), ["Source Sans 3"]);
        assert_eq!(pattern_families(&s, "Unused"), ["Inter"]);
        // No run changes: no undo step.
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Source Sans 3"}})).unwrap();
        assert_eq!(r, json!({"runs": 0}));
        assert_eq!(steps(&s), before + 1);
        // Change All reaches the swatch nothing paints with.
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Inter"}, "to": {"family": "Source Serif 4"}})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(pattern_families(&s, "Unused"), ["Source Serif 4"]);
        // A pattern in a hidden fill doesn't show: Find doesn't select the object for its type.
        let hidden = s.execute("shape.rectangle", &json!({"x": 100, "y": 20, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        s.execute("paint.setFill", &json!({"swatch": "Unused", "ids": [hidden]})).unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        s.edit("Hide the fill", |d, _| {
            for it in d.node_mut(NodeId(hidden)).unwrap().appearance.items.iter_mut() {
                if let AppearanceItem::Fill(f) = it {
                    f.visible = false;
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        // Nor does a pattern on a stroke of no width.
        s.execute("paint.setStroke", &json!({"swatch": "Unused", "ids": [hidden]})).unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        s.edit("Thin the stroke", |d, _| {
            for it in d.node_mut(NodeId(hidden)).unwrap().appearance.items.iter_mut() {
                if let AppearanceItem::Stroke(st) = it {
                    st.width = 0.0;
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        // A locked painted object: its pattern's type is listed and left in its font.
        s.execute("select.set", &json!({"ids": [painted[1]]})).unwrap();
        s.execute("object.lock", &json!({})).unwrap();
        s.execute("select.set", &json!({"ids": [painted[1]]})).unwrap();
        let r =
            s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}, "selectionOnly": true})).unwrap();
        assert_eq!((r["runs"].as_u64(), r["skipped"].as_u64()), (Some(0), Some(1)), "{r}");
        assert_eq!(s.execute("select.font", &json!({"family": "Source Sans 3"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(painted[0])]);
        // While the pattern is edited, its type on the editing layer is counted and changed once.
        s.execute("object.pattern.edit", &json!({"name": "Dots"})).unwrap();
        let rows = font_rows(&mut s, json!({}));
        assert_eq!(rows, [("Source Sans 3".to_string(), 1, 1), ("Source Serif 4".to_string(), 1, 1)]);
        let r = s.execute("text.replaceFont", &json!({"from": {"family": "Source Sans 3"}, "to": {"family": "Inter"}})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        let families: Vec<String> = used_fonts(&s.doc().unwrap().doc).into_iter().map(|(family, ..)| family).collect();
        assert_eq!(families, ["Inter", "Source Serif 4"], "the pattern's stored art is left out while it is edited");
        s.execute("object.pattern.done", &json!({})).unwrap();
        assert_eq!(pattern_families(&s, "Dots"), ["Inter"]);
    }

    /// A pattern whose art holds a symbol instance, painting objects inside and outside a symbol:
    /// Find Font lists each pattern's and symbol's type once and reaches the symbol's type through
    /// the pattern.
    #[test]
    fn find_font_reaches_symbols_through_patterns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let inter = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "In", "font": "Inter"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [inter]})).unwrap();
        let instance = s.doc().unwrap().selection.objects[0].0;
        let serif = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "Se", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        let tile = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 50, "height": 80})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [tile, serif, instance], "name": "Loop", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [tile, serif, instance]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        // Another object paints with the pattern too: its type is still read once.
        let other = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        s.execute("paint.setFill", &json!({"swatch": "Loop", "ids": [other]})).unwrap();
        s.execute("symbol.new", &json!({"name": "Outer", "ids": [other]})).unwrap();
        let outer = s.doc().unwrap().selection.objects[0];
        let painted = s.execute("shape.rectangle", &json!({"x": 0, "y": 100, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        s.execute("paint.setFill", &json!({"swatch": "Loop", "ids": [painted]})).unwrap();
        let both = [("Inter".to_string(), 1, 1), ("Source Serif 4".to_string(), 1, 1)];
        assert_eq!(font_rows(&mut s, json!({})), both);
        s.execute("select.set", &json!({"ids": [painted]})).unwrap();
        assert_eq!(font_rows(&mut s, json!({"selectionOnly": true})), both);
        // Find reaches the symbol's type through the pattern, and through a symbol whose art paints
        // with the pattern.
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 2);
        assert_eq!(s.doc().unwrap().selection.objects, [outer, NodeId(painted)]);
        s.execute("select.set", &json!({"ids": [painted]})).unwrap();
        let r =
            s.execute("text.replaceFont", &json!({"from": {"family": "Inter"}, "to": {"family": "Source Sans 3"}, "selectionOnly": true})).unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(symbol_texts(&s.doc().unwrap().doc, None)[0].0.runs[0].style.font_family, "Source Sans 3");
    }

    /// A pattern in a fill whose opacity is 0 paints nothing: Find doesn't select the object for
    /// the pattern's type, a selection-only Change leaves that type in its font, and Print doesn't
    /// count its font.
    #[test]
    fn find_font_skips_patterns_at_an_opacity_of_0() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let t = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Ab", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [t], "name": "Dots", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [t]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let painted = s.execute("shape.rectangle", &json!({"x": 0, "y": 20, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        s.execute("paint.setFill", &json!({"swatch": "Dots", "ids": [painted]})).unwrap();
        let printed = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            printed_type(d, &d.layers, &[Rect::new(-1000.0, -1000.0, 1000.0, 1000.0)]).0.into_iter().map(|(family, ..)| family).collect::<Vec<_>>()
        };
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        assert_eq!(printed(&s), ["Source Serif 4"]);
        s.edit("Clear the fill", |d, _| {
            for it in d.node_mut(NodeId(painted)).unwrap().appearance.items.iter_mut() {
                if let AppearanceItem::Fill(f) = it {
                    f.opacity = 0.0;
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        assert!(printed(&s).is_empty(), "{:?}", printed(&s));
        s.execute("select.set", &json!({"ids": [painted]})).unwrap();
        let r = s
            .execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}, "selectionOnly": true}))
            .unwrap();
        assert_eq!(r, json!({"runs": 0}));
        assert_eq!(pattern_families(&s, "Dots"), ["Source Serif 4"]);
    }

    /// Characters of area type that don't fit its frame paint nothing: their pattern's type isn't
    /// found through them until they are drawn.
    #[test]
    fn find_font_skips_patterns_of_overset_characters() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let t = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Ab", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [t], "name": "Dots", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [t]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let area = s
            .execute(
                "text.create",
                &json!({"x": 10, "y": 60, "text": "A\nB", "font": "Source Sans 3", "size": 20, "area": {"width": 100, "height": 40}}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("text.setRangeStyle", &json!({"id": area, "start": 2, "end": 3, "font": "Inter"})).unwrap();
        let paint_run = |s: &mut Session, letter: &'static str| {
            s.edit("Paint a run with the pattern", |d, _| {
                if let Some(NodeKind::Text(t)) = d.node_mut(NodeId(area)).map(|n| &mut n.kind) {
                    for r in t.runs.iter_mut().filter(|r| r.text.contains(letter)) {
                        r.style.fill = Paint::Pattern { pattern: "Dots".into(), xf: Default::default() };
                    }
                }
                Ok(())
            })
            .unwrap();
        };
        paint_run(&mut s, "B");
        let laid = vectorcraft_text::layout(vectorcraft_text::FontDb::global(), text(&s.doc().unwrap().doc, NodeId(area)).unwrap());
        assert!(laid.overflow, "the second line doesn't fit the frame");
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 0);
        paint_run(&mut s, "A");
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
    }

    /// An inline graphic that doesn't fit its area type draws nothing, and neither does an inline
    /// graphic named on a run of other characters: Find doesn't select the text for its symbol.
    #[test]
    fn find_font_skips_undrawn_inline_graphics() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let t = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Ab", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [t], "name": "Dots", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [t]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let mark = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Se", "font": "Inter"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [mark]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let area = s
            .execute(
                "text.create",
                &json!({"x": 10, "y": 60, "text": "A\nB", "font": "Source Sans 3", "size": 20, "area": {"width": 100, "height": 40}}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("text.insertInline", &json!({"id": area, "at": 3, "symbol": "Mark"})).unwrap();
        let laid = vectorcraft_text::layout(vectorcraft_text::FontDb::global(), text(&s.doc().unwrap().doc, NodeId(area)).unwrap());
        assert!(laid.overflow && laid.inlines.is_empty(), "the inline graphic doesn't fit the frame");
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 0);
        let point = s.execute("text.create", &json!({"x": 10, "y": 140, "text": "Hi", "font": "Source Sans 3"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insertInline", &json!({"id": point, "at": 0, "symbol": "Mark"})).unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(point)]);
        // A run that names an inline graphic but holds other characters is laid out as those
        // characters: its fill paints them, and it draws no symbol.
        let plain = s.execute("text.create", &json!({"x": 10, "y": 180, "text": "Ok", "font": "Source Sans 3"})).unwrap()["id"].as_u64().unwrap();
        let art = text(&s.doc().unwrap().doc, NodeId(point)).unwrap().runs.iter().find_map(|r| r.inline.clone()).unwrap();
        s.edit("Name an inline graphic on plain characters", |d, _| {
            if let Some(NodeKind::Text(t)) = d.node_mut(NodeId(plain)).map(|n| &mut n.kind) {
                for r in &mut t.runs {
                    r.inline = Some(art.clone());
                    r.style.fill = Paint::Pattern { pattern: "Dots".into(), xf: Default::default() };
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(plain)]);
        assert_eq!(s.execute("select.font", &json!({"family": "Inter"})).unwrap()["count"], 1);
        assert_eq!(s.doc().unwrap().selection.objects, [NodeId(point)]);
    }

    /// The characters of an inline graphic draw no glyph: their pattern fill paints only their
    /// underline, strikethrough or ruby reading. Without one, Find doesn't select the text for the
    /// pattern's type and Print doesn't count its font.
    #[test]
    fn find_font_skips_patterns_of_undecorated_inline_graphics() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let t = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Ab", "font": "Source Serif 4"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [t], "name": "Dots", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [t]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let mark = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [mark]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let point = s.execute("text.create", &json!({"x": 10, "y": 100, "text": "Hi", "font": "Source Sans 3"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insertInline", &json!({"id": point, "at": 1, "symbol": "Mark"})).unwrap();
        let style = |s: &mut Session, f: &dyn Fn(&mut TextObject)| {
            s.edit("Style the inline graphic", |d, _| {
                if let Some(NodeKind::Text(t)) = d.node_mut(NodeId(point)).map(|n| &mut n.kind) {
                    f(t);
                }
                Ok(())
            })
            .unwrap();
        };
        let found = |s: &mut Session| s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"].as_u64();
        let printed = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            printed_type(d, &d.layers, &[Rect::new(-1000.0, -1000.0, 1000.0, 1000.0)]).0.into_iter().map(|(family, ..)| family).collect::<Vec<_>>()
        };
        style(&mut s, &|t| {
            for r in t.runs.iter_mut().filter(|r| r.inline.is_some()) {
                r.style.fill = Paint::Pattern { pattern: "Dots".into(), xf: Default::default() };
            }
        });
        assert_eq!(found(&mut s), Some(0));
        assert_eq!(printed(&s), ["Source Sans 3"]);
        // An underline paints with the pattern.
        style(&mut s, &|t| t.runs.iter_mut().filter(|r| r.inline.is_some()).for_each(|r| r.style.underline = true));
        assert_eq!(found(&mut s), Some(1));
        assert_eq!(printed(&s), ["Source Sans 3", "Source Serif 4"]);
        // Vertical type draws no underline.
        style(&mut s, &|t| t.vertical = true);
        assert_eq!(found(&mut s), Some(0));
        // A ruby reading that starts over the character before the inline graphic draws with that
        // character's paint.
        style(&mut s, &|t| {
            assert!(t.runs[1].inline.is_some(), "the inline graphic is the second run");
            t.ruby.push(vectorcraft_doc::RubySpan {
                start: 0,
                end: t.runs[0].text.len() + t.runs[1].text.len(),
                text: "x".into(),
                position: Default::default(),
                align: Default::default(),
                size_percent: 50.0,
                overhang: true,
            });
        });
        assert_eq!(found(&mut s), Some(0));
        // A ruby reading that starts over the inline graphic paints with the pattern.
        style(&mut s, &|t| t.ruby[0].start = t.runs[0].text.len());
        assert_eq!(found(&mut s), Some(1));
    }

    /// Text whose inline graphic draws a symbol shows the symbol's type: Find selects that text
    /// and the objects painted with a pattern whose art holds it, and a selection-only Change
    /// changes the symbol's type.
    #[test]
    fn find_font_reaches_symbols_through_inline_graphics() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let serif = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Se", "font": "Source Serif 4"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [serif]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let inline = |s: &mut Session, y: i32| {
            let id = s.execute("text.create", &json!({"x": 10, "y": y, "text": "In", "font": "Inter"})).unwrap()["id"].as_u64().unwrap();
            s.execute("text.insertInline", &json!({"id": id, "at": 0, "symbol": "Mark"})).unwrap();
            id
        };
        let listed = inline(&mut s, 60);
        let tiled = inline(&mut s, 100);
        s.execute("object.pattern.make", &json!({"ids": [tiled], "name": "Loop", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [tiled]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let painted = s.execute("shape.rectangle", &json!({"x": 0, "y": 140, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        s.execute("paint.setFill", &json!({"swatch": "Loop", "ids": [painted]})).unwrap();
        let mut instances = 0;
        s.doc().unwrap().doc.walk(|n| instances += usize::from(matches!(n.kind, NodeKind::SymbolInstance { .. })));
        assert_eq!(instances, 0, "the symbol is drawn only by inline graphics");
        assert_eq!(s.execute("select.font", &json!({"family": "Source Serif 4"})).unwrap()["count"], 2);
        let mut selected = s.doc().unwrap().selection.objects.clone();
        selected.sort();
        assert_eq!(selected, [NodeId(listed), NodeId(painted)]);
        s.execute("select.set", &json!({"ids": [painted]})).unwrap();
        let rows = font_rows(&mut s, json!({"selectionOnly": true}));
        assert_eq!(rows, [("Inter".to_string(), 2, 1), ("Source Serif 4".to_string(), 1, 1)]);
        let r = s
            .execute("text.replaceFont", &json!({"from": {"family": "Source Serif 4"}, "to": {"family": "Source Sans 3"}, "selectionOnly": true}))
            .unwrap();
        assert_eq!(r, json!({"runs": 1}));
        assert_eq!(symbol_texts(&s.doc().unwrap().doc, None)[0].0.runs[0].style.font_family, "Source Sans 3");
    }

    /// Refresh Font List lays out again the type in opacity masks and in the art of symbols and
    /// patterns, as it does the type on the layers, and the inline graphics of the type on the
    /// layers follow the symbols' type as laid out again.
    #[test]
    fn rescanning_fonts_refreshes_the_bounds_of_type_in_art() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let owner = s.execute("shape.rectangle", &json!({"x": 0, "y": 20, "width": 50, "height": 20})).unwrap()["id"].as_u64().unwrap();
        let masked = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Mask", "font": "Inter"})).unwrap()["id"].as_u64().unwrap();
        mask_with(&mut s, owner, masked);
        let tiled = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "Tile", "font": "Inter"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.pattern.make", &json!({"ids": [tiled], "name": "Dots", "edit": false})).unwrap();
        s.execute("select.set", &json!({"ids": [tiled]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let stale = Rect::new(0.0, 0.0, 1.0, 1.0);
        s.edit("Make the bounds stale", |d, _| {
            edit_art_texts_of(d, &|_| true, &mut |t| t.cached_bounds = Some(stale));
            Ok(())
        })
        .unwrap();
        let bounds = |s: &Session| art_texts_of(&s.doc().unwrap().doc).iter().map(|(_, t, _)| t.cached_bounds).collect::<Vec<_>>();
        assert_eq!(bounds(&s), [Some(stale), Some(stale)]);
        s.execute("text.rescanFonts", &json!({})).unwrap();
        let after = bounds(&s);
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|b| b.is_some_and(|b| b != stale && b.width() > 1.0)), "{after:?}");
        let marked = s.execute("text.create", &json!({"x": 10, "y": 100, "text": "Se", "font": "Inter"})).unwrap()["id"].clone();
        s.execute("symbol.new", &json!({"name": "Mark", "ids": [marked]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let line = s.execute("text.create", &json!({"x": 10, "y": 140, "text": "In", "font": "Inter"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insertInline", &json!({"id": line, "at": 0, "symbol": "Mark"})).unwrap();
        s.edit("Make the bounds stale", |d, _| {
            edit_art_texts_of(d, &|_| true, &mut |t| t.cached_bounds = Some(stale));
            d.resolve_inline_art();
            Ok(())
        })
        .unwrap();
        let resolved = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            matches!(d.inline_resolved(text(d, NodeId(line)).unwrap()), std::borrow::Cow::Borrowed(_))
        };
        assert!(resolved(&s), "the inline graphic took the stale bounds");
        s.execute("text.rescanFonts", &json!({})).unwrap();
        assert!(resolved(&s), "the inline graphic follows the symbol's type laid out again");
        // So does an inline graphic in the art of another symbol.
        let held = s.execute("text.create", &json!({"x": 10, "y": 180, "text": "Out", "font": "Inter"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insertInline", &json!({"id": held, "at": 0, "symbol": "Mark"})).unwrap();
        s.execute("symbol.new", &json!({"name": "Outer", "ids": [held]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        s.edit("Make the bounds stale", |d, _| {
            edit_art_texts_of(d, &|_| true, &mut |t| t.cached_bounds = Some(stale));
            Ok(())
        })
        .unwrap();
        let shrunk = s.doc().unwrap().doc.symbol_art_bounds("Mark");
        s.edit("Take the stale bounds", |d, _| {
            edit_art_texts_of(d, &|_| true, &mut |t| {
                for a in t.runs.iter_mut().filter_map(|r| r.inline.as_mut()) {
                    a.bounds = shrunk;
                }
            });
            Ok(())
        })
        .unwrap();
        let nested = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            art_texts_of(d).iter().flat_map(|(_, t, _)| t.runs.iter().filter_map(|r| r.inline.as_ref().map(|a| a.bounds))).collect::<Vec<_>>()
        };
        assert_eq!(nested(&s), [shrunk]);
        s.execute("text.rescanFonts", &json!({})).unwrap();
        let mark = s.doc().unwrap().doc.symbol_art_bounds("Mark");
        assert_ne!(mark, shrunk);
        assert_eq!(nested(&s), [mark], "the inline graphic in the art of Outer follows Mark's type laid out again");
    }

    /// The font family of text object `id`'s first run.
    fn text_family(s: &Session, id: u64) -> String {
        text(&s.doc().unwrap().doc, NodeId(id)).unwrap().runs[0].style.font_family.clone()
    }
}

#[cfg(test)]
mod open_tests {
    use super::*;

    #[test]
    fn list_says_how_each_font_resolved() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        // "Black Wide" is a style no Source Sans 3 has, bundled or installed, so it is always a
        // substitute (the installed family can hold a real Black).
        for (text, font, style) in
            [("Exact", "Source Sans 3", "Semibold"), ("Closest", "Source Sans 3", "Black Wide"), ("Gone", "No Such Font Family", "Regular")]
        {
            s.execute("text.create", &json!({"x": 10, "y": 20, "text": text, "font": font, "style": style})).unwrap();
        }
        let list = s.execute("text.fonts", &json!({})).unwrap();
        let rows: Vec<(String, String, String, String)> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f["style"].as_str().unwrap().into(),
                    f["status"].as_str().unwrap().into(),
                    f["resolved"]["family"].as_str().unwrap().into(),
                    f["resolved"]["style"].as_str().unwrap().into(),
                )
            })
            .collect();
        let row = |style: &str| rows.iter().find(|r| r.0 == style).cloned().unwrap();
        assert_eq!(row("Semibold").1, "exact");
        assert_eq!(row("Black Wide").1, "substitute", "{rows:?}");
        assert_eq!(row("Black Wide").2, "Source Sans 3");
        assert_eq!((row("Regular").1.as_str(), row("Regular").2.as_str()), ("missing", vectorcraft_text::FALLBACK_FAMILY));
        s.execute("text.create", &json!({"x": 10, "y": 90, "text": "Ab 雅楽", "font": "Inter"})).unwrap();
        let inter = s.execute("text.fonts", &json!({})).unwrap().as_array().unwrap().iter().find(|f| f["family"] == "Inter").cloned().unwrap();
        assert_eq!(inter["missingGlyphs"], 2, "雅 and 楽 come from a fallback font: {inter}");
    }

    #[test]
    fn export_warns_when_a_style_is_drawn_in_another_style() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Hi", "font": "Source Sans 3", "style": "Black Wide"})).unwrap();
        let out = s.execute("document.export", &json!({"format": "pdf"})).unwrap();
        let warnings = out["warnings"].to_string();
        assert!(warnings.contains("Source Sans 3 Black Wide was drawn in Source Sans 3"), "{out}");
    }

    #[test]
    fn setting_type_in_a_font_it_cant_draw_warns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let warning = |out: &Value| out["warning"].as_str().map(str::to_string);
        let made = s.execute("text.create", &json!({"x": 10, "y": 20, "text": "Hi", "font": "Source Sans 3", "style": "Black Wide"})).unwrap();
        assert!(warning(&made).is_some_and(|w| w.contains("Source Sans 3 Black Wide is drawn in Source Sans 3")), "{made}");
        let gone = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "Gone", "font": "No Such Font Family"})).unwrap();
        let w = warning(&gone).unwrap_or_default();
        assert!(w.contains("No Such Font Family") && w.contains(vectorcraft_text::FALLBACK_FAMILY), "{gone}");
        let plain = s.execute("text.create", &json!({"x": 10, "y": 100, "text": "Fine", "font": "Source Sans 3", "style": "Semibold"})).unwrap();
        assert_eq!(warning(&plain), None, "{plain}");
        let id = plain["id"].as_u64().unwrap();
        let set = s.execute("text.setStyle", &json!({"ids": [id], "style": "Black Wide"})).unwrap();
        assert!(warning(&set).is_some_and(|w| w.contains("Source Sans 3 Black Wide is drawn in Source Sans 3")), "{set}");
        let back = s.execute("text.setStyle", &json!({"ids": [id], "style": "Bold"})).unwrap();
        assert_eq!(warning(&back), None, "{back}");
        // Only the font the command set: the other objects' substitutes aren't its to report.
        let size = s.execute("text.setStyle", &json!({"ids": [id], "size": 30})).unwrap();
        assert_eq!(warning(&size), None, "{size}");
        // Only the characters the command styles: with "Fi" in Black Wide, styling "ne" doesn't warn.
        let first = s.execute("text.setRangeStyle", &json!({"id": id, "start": 0, "end": 2, "style": "Black Wide"})).unwrap();
        assert!(warning(&first).is_some_and(|w| w.contains("Source Sans 3 Black Wide is drawn in Source Sans 3")), "{first}");
        let rest = s.execute("text.setRangeStyle", &json!({"id": id, "start": 2, "end": 4, "font": "Source Sans 3"})).unwrap();
        assert_eq!(warning(&rest), None, "{rest}");
        let range = s.execute("text.setRangeStyle", &json!({"id": id, "start": 0, "end": 2, "font": "No Such Font Family"})).unwrap();
        assert!(warning(&range).is_some_and(|w| w.contains("No Such Font Family")), "{range}");
        let replaced = s
            .execute(
                "text.replaceFont",
                &json!({"from": {"family": "No Such Font Family"}, "to": {"family": "Source Sans 3", "style": "Black Wide"}}),
            )
            .unwrap();
        assert!(warning(&replaced).is_some_and(|w| w.contains("Source Sans 3 Black Wide is drawn in Source Sans 3")), "{replaced}");
        // Empty type: the font set is the one the next characters typed get.
        let empty = s.execute("text.create", &json!({"x": 10, "y": 140, "text": ""})).unwrap()["id"].as_u64().unwrap();
        let set = s.execute("text.setStyle", &json!({"ids": [empty], "style": "Black Wide"})).unwrap();
        assert!(warning(&set).is_some_and(|w| w.contains("Black Wide")), "{set}");
        let range = s.execute("text.setRangeStyle", &json!({"id": empty, "font": "No Such Font Family"})).unwrap();
        assert!(warning(&range).is_some_and(|w| w.contains("No Such Font Family")), "{range}");
    }

    #[test]
    fn opened_documents_have_exact_text_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 200})).unwrap();
        let id = s.execute("text.create", &json!({"x": 10, "y": 60, "text": "WIDE TRACKED", "size": 40})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.setStyle", &json!({"tracking": 400})).unwrap();
        let want = s.doc().unwrap().doc.node(NodeId(id)).unwrap().geometric_bounds().unwrap();
        // Save and reopen: the cache isn't in the file, yet the bounds must match.
        let bytes = vectorcraft_format::save(&s.doc().unwrap().doc, false);
        let reopened = vectorcraft_format::load(&bytes).unwrap();
        let mut t = Session::new();
        t.add_document(reopened, None);
        let got = t.doc().unwrap().doc.node(NodeId(id)).unwrap().geometric_bounds().unwrap();
        assert!((got.width() - want.width()).abs() < 1e-6, "{got:?} vs {want:?}");
    }
}

#[cfg(test)]
mod dirty_tests {
    use super::*;

    #[test]
    fn selection_never_marks_modified_and_undo_to_saved_is_clean() {
        let mut s = Session::new();
        s.add_document(Document::new(100.0, 100.0), None);
        let id = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
        s.doc_mut().unwrap().mark_saved();
        s.execute("select.none", &json!({})).unwrap();
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "selecting is not an edit");
        s.execute("object.move", &json!({"dx": 5, "dy": 0})).unwrap();
        assert!(s.doc().unwrap().is_dirty());
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "back to the saved state");
    }

    /// The walk Print and the exports make over 300 instances with drop shadows, among 2,000
    /// symbols, reads the symbol list once to find their symbols.
    #[test]
    fn printed_type_reads_the_symbol_list_once() {
        let mut d = Document::new(200.0, 200.0);
        for i in 0..2000 {
            let art = Node::path(
                d.alloc_id(),
                vectorcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 1.0, 1.0)),
                vectorcraft_doc::Appearance::basic(Paint::None, Paint::None, 0.0),
            );
            d.symbols.push(vectorcraft_doc::Symbol { dynamic: false, name: format!("Filler {i}"), art: Arc::new(art) });
        }
        let art = Node::path(
            d.alloc_id(),
            vectorcraft_geom::shapes::rectangle(Rect::new(-10.0, -10.0, 10.0, 10.0)),
            vectorcraft_doc::Appearance::basic(Paint::solid(vectorcraft_color::Color::BLACK), Paint::None, 0.0),
        );
        d.symbols.push(vectorcraft_doc::Symbol { dynamic: false, name: "Mark".into(), art: Arc::new(art) });
        let l = d.layers[0].id;
        for i in 0..300 {
            let xf = vectorcraft_geom::Affine::translate((f64::from(i % 20) * 10.0, f64::from(i / 20) * 10.0));
            let mut n = Node::new(d.alloc_id(), NodeKind::SymbolInstance { symbol: "Mark".into(), xf });
            n.appearance.effects.push(vectorcraft_doc::Effect {
                id: "stylize.dropShadow".into(),
                params: json!({"x": 1, "y": 1, "blur": 0}),
                visible: true,
            });
            d.insert(Some(l), usize::MAX, n).unwrap();
        }
        let before = vectorcraft_doc::symbols_read();
        printed_type(&d, &d.layers, &[Rect::new(0.0, 0.0, 100.0, 100.0)]);
        let read = vectorcraft_doc::symbols_read() - before;
        assert!(read <= d.symbols.len(), "{read} symbols read, {} in the document", d.symbols.len());
    }
}
