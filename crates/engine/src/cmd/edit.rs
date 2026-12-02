//! File (document-level) and Edit commands, plus document queries.

use crate::swatch_state::Delivery;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use craft_geom::{Affine, Point, Vec2};
use serde_json::{Value, json};
use vectorcraft_doc::{Document, Node, NodeId, NodeKind, RulerMode, SymbolBoxes, Unit};
use vectorcraft_tools::distort::perspective::{PerspectiveGrid, Plane};

use super::clipboard::SwatchChoices;
use super::{
    CommandSpec, Result, Session, always, bad, can_clear_history, can_redo, can_undo, check_numbers, checked_ids_param, clock_date, cmd, date_param,
    f64_req, finite_numbers, has_clipboard, has_doc, has_selection, has_selection_guides_or_artboard_tool, has_selection_or_guides, index, number_or,
    object_param, ok, point_param, str_param, switch_or, u64_req,
};
use crate::{Clipboard, EngineError, SourceLayer, inspect};

/// Register editing commands, including document-to-document artwork drops and their parameter contracts.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "file.new",
            "New…",
            ["File"],
            None,
            "{preset?: a name from file.newPresets (start from it; the other params change it), presetCategory?: a category of file.newPresets (preset names a preset of that category; default: a saved preset first, then the built-in ones; an unknown category, or one without preset, is an error), name?|title?: document name (default Untitled-N), width?: pt=612|\"210 mm\", height?: pt=792 (each more than 0 and at most 3,999,856 pt, as artboard.new takes them), units?: \"Pixels\"|\"Points\"|\"Picas\"|\"Inches\"|\"Millimeters\"|\"Centimeters\"|\"Feet\"|\"Yards\"|\"Meters\"|\"Feet & Inches\" (default: prefs unitsGeneral, as print presets; screen presets: Pixels), orientation?: \"portrait\"|\"landscape\" (swaps width and height to match), artboards?: n (a whole number, 1–1000), artboardLayout?: {layout?: \"gridByRow\"|\"gridByColumn\"|\"row\"|\"column\", columns?: n (a whole number, 1–1000; default: all in one row), rows?: n (a whole number, 1–1000; gridByColumn only, an error with another layout: that many rows, in place of columns; a preset keeps them until columns without rows or another layout is given), spacing?: pt=20, rightToLeft?: bool}, bleed?: pt|[top, bottom, left, right]|{top?, …} (0–72 pt), backgroundContents?: \"transparent\"|\"white\" (a white artboard background, not an object), colorMode?: \"rgb\"|\"cmyk\" (a CMYK document starts with CMYK swatches and stores the colours applied to it as CMYK), rasterEffectsPpi?: 72|150|300 (1–2400), previewMode?: \"default\"|\"pixel\"|\"overprint\" (overprint turns Overprint Preview on, pixel Pixel Preview in the app; default leaves both), alignNewObjectsToPixelGrid?: bool (Advanced Options › Align New Objects to Pixel Grid: paths drawn in the document are pixel-aligned; default on for the Mobile and Web presets, else off; document.setup changes it later), profile?: a category of file.newPresets|null (the New Document profile the document starts from, see file.newProfiles; default: a built-in preset's category, kept by the saved and Recent presets made from it; null or no preset: the defaults), created?: Unix seconds|null (File Info's created date; default now, recorded in the journal so a replay matches), size?: a preset's size label (a preset file.newPresets lists can be passed back; ignored)} → {index, previewMode, profile?: the profile applied, warnings?: [text] (a color profile the profile's file carries that can't be used), profileError?: {profile, reason} (its file is a link or a folder, could not be read, was larger than 64 MiB or is not a native document, or the request may not read the profiles folder, a reason that leaves out the folder's path: the document has the defaults)}; the size is remembered in file.newPresets' Recent",
            always,
            super::newdoc::file_new
        ),
        cmd!(
            "file.close",
            "Close",
            ["File"],
            Some("Cmd+W"),
            "{index?, discard?: bool (the app closes a modified document unsaved, without asking Save Changes, which the menu item and shortcut never skip)}",
            has_doc,
            file_close
        ),
        cmd!("document.activate", "Activate Document", [], None, "{index}", always, doc_activate),
        cmd!(
            "document.move",
            "Move Document",
            [],
            None,
            "{from?: index (default: the current document), to: index (0 = the first tab; past the last document = the last tab)} → {index}: moves the document to tab `to`, as dragging its tab along the tab strip does; the documents between shift by one, the order Window › Next/Previous Document steps through follows, and the current document stays the current one",
            has_doc,
            doc_move
        ),
        cmd!(
            "document.setSaved",
            "Set Saved State",
            [],
            None,
            "{index?: the document (default: the current one), saved: true or false} records the document as saved (true: Close asks nothing until the next edit) or as having unsaved changes (false), without saving it or adding an undo step; a document already in that state is left as it is",
            has_doc,
            doc_set_saved
        ),
        cmd!(query "document.inspect", "Inspect Document", [], None, "{depth?, childLimit?, ids?: [id…] (list just these nodes, of any level, in this order, under `nodes` in place of `layers`; an unknown id is an error; at most 10000), kind?: panel label such as Layer; Group; Path; Type or Image (exact, ignoring case; list every such node under `nodes`, each with `path`, its ancestor ids with the layer first, searching the subtrees of `ids` when given), limit?: at most this many entries of the list, offset?: entries skipped first (default 0; with `ids`, `kind`, `limit` or `offset` the reply adds `total`, the entries before paging)} → path (the document's file; null when automation read roots are in force and the file is outside them), layer tree (each node: id, name, kind, visible, locked, bounds, opacity (0–1) and opacityPct (0–100 %, the scale object.setProps takes) when below 1, blend when not Normal, fill, stroke and strokeWidth of objects and compound paths; a compound path's members have compoundMember: true instead of paint, which is the compound's; text with Ruby readings omitted by layout reports `rubyOmitted: true`), artboards, selection, history (the undo steps' labels, oldest first) and redo (the next first), historyStep (how many changes of the undo stack the document has seen: each step made, undone or redone, and each one a cancel drops, Clear History or a revert; it grows while the document is open, whatever old steps the history lets go, except that a failed script's rollback puts back its value from before; two readings tell how many changes came between them) (a sliced tree reports childCount); without the scope options the reply is the whole layer tree", has_doc, doc_inspect),
        cmd!(query "document.node", "Inspect Object", [], None, "{id, summary?: compact summary, depth?: child levels in the summary (default all), childLimit?: children shown per node (default all; a level that shows fewer reports childCount)} → one object", has_doc, doc_node),
        cmd!(query "document.find", "Find Objects", [], None, "{name?: substring of the Layers panel name, kind?: panel label such as Group; Path; Type or Image (exact), text?: substring of type content, within?: [x, y, width, height] (an object's geometric bounds inside this rectangle, edges included; document points as document.inspect's bounds; layers never match this or the size filters), intersects?: [x, y, width, height] (bounds touching or overlapping it), minWidth?, maxWidth?, minHeight?, maxHeight?: pt (the bounds' size), minThickness?, maxThickness?: pt (the smaller of the bounds' width and height), minArea?, maxArea?: pt² (the bounds' width × height), minAnchors?, maxAnchors?: anchor points of a path (a compound path's members together; other objects never match), select?: bool (also select the matches, leaving out hidden and locked ones, those inside another match, and a compound path's members unless the compound path is isolated; Select > Reselect repeats it), limit?: max matches listed (default 100, 0 counts only)} → {matches: [{id, name, kind, path}], total, selected (with select: the count selected)}; at least one filter, all of them matching", has_doc, doc_find),
        cmd!(
            query "document.compare",
            "Compare with Image",
            [],
            None,
            "{path: an image file (PNG, JPEG, WebP, TIFF or BMP), artboard?: index=0, background?: \"#rrggbb\"=\"#ffffff\" (the render and the image are both flattened on it), threshold?: 0.08 (0–1), diffPath?: a PNG to write (each pixel's absolute R, G and B differences)} render the artboard at the image's size (the image's width in pixels over the artboard's width in points), drawn as document.export draws a PNG (linked images and placed documents from their files), and compare it with the image; an image whose height differs by more than a pixel from the artboard's height at that scale is refused (not in the browser) → {width, height, rmse: the root mean square of the R, G and B differences, 0–1 (6 decimals), over: the pixels with a channel that differs by more than threshold, total: the pixels, threshold, diffPath?, warnings?: as a PNG export's (type that doesn't fit its frame, an image that couldn't be decoded, type in a font or style that isn't available, previews drawn because a linked file can't be read)}",
            has_doc,
            doc_compare
        ),
        cmd!(query "document.json", "Document JSON", [], None, "{} → complete document model (with automation read roots, a linked or placed file outside them is named by its file name alone, without its relative path, size or date, in brush art too, and so are a data set's image value and a linked JavaScript file in svg_scripts outside them (a URL is kept); a relative path that leads outside them is left out; a stored brush entry that does not read as a brush is left out; a folder outside them is left out of export_settings)", has_doc, |s, _| {
            let st = s.doc()?;
            let d = super::links::with_hidden_paths_named(&st.doc, super::links::LinkBase::of(st));
            Ok(serde_json::to_value(&*d).unwrap_or(Value::Null))
        }),
        cmd!(query "document.query", "Query Document", [], None, "{path: a JSONPath (RFC 9535) over the document model's JSON as the model serializes it (a field at its default may be left out; document.schema lists every field); such as `$.artboards[*].name`; `$.layers[0].kind.children[?@.kind.type == 'path'].id`; `$..[?@.name == 'logo']` (document.schema describes the model), limit?: at most this many matches (default 100; 0 counts only), offset?: matches skipped first, depth?: levels of each match's value shown; containers below summarized as `{…n keys}` or `[…n items]` (default all), layout?: compact (default) or pretty; how the caller writes the answer; the 1 MiB limit counts it so} → {matches: [{path: the match's normalized path, pointer: the same as a JSON Pointer (what document.patch takes), value}], total}; an answer that would come to more than 1 MiB is an error asking for a narrower query", has_doc, doc_query),
        cmd!(
            "document.patch",
            "Patch Document",
            [],
            None,
            "{patch: a JSON Patch (RFC 6902); an array of operations (add; remove; replace; move; copy; test) with JSON Pointer paths (RFC 6901) into the document model's JSON as document.query points at it (each match's `pointer`; a field the model leaves out at its default is set with add; replace and test need it present); applied in order; all or none; the result must be a document a file can hold (values in range; at most 126 levels deep; keys the model has; at least one artboard; ruler guides directly in layers, kept above their art); at most 65536 operations; test compares numbers by value; the pictures (`/images`) are not patchable as JSON; `images` gives them; an object or artboard added without an `id` (or a copy whose id another one has; the original keeps its own) gets a fresh one; refused in an editing mode (opacity mask, symbol or Puppet Warp) and while automation read roots are in force (use the document's commands there); a top-level patch ends what is in progress (typing; a drag; a dialog's preview) first as command.batch does: kept as its own undo step whether or not the patch is then taken (inside an open undo group it joins the group's step; a preview Real-time Drawing off left unapplied that no longer applies is canceled); the Type tool's edit ends too (point type left empty is discarded; not while it has lent a selection tool to a Cmd press, which stays lent until the release), images?: [the bytes of a picture file as base64 (a raster file as file.place reads it); at most 64 and 256 MiB in all]: the pictures the patched document's images show (a picture's bytes are not in the JSON); each is kept under its key (`keys` in the answer): `img` and the 16 hex digits of the 64-bit FNV-1a hash of the bytes kept; a PNG or JPEG or GIF or WebP (or a CMYK TIFF storing its inks together) that no EXIF orientation turns is kept as it is (so its key is its own bytes'); any other file is stored re-encoded (read its key from file.place first); a linked image's is kept with its preview as Relink keeps it (a save keeps only the preview; so the document reopens with the picture only where its link's file or a link source holds it); each linked image the patch adds or changes that shows a given picture must describe one of the files given for its key as Links finds one: its link's `hash` (when it has one) is that file's (the hash of the file's own bytes: the text of its key only for a file kept as it is; without one: any file decoding to its key); its `size` (when it has one) is that file's; it records no `modified` or `sidecar` (only reading the file gives them); its `subject` is the patch's to write for the file; refused when no image of the patched document or of a stored brush's art shows it or when one that does has another pixel size (write an image's width and height with its key); the file's resolution and clipping path are not applied (the image's own fields place it); the color mask of an image whose key the patch changes is made again for the given pixels (in a stored brush's art too) and a picture given under a key an image already shows leaves its mask as it is; taken by a top-level command.batch's steps; not taken in a preview or in a command another command runs (such as action.batch's steps: the caller's journal keeps them whole); the journal keeps the patch with `imageKeys` (the pictures' keys) in place of images, imageKeys?: [picture keys; at most 64] (what the journal records in place of images; never given with them): a patch so recorded plays wherever the document holds each of these pictures in full (in an action played by action.batch too) and is refused elsewhere (place or relink the pictures first; a document read from a file holds a linked image's picture as its preview only until Links or a link source reads its file); their images' color masks in a stored brush's art and a linked image's preview are made as when they were given, label?: the undo step's name (default Patch)} → {applied: operations, freshIds: how many objects were given an id, newIds: their ids, newArtboardIds: the artboards', keys?: each given picture's content key, in order (with images), warnings?: what file.place says of a given picture past what a decode may take (shown at reduced size, or too large to draw), notes?: what reading the document as its file would changed first (a document that does not read back as it is), madeStep: whether the patch made an undo step of its own (every patch taken makes one, even one that changes nothing, except as a command.batch step or inside an open undo group, whose step it joins; a drag or typing it ended first is a step of its own, not counted), historyStep: document.inspect's historyStep after it}; one undo step and one journal entry, so the patch is undone and replayed like any edit",
            has_doc,
            doc_patch
        ),
        cmd!(query "document.schema", "Document Schema", [], None, "{type?: a type of the model to describe (default Document, the root), at?: a JSONPath (RFC 9535) into the active document as document.query reads it; describes the type of the value there (its first match; an enum as the variant the value's tag names), index?: true lists every type with a line each} → one type at a time, so a large model is read as needed: {type, description, properties: [{name, type, required?, default?, description}], variants?: [{tag|name, description, properties}] for an enum, types: [the types the properties refer to, to describe next]}", always, doc_schema),
        cmd!(
            "document.setUnits",
            "Units",
            ["File", "Document Setup"],
            None,
            "{units: \"Points\"|\"Picas\"|\"Inches\"|\"Millimeters\"|\"Centimeters\"|\"Pixels\"|\"Feet & Inches\"|\"Meters\"|\"Yards\"|\"Feet\"} the document's units: every length the UI shows and reads (General)",
            has_doc,
            set_units
        ),
        cmd!(
            "document.switchUnits",
            "Switch Units",
            [],
            Some("Cmd+Alt+Shift+U"),
            "{} the document's units become the next of Points, Picas, Inches, Millimeters, Centimeters, Pixels, Feet & Inches, Meters, Yards and Feet (the order a right-click on a ruler lists them), Feet going back to Points; one undo step → {units}",
            has_doc,
            switch_units
        ),
        cmd!(
            query "document.rulerOrigin",
            "Ruler Origin",
            [],
            None,
            "{artboard?: index=0 (the active artboard, which artboard rulers measure from)} → {x, y} the rulers' zero point, in absolute document points",
            has_doc,
            ruler_origin
        ),
        cmd!(
            "document.setRulerOrigin",
            "Ruler Origin",
            [],
            None,
            "{x, y, artboard?: index=0} set the rulers' zero point in absolute document points: the document's with global rulers, that artboard's with artboard rulers (it moves with the artboard); art, guides and command coordinates stay in place",
            has_doc,
            set_ruler_origin
        ),
        cmd!(
            "document.resetRulerOrigin",
            "Reset Ruler Origin",
            [],
            None,
            "{artboard?: index=0} reset the rulers' zero point to that artboard's top-left corner (with artboard rulers, that artboard's own zero point)",
            has_doc,
            reset_ruler_origin
        ),
        cmd!(
            "view.globalRulers",
            "Change to Global Rulers",
            ["View", "Rulers"],
            Some("Cmd+Alt+R"),
            "{global?: bool (default: toggle)} global rulers measure the whole document from one zero point; artboard rulers (a new document's) from the active artboard's top-left corner, or the zero point set for it. Saved with the document → {global}",
            has_doc,
            global_rulers
        ),
        cmd!(
            "edit.dropSelection",
            "Drop Artwork",
            [],
            None,
            "{sourceDocument: uid, ids: [id…], grab: [x,y], at: [x,y], profileMismatch?: as edit.paste} copy 1–10000 editable source objects from an open document to the active document, preserving the grab point and clipboard, as one undo step; colors from a document with another RGB or CMYK profile keep their numbers or convert as profileMismatch says, else as edit.colorSettings' policy of their model says (as edit.paste; clipboard.profileMismatch {sourceDocument, ids} lists them, and with askMismatchPaste on the desktop app asks first) → {ids, added, merged, renamed, profileMismatch?}",
            has_doc,
            drop_selection
        ),
        cmd!(
            "edit.undo",
            "Undo",
            ["Edit"],
            Some("Cmd+Z"),
            "{transformAgainFollowsHistory?: bring back what Transform Again repeated before the step (default: the preference of that name)}",
            can_undo,
            undo
        ),
        cmd!(
            "edit.redo",
            "Redo",
            ["Edit"],
            Some("Cmd+Shift+Z"),
            "{transformAgainFollowsHistory?: bring back what Transform Again repeated after the step (default: the preference of that name)}",
            can_redo,
            redo
        ),
        cmd!(
            "edit.clearHistory",
            "Clear History",
            [],
            None,
            "{} remove every undo and redo step of the active document (the History panel menu's Clear History): the document stays as it is, and clearing is not an undo step → {cleared: the number of steps removed}",
            can_clear_history,
            clear_history
        ),
        cmd!(
            "edit.newDocumentFromState",
            "New Document from State",
            [],
            None,
            "{index?: a row of the History panel (0: the oldest state kept; default: the current state), created?: Unix seconds|null (File Info's created date; default now, recorded in the journal so a replay matches)} make a new document holding the art as it was at that state, and make it the active document (the History panel's New Document from State button). The new document is named with the next Untitled-N, has nothing selected and no steps to undo or redo, is marked unsaved and links to the same files. It is out of symbol, opacity-mask and pattern editing, with the art drawn in a pattern's tile stored in the pattern as object.pattern.done stores it. The source document and its steps stay as they are, except that typing or a drag in progress is first kept as a step, as edit.undo keeps it; `index` names the row as it was listed before that. A dialog preview is canceled, and the current row uses the confirmed art. An index that names no state is an error and changes nothing → {index: the new document's, title}",
            has_doc,
            new_document_from_state
        ),
        cmd!(
            "edit.undoGroup.begin",
            "Begin Undo Group",
            [],
            None,
            "{label?: string} until edit.undoGroup.end, the edits made in the document active at the begin, and in each document opened or created before then (also when no document is open; the edits of a command that opens a document and edits it stay that command's undo step), are one undo step in that document, named `label` (else after its first edit); in a document that was open before the begin and is switched to (document.activate), each edit stays its own undo step: for automation, such as MCP command_batch with `atomic` (#1163); a preview, or a step of a command.batch that runs as a preview, cannot begin one",
            always,
            undo_group_begin
        ),
        cmd!(
            "edit.undoGroup.end",
            "End Undo Group",
            [],
            None,
            "{cancel?: bool} close the undo group: its edits stay one undo step or, with `cancel`, are undone and the prior Redo steps return; a preview, or a step of a command.batch that runs as a preview, cannot close one",
            always,
            undo_group_end
        ),
        cmd!(
            "edit.cut",
            "Cut",
            ["Edit"],
            Some("Cmd+X"),
            "{artboard?: index (the source artboard for copied objects), selectedArtboards?: [n…], art?: bool, lockedAndHidden?: bool (the Artboard tool chosen, as artboard.cut)} (as edit.copy) removes the objects it copies, in one undo step: a compound-path member selected on its own leaves the compound's other members in the compound (selected ruler guides go too; the Artboard tool chosen, or selectedArtboards given: artboard.cut); refused while an object of a symbol instance's art is selected",
            has_selection_guides_or_artboard_tool,
            cut
        ),
        cmd!(
            "edit.copy",
            "Copy",
            ["Edit"],
            Some("Cmd+C"),
            "{artboard?: index (source artboard, defaulting to the artboard containing the selection center. Artwork wholly on the pasteboard has no source artboard), selectedArtboards?: [n…] (the artboards the Artboard tool had selected, which the journal records for a replay; it runs artboard.copy with any tool chosen), art?: bool (default: the Artboard tool's moveArt option; the journal records it beside selectedArtboards), lockedAndHidden?: bool (the Artboard tool chosen, as artboard.copy)} the selection with what it uses (a compound-path member selected on its own, whole or in part, with Direct or Group Selection, is copied as an ordinary path with the compound's paint, transparency, opacity mask, fill rule and graphic style link (while it has that style's look), a gradient keeping the compound's fit; the compound is copied when it is selected, or when every member is selected whole outside isolation mode), and the selected ruler guides (pasted on the layer new art goes to, moved as the objects are; alone, where they were); the Artboard tool chosen: artboard.copy; with an object of a symbol instance's art selected, the instance is copied whole → {copied, guides}",
            has_selection_guides_or_artboard_tool,
            copy
        ),
        cmd!(
            "edit.paste",
            "Paste",
            ["Edit"],
            Some("Cmd+V"),
            "{center?: [x, y], artboardsAt?: [x, y], dx?, dy?, swatchConflict?, profileMismatch?: \"preserveNumbers\"|\"convert\"|{rgb?, cmyk?}} paste centred on `center` (the app passes the view centre), else offset by dx/dy (default: the Paste Offset preference). Pasting brings the image blobs, symbols, patterns, global and spot swatches (with the tint swatches of the tints used), gradient swatches, graphic styles, character and paragraph styles and brushes the objects use; one of the same name that differs comes in renamed. swatchConflict, for a swatch whose name the document gives another colour (clipboard.conflicts): \"merge\" (default: the objects take the document's swatch; legend labels in a pie's wedges that it turns dark or light take a redraw's contrast, unless their fill is their own, also for a pie in the art of a symbol, pattern, brush or graph design the paste brings) | \"add\" (paste renames the incoming swatch and its plate in each separated image) | {name: \"merge\"|\"add\"}. profileMismatch, for colors copied from a document whose RGB or CMYK profile is not this document's (clipboard.profileMismatch): \"preserveNumbers\" keeps their numbers, \"convert\" converts them into this document's profile with the working intent, and {rgb?, cmyk?} gives one of those for each model (default, also for a model left out and for null: as the model's policy of edit.colorSettings says; any other value is an error; colors whose source or destination profile is not available keep their numbers, also with \"convert\" (clipboard.profileMismatch's convertible: false); every paste command takes it, and the reply's profileMismatch lists [{model, clipboard, document, choice, blackPointCompensationSkipped?}] and warning reports skipped black-point compensation). In a document in CMYK mode, RGB colors of objects copied from another document or from outside one then become CMYK through its color settings, as Document Color Mode converts them, also after profileMismatch keeps their numbers and when their profile is not available; Gray, Lab and Lab spot colors keep their models, and objects pasted back into the document they were copied from keep RGB colors in RGB. With Paste Remembers Layers on (layer.pasteRemembersLayers), objects go back into the layers and sublayers they came from (by the names of the layer and the layers around it in another document; a missing sublayer is made inside its layer; a hidden or locked one is an error and nothing is pasted, except the Screen Print Marks layer for the marks copied with their artboard). Artboards copied with artboard.copy come with their art, together right of the last artboard as they lay, or centered on `artboardsAt` (the Artboard tool's canvas menu passes the right-click point; a value that is not [x, y] is an error) (the other paste commands but Paste on All Artboards: where they were), their art back in the layers it came from, and the Artboard tool, when chosen, selects them. In Draw Inside (view.drawMode) the objects go inside the object drawn into, as new art does, and Paste Remembers Layers doesn't apply; edit.pasteInPlace and edit.pasteOnAllArtboards do the same, and in Draw Behind they go behind the selection as edit.pasteInBack puts them; edit.pasteInFront and edit.pasteInBack ignore the drawing mode → {ids, artboard: the first new artboard's index or null, artboards: the new artboards' indices, added: resources added, merged: conflicts merged, renamed: [{kind, from, to}]}",
            has_clipboard,
            |s, p| paste(s, p, PasteMode::Offset)
        ),
        cmd!(
            "edit.pasteInFront",
            "Paste in Front",
            ["Edit"],
            Some("Cmd+F"),
            "{swatchConflict?, profileMismatch? (as edit.paste), artboard?: index (the active artboard: the objects go where they were on the artboard they were copied from, on this one), artboards?: [index…] (a copy on each of these artboards, placed as on `artboard`, the copies in artboard order; `artboard` wins when both are given; default while the Artboard tool is chosen with several artboards selected: those; art copied from no artboard keeps its place on the first and its offset to it on the others; an index the document lacks, a repeated one or an empty list is an error)} paste in place just above the top selected object, or on top of the current layer when nothing is selected (resources and layers as edit.paste) → {ids, added, merged, renamed}",
            has_clipboard,
            |s, p| paste(s, p, PasteMode::Front)
        ),
        cmd!(
            "edit.pasteInBack",
            "Paste in Back",
            ["Edit"],
            Some("Cmd+B"),
            "{swatchConflict?, profileMismatch?, artboard?: index, artboards?: [index…] (as edit.pasteInFront)} paste in place just below the bottom selected object, or at the bottom of the current layer when nothing is selected (resources and layers as edit.paste) → {ids, added, merged, renamed}",
            has_clipboard,
            |s, p| paste(s, p, PasteMode::Back)
        ),
        cmd!(
            "edit.pasteInPlace",
            "Paste in Place",
            ["Edit"],
            Some("Cmd+Shift+V"),
            "{swatchConflict?, profileMismatch?, artboard?: index, artboards?: [index…] (as edit.pasteInFront)} paste where the objects were copied (resources, layers and drawing modes as edit.paste) → {ids, added, merged, renamed}",
            has_clipboard,
            |s, p| paste(s, p, PasteMode::InPlace)
        ),
        cmd!(
            "edit.pasteOnAllArtboards",
            "Paste on All Artboards",
            ["Edit"],
            Some("Cmd+Alt+Shift+V"),
            "{swatchConflict?, profileMismatch? (as edit.paste)} paste a copy on every artboard at the offset the objects had to the artboard they were copied from (resources, layers and drawing modes as edit.paste) → {ids, added, merged, renamed}",
            has_clipboard,
            |s, p| paste(s, p, PasteMode::AllArtboards)
        ),
        cmd!(
            "edit.clear",
            "Clear",
            ["Edit"],
            Some("Delete"),
            "{ids?, guides?: bool (with ids: also delete the selected ruler guides), keepJoined?: bool (without ids: the direct-selected anchors of a path with no selected segment are removed as path.removeAnchors removes them, without opening the path, and the next anchor along is selected (the one before at an open path's end); default: prefs deleteKeepsPathsJoined), keepEmpty?: bool (keep a compound path left with no members)} delete the objects `ids`, else the selection (fully selected objects and direct-selected anchors together, else ruler guides; a compound-path member selected on its own is deleted alone, and a compound left with no members goes too unless keepEmpty); a clipping group or layer left without art releases its mask in the same undo step; without ids, refused while an object of a symbol instance's art is selected",
            has_selection_or_guides,
            clear
        ),
        cmd!(
            "edit.duplicate",
            "Duplicate",
            ["Edit"],
            None,
            "{ids?: [id…] (selected first; default: the selection), dx?, dy?} duplicate the selection in place (offset optional)",
            has_selection,
            duplicate
        ),
    ]
}

/// `discard` is the app's: the engine closes without asking anyway.
fn file_close(s: &mut Session, p: &Value) -> Result<Value> {
    let i = opt_u64(p, "file.close", "index")?.map(index).or(s.active_index()).ok_or(EngineError::NoDocument)?;
    if !s.close_document(i) {
        return Err(bad("file.close", "no such document"));
    }
    ok()
}

fn doc_activate(s: &mut Session, p: &Value) -> Result<Value> {
    let i = match p.get("index") {
        None | Some(Value::Null) => return Err(bad("document.activate", "missing index")),
        Some(v) => v.as_u64().map(index).ok_or_else(|| bad("document.activate", "`index` must be a whole number"))?,
    };
    if s.set_active(i) { ok() } else { Err(bad("document.activate", "no such document")) }
}

fn doc_set_saved(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.setSaved";
    let i = opt_u64(p, C, "index")?.map(index).or(s.active_index()).ok_or(EngineError::NoDocument)?;
    let saved = match p.get("saved") {
        None | Some(Value::Null) => return Err(bad(C, "missing `saved`: true or false")),
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(C, "`saved` must be true or false")),
    };
    let uid = s.documents().get(i).map(|d| d.uid).ok_or_else(|| bad(C, "no such document"))?;
    let st = s.document_mut(uid).ok_or_else(|| bad(C, "no such document"))?;
    if st.is_dirty() == saved {
        if saved {
            st.mark_saved();
        } else {
            st.mark_unsaved();
        }
    }
    ok()
}

fn doc_move(s: &mut Session, p: &Value) -> Result<Value> {
    let n = s.documents().len();
    let from = match p.get("from") {
        None | Some(Value::Null) => s.active_index().ok_or(EngineError::NoDocument)?,
        Some(v) => v.as_u64().map(index).ok_or_else(|| bad("document.move", "`from` must be a non-negative integer"))?,
    };
    if from >= n {
        return Err(bad("document.move", "no such document"));
    }
    let to = match p.get("to") {
        None | Some(Value::Null) => return Err(bad("document.move", "missing `to`: a non-negative integer")),
        Some(v) => v.as_u64().map(index).ok_or_else(|| bad("document.move", "`to` must be a whole number"))?,
    };
    let to = to.min(n.saturating_sub(1));
    if !s.move_document(from, to) {
        return Err(bad("document.move", "no such document"));
    }
    Ok(json!({ "index": to }))
}

fn doc_node(s: &mut Session, p: &Value) -> Result<Value> {
    let id = object_param(p, "id", "document.node")?.ok_or_else(|| bad("document.node", "missing id"))?;
    let mut opts = slice_opts(p, "document.node")?;
    let summary = switch_or(p, "summary", false, "document.node")?;
    if !summary && (opts.depth.is_some() || opts.child_limit.is_some()) {
        // The full object JSON is never truncated: a slice without `summary` would
        // otherwise silently return the whole subtree.
        return Err(bad("document.node", "`depth` and `childLimit` slice the summary: pass `summary: true`"));
    }
    let doc = &s.doc()?.doc;
    let n = doc.node(id).ok_or(EngineError::NoNode(id))?;
    opts.compound_member = doc.parent_of(id).and_then(|p| doc.node(p)).is_some_and(|p| matches!(p.kind, vectorcraft_doc::NodeKind::Compound { .. }));
    if summary { Ok(inspect::node_summary_opts(n, opts, &doc.symbol_boxes())) } else { Ok(serde_json::to_value(n).unwrap_or(Value::Null)) }
}

/// Most node ids `document.inspect {ids}` takes.
const MAX_INSPECT_IDS: usize = 10_000;

fn doc_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.inspect";
    let opts = slice_opts(p, C)?;
    let ids = match p.get("ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) if a.len() > MAX_INSPECT_IDS => return Err(bad(C, format!("`ids` takes at most {MAX_INSPECT_IDS} ids"))),
        Some(_) => Some(checked_ids_param(s, p, "ids", C)?),
    };
    let kind = match p.get("kind") {
        None | Some(Value::Null) => None,
        Some(Value::String(k)) => Some(k.clone()),
        Some(_) => return Err(bad(C, "`kind` must be a string")),
    };
    let scope = inspect::Scope { ids, kind, limit: opt_u64(p, C, "limit")?, offset: opt_u64(p, C, "offset")?.unwrap_or(0) };
    Ok(inspect::document_scoped(s, opts, &scope))
}

/// `depth` / `childLimit` for a summary read: absent (or null) means no limit.
fn slice_opts(p: &Value, cmd: &str) -> Result<inspect::SummaryOpts> {
    Ok(inspect::SummaryOpts { depth: opt_u64(p, cmd, "depth")?, child_limit: opt_u64(p, cmd, "childLimit")?, compound_member: false })
}

/// An optional count: absent (or null) is `None`; a present value that is not a
/// non-negative integer is rejected rather than silently reinterpreted.
fn opt_u64(p: &Value, cmd: &str, key: &str) -> Result<Option<u64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a non-negative integer"))),
    }
}

fn doc_find(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.find";
    // A filter of the wrong type is an error, not dropped: dropping it would widen the search.
    let needle = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => Ok(Some(v.to_lowercase()).filter(|v| !v.is_empty())),
        Some(_) => Err(bad(C, format!("`{key}` must be a string"))),
    };
    let rect = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match finite_numbers::<4>(v) {
            Some([x, y, w, h]) if w >= 0.0 && h >= 0.0 => Ok(Some(craft_geom::Rect::new(x, y, x + w, y + h))),
            _ => Err(bad(C, format!("`{key}` must be [x, y, width, height]: four finite numbers, width and height not negative"))),
        },
    };
    let bound = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|n| n.is_finite() && *n >= 0.0).map(Some).ok_or_else(|| bad(C, format!("`{key}` must be a number not below 0"))),
    };
    let range = |name: &str| -> Result<inspect::FindRange> {
        let (min_key, max_key) = (format!("min{name}"), format!("max{name}"));
        let r = inspect::FindRange { min: bound(&min_key)?, max: bound(&max_key)? };
        if let (Some(min), Some(max)) = (r.min, r.max)
            && min > max
        {
            return Err(bad(C, format!("`{min_key}` is greater than `{max_key}`")));
        }
        Ok(r)
    };
    let anchors = range("Anchors")?;
    if [anchors.min, anchors.max].iter().flatten().any(|n| n.fract() != 0.0) {
        return Err(bad(C, "`minAnchors` and `maxAnchors` must be whole numbers"));
    }
    let filter = inspect::FindFilter {
        name: needle("name")?,
        kind: needle("kind")?,
        text: needle("text")?,
        within: rect("within")?,
        intersects: rect("intersects")?,
        width: range("Width")?,
        height: range("Height")?,
        thickness: range("Thickness")?,
        area: range("Area")?,
        anchors,
    };
    if filter.is_empty() {
        return Err(bad(
            C,
            "give at least one of `name`, `kind`, `text`, `within`, `intersects`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, `minThickness`, `maxThickness`, `minArea`, `maxArea`, `minAnchors`, `maxAnchors`",
        ));
    }
    let select = match p.get("select") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(C, "`select` must be true or false"))?,
    };
    let limit = opt_u64(p, C, "limit")?.unwrap_or(100);
    let (matches, ids) = inspect::find_nodes(&s.doc()?.doc, &filter, limit);
    let mut reply = json!({"matches": matches, "total": ids.len()});
    if select {
        reply["selected"] = select_found(s, p, &ids)?["count"].clone();
        s.journal_query();
    }
    Ok(reply)
}

/// Select the objects among `ids` that Select All and the objects inside them take (none hidden or
/// locked, nor inside a hidden or locked one), leaving out those inside another of them and the
/// members of compound paths, unless a compound path is isolated. Select > Reselect repeats
/// `document.find` with `p`.
fn select_found(s: &mut Session, p: &Value, ids: &[NodeId]) -> Result<Value> {
    let st = s.doc()?;
    let compound = |n: &Node| matches!(n.kind, vectorcraft_doc::NodeKind::Compound { .. });
    let members = st.isolation.and_then(|i| st.doc.ancestry(i)).is_some_and(|a| a.iter().any(|i| st.doc.node(*i).is_some_and(compound)));
    let found: BTreeSet<NodeId> = ids.iter().copied().collect();
    super::select::select_where(s, "document.find", p, |_, n, parent| found.contains(&n.id) && (members || !parent.is_some_and(compound)))
}

/// Render an artboard at an image's size, drawn as a PNG export draws it (linked images and placed
/// documents from their files, with the export's warnings), and measure how far the
/// two are apart: both flattened on `background`, the root mean square of the R, G and B
/// differences (0–1), and the pixels with a channel that differs by more than `threshold`.
#[cfg(not(target_arch = "wasm32"))]
fn doc_compare(s: &mut Session, p: &Value) -> Result<Value> {
    use vectorcraft_render::encode::{RasterExportOptions, RasterFormat, png};
    const C: &str = "document.compare";
    let path = str_param(p, "path").ok_or_else(|| bad(C, "missing `path`"))?;
    let diff_path = match p.get("diffPath") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) => Some(v.as_str()),
        Some(_) => {
            let key = "diffPath";
            return Err(bad(C, format!("`{key}` must be a string")));
        }
    };
    let background = match p.get("background") {
        None | Some(Value::Null) => [255; 3],
        Some(v) => match super::fileio::background(v) {
            Ok(Some(rgb)) => rgb,
            _ => return Err(bad(C, format!("background {v}: a color such as \"#808080\""))),
        },
    };
    let threshold = match p.get("threshold") {
        None | Some(Value::Null) => 0.08,
        Some(v) => v.as_f64().filter(|t| (0.0..=1.0).contains(t)).ok_or_else(|| bad(C, "`threshold` must be a number from 0 to 1"))?,
    };
    let doc = &s.doc()?.doc;
    let count = doc.artboards.len();
    let i = opt_u64(p, C, "artboard")?.unwrap_or(0);
    let region = usize::try_from(i)
        .ok()
        .and_then(|i| doc.artboards.get(i))
        .map(|a| a.rect)
        .ok_or_else(|| bad(C, format!("no artboard {i} (0-based; the document has {count})")))?;
    if let Some(d) = diff_path {
        crate::file_access::check_write(d).map_err(EngineError::Other)?;
    }
    let image = compare_image(path)?;
    let (iw, ih) = image.dimensions();
    // The image's width sets the scale; its height may differ from the artboard's at that scale by
    // the pixel the rounding of a render takes.
    let scale = f64::from(iw) / region.width();
    let rendered_height = region.height() * scale;
    if iw == 0 || ih == 0 || !rendered_height.is_finite() || (rendered_height - f64::from(ih)).abs() > 1.0 {
        let (rw, rh) = (iw, rendered_height.round());
        return Err(bad(
            C,
            format!("the image is {iw} × {ih} pixels and the artboard at that width is {rw} × {rh} pixels: their proportions differ"),
        ));
    }
    vectorcraft_render::raster_size(region, scale).map_err(|e| bad(C, e))?;
    vectorcraft_render::raster_size(craft_geom::Rect::new(0.0, 0.0, f64::from(iw), f64::from(ih)), 1.0).map_err(|e| bad(C, e))?;
    let view = Affine::scale(scale) * Affine::translate((-region.x0, -region.y0));
    let opts = RasterExportOptions { background: Some(background), ..Default::default() }.render_options(RasterFormat::Png);
    // As a PNG export: linked images and placed documents drawn from their files, not the
    // previews saved for them.
    let (full, linked) = super::place::document::full_documents(doc);
    let _reads = full.use_prepared_placed_reads();
    let failed = vectorcraft_render::decode_failures();
    let band_fallbacks = vectorcraft_render::rasterize_band_fallbacks();
    let rendered = vectorcraft_render::Renderer::new().render(&full, iw, ih, view, &opts);
    // A canceled render stops drawing: the picture is not whole.
    vectorcraft_doc::cancel::check()?;
    // As a PNG export says, in its order: type on the artboard that doesn't fit its frame, an image
    // the renderer couldn't decode (missing from the render), type in a missing font or style (drawn
    // in another one), and linked files drawn from their previews.
    let mut warnings: Vec<String> = super::fonts::export_overflow_warning(&full, &full.layers, Some(&[region])).into_iter().collect();
    if let Some(w) = super::rasterfx::undecoded_warning(failed) {
        warnings.push(w.into());
    }
    if let Some(w) = super::rasterfx::rasterize_band_warning(band_fallbacks) {
        warnings.push(w.into());
    }
    if let Some(w) = super::fonts::substitution_warning(&full) {
        warnings.push(w);
    }
    warnings.extend(linked);
    let rendered = rendered.to_straight();
    let flat = |px: &[u8; 4]| {
        let a = u32::from(px[3]);
        [0, 1, 2].map(|k| ((u32::from(px[k]) * a + u32::from(background[k]) * (255 - a) + 127) / 255) as u8)
    };
    let row = iw as usize * 4;
    let limit = threshold * 255.0;
    let (mut squares, mut over) = (0.0f64, 0u64);
    let mut diff = diff_path.map(|_| Vec::with_capacity(row * ih as usize));
    for (a, b) in rendered.chunks_exact(row).zip(image.as_raw().chunks_exact(row)) {
        vectorcraft_doc::cancel::check()?;
        for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            let (fa, fb) = (flat(pa), flat(pb));
            let d = [0, 1, 2].map(|k| fa[k].abs_diff(fb[k]));
            squares += d.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>();
            if d.iter().any(|&x| f64::from(x) > limit) {
                over += 1;
            }
            if let Some(out) = &mut diff {
                out.extend_from_slice(&[d[0], d[1], d[2], 255]);
            }
        }
    }
    let total = u64::from(iw) * u64::from(ih);
    let rmse = (squares / (total as f64 * 3.0)).sqrt() / 255.0;
    let mut out = json!({
        "width": iw,
        "height": ih,
        "rmse": (rmse * 1e6).round() / 1e6,
        "over": over,
        "total": total,
        "threshold": threshold,
    });
    if let (Some(d), Some(pixels)) = (diff_path, diff) {
        let bytes = png::encode(&pixels, iw, ih, &png::PngOptions { ppi: None, interlaced: false }).map_err(EngineError::Other)?;
        super::fileio::write_file(d, &bytes)?;
        out["diffPath"] = json!(d);
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The image `document.compare` reads from `path` (through the automation read root), as straight
/// RGBA: a PNG, JPEG, WebP, TIFF or BMP within the allocation an opened image may take.
#[cfg(not(target_arch = "wasm32"))]
fn compare_image(path: &str) -> Result<image::RgbaImage> {
    const C: &str = "document.compare";
    let bytes = super::fileio::read_file(path)?;
    if let Some((w, h)) = vectorcraft_doc::cmyk::oversized_tiff(&bytes) {
        return Err(bad(C, format!("an image of {w} × {h} pixels is too large to draw")));
    }
    let format = craft_image_codecs::detect(&bytes);
    let readable = [
        craft_image_codecs::Format::Png,
        craft_image_codecs::Format::Jpeg,
        craft_image_codecs::Format::WebP,
        craft_image_codecs::Format::Tiff,
        craft_image_codecs::Format::Bmp,
    ];
    let Some(format) = format.filter(|f| readable.contains(f)) else {
        return Err(bad(C, format!("{path}: not a PNG, JPEG, WebP, TIFF or BMP image")));
    };
    let mut opts = craft_image_codecs::DecodeOptions::default();
    opts.limits.max_alloc = vectorcraft_doc::MAX_RASTER_ALLOC;
    opts.limits.max_pixels = vectorcraft_doc::MAX_RASTER_ALLOC / 4;
    let img = match craft_image_codecs::decode_as_with(format, &bytes, &opts) {
        Ok(img) => img,
        Err(craft_image_codecs::CodecError::LimitExceeded(_)) => {
            return Err(bad(C, "image is too large to draw"));
        }
        Err(e) => return Err(bad(C, format!("{path}: {e}"))),
    };
    let (w, h) = img.dimensions();
    image::RgbaImage::from_raw(w, h, img.to_rgba8()).ok_or_else(|| bad(C, format!("{path}: invalid pixel buffer")))
}

#[cfg(target_arch = "wasm32")]
fn doc_compare(_: &mut Session, _: &Value) -> Result<Value> {
    Err(bad("document.compare", "comparing with an image file isn't available in the browser"))
}

/// The document's JSON as the model serializes it, which a saved file holds: what document.patch
/// patches, so its pointers point into the file. A patched value reads back through the model,
/// which fills in what was left out.
fn saved_form(d: &Document) -> serde_json::Result<Value> {
    serde_json::to_value(d)
}

/// The open document as a saved file holds it with its linked files named as `document.json`
/// names them: by file name only, past the folders a session that may read only some is given.
/// What document.query and document.schema's `at` read.
fn shown_form(st: &crate::DocState) -> serde_json::Result<Value> {
    saved_form(&super::links::with_hidden_paths_named(&st.doc, super::links::LinkBase::of(st)))
}

fn doc_query(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.query";
    let opts = crate::query::opts(p).map_err(|e| bad(C, e))?;
    let value = shown_form(s.doc()?).map_err(|e| bad(C, e.to_string()))?;
    craft_jsonquery::query::from_params(&value, p, opts).map_err(|e| bad(C, e))
}

fn doc_patch(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.patch";
    // A session confined to read roots is shown linked files outside them by file name only, so
    // the JSON it would patch is not the document's: patching is not offered there.
    if crate::file_access::current().is_some() {
        return Err(bad(
            C,
            "patching the document isn't offered while automation read roots are in force (the document's JSON names linked files outside them by file name only); use the document's commands instead",
        ));
    }
    let label = str_param(p, "label").filter(|l| !l.is_empty()).unwrap_or("Patch").to_string();
    let pictures = p.get("images").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    // A preview keeps its params to commit, so its pictures would be journaled whole.
    if s.previewing && pictures {
        return Err(bad(C, "images aren't taken in a preview; run the patch as a command"));
    }
    // Nor in a command another command runs inside its own (action.batch's steps), whose journal
    // entry is the caller's and keeps them whole. A script's commands and a panel's are top-level.
    if !s.journals_own_params() && pictures {
        return Err(bad(
            C,
            "images aren't taken in a command another command runs (such as action.batch's steps): its journal entry is the caller's and would keep them whole; run the patch as a command of its own",
        ));
    }
    // What can be checked without the document as the patch will find it, checked before anything
    // in progress ends, so a patch that can never be taken leaves it in progress.
    let inputs = patch_inputs(s, p)?;
    // A top-level patch ends what is in progress first, as command.batch does: kept as its own
    // undo step whether or not the patch is then taken (an edit inside it would be no step of its
    // own, and the interaction's next preview would start again from before it). A batch's steps
    // run once the batch has ended it, and a preview's inside the interaction they preview.
    if !s.previewing && s.batch_stash.is_none() {
        if s.in_interaction() {
            settle_interaction(s)?;
        }
        // The patch clears the selection, so the Type tool's edit ends with it: ended here, before
        // the history is read, its step (point type placed and left empty, discarded) comes before
        // the patch's, not after the answer has counted it. Only the Type tool's own: a selection
        // tool lent by a Cmd press stays lent until the release (ending the edit would give the
        // tool back mid-gesture, the lender's or the Pen's, which then sees a release it never
        // saw pressed), and the edit of a Type tool that lent it ends when it is given back.
        if s.tool_wants_text() {
            s.end_text_edit();
        }
    }
    let steps = history_steps(s);
    let Patched { doc, mut answer, keys, gave } = patched(s, p, &inputs)?;
    s.edit(&label, |d, sel| {
        *d = doc;
        // What was selected may be gone or changed beyond recognition.
        sel.clear();
        Ok(())
    })?;
    // The journal keeps the patch with the pictures' keys in place of their bytes, which the
    // document now holds: a replay runs only where it holds each in full.
    if gave {
        s.note_journal("imageKeys", json!(keys));
        s.journal_without("images");
    }
    if p.get("images").is_some_and(|v| !v.is_null()) {
        answer["keys"] = json!(keys);
    }
    answer_history_step(s, &steps, &mut answer);
    Ok(answer)
}

/// Each open document's count of undo-stack changes ([`crate::History::moves`]), by its uid: read
/// by `document.patch` and `command.batch` once they have ended what was in progress.
pub(crate) fn history_steps(s: &Session) -> Vec<(u64, u64)> {
    s.docs.iter().map(|st| (st.uid, st.history.moves())).collect()
}

/// Adds to a command's `answer` the active document's `historyStep` ([`crate::History::moves`],
/// as `document.inspect` gives it) and `madeStep`: whether the command changed its undo stack
/// since `steps` were read ([`history_steps`]), so not by ending a drag or typing in progress
/// first, whose step is its own. A document the command opened made one if its history changed
/// at all. Nothing is added without an active document.
pub(crate) fn answer_history_step(s: &Session, steps: &[(u64, u64)], answer: &mut Value) {
    let Some(st) = s.active() else { return };
    let now = st.history.moves();
    let then = steps.iter().find(|(uid, _)| *uid == st.uid).map_or(0, |(_, m)| *m);
    if let Some(o) = answer.as_object_mut() {
        o.insert("madeStep".into(), json!(now != then));
        o.insert("historyStep".into(), json!(now));
    }
}

/// `document.patch`'s document, ready to take its place: the patched active document of `s`,
/// checked and with its pictures kept, and the answer.
struct Patched {
    doc: Document,
    answer: Value,
    /// The keys of the pictures given, in order: none on a replay (the keys it holds are the
    /// journal's own `imageKeys`).
    keys: Vec<String>,
    /// Whether pictures were given (journaled by their keys).
    gave: bool,
}

/// What `document.patch` checks before it ends anything in progress, which ending a drag or typing
/// cannot change: its operations ([`crate::patch::check`]), the document's editing mode, and the
/// pictures given (their number, size in all and base64) and `imageKeys` as given. Holds what the
/// patch needs of them: the pictures decoded and the keys.
struct PatchInputs {
    /// The pictures given, each its file's bytes.
    given: Vec<Vec<u8>>,
    /// `imageKeys`, when given.
    held: Option<Vec<String>>,
}

/// [`PatchInputs`] of `p` on the active document of `s`.
fn patch_inputs(s: &Session, p: &Value) -> Result<PatchInputs> {
    const C: &str = "document.patch";
    crate::patch::check(p).map_err(|e| bad(C, e))?;
    let before = &s.doc()?.doc;
    // An editing mode keeps what it edits outside the saved form (the art of the symbol or mask
    // on its editing layer, the pins), so the JSON a patch changes is not all of the document.
    if before.mask_edit.is_some() || before.symbol_edit.is_some() || before.puppet.is_some() {
        return Err(bad(
            C,
            "the document is in opacity-mask, symbol or Puppet Warp editing; leave it first (its JSON does not hold what that mode edits)",
        ));
    }
    let given = patch_images(p)?
        .iter()
        .enumerate()
        .map(|(i, data)| vectorcraft_format::base64_decode(data).ok_or_else(|| bad(C, format!("images[{i}] is not base64"))))
        .collect::<Result<Vec<_>>>()?;
    let images_given = p.get("images").is_some_and(|v| !v.is_null());
    Ok(PatchInputs { given, held: image_keys(p, images_given)? })
}

/// [`doc_patch`]'s work on the active document of `s` as it is, changing nothing of `s`, with
/// `inputs` checked first ([`patch_inputs`]).
fn patched(s: &Session, p: &Value, inputs: &PatchInputs) -> Result<Patched> {
    const C: &str = "document.patch";
    let before = Arc::clone(&s.doc()?.doc);
    let json = |e: serde_json::Error| bad(C, e.to_string());
    // The pictures' bytes are not in the JSON and a patch never changes them (below), so one that
    // writes under `/images` would be answered and then dropped: refused instead.
    let under_images = |at: &str| at == "/images" || at.starts_with("/images/");
    if p.get("patch").and_then(Value::as_array).into_iter().flatten().any(|op| {
        // A value written at the root holds the document's `images` as one under it does.
        let whole = op.get("path").and_then(Value::as_str) == Some("")
            && op.get("value").and_then(Value::as_object).is_some_and(|v| v.contains_key("images"));
        whole || ["path", "from"].iter().any(|k| op.get(*k).and_then(Value::as_str).is_some_and(under_images))
    }) {
        return Err(bad(
            C,
            "the document's pictures (`/images`) are not patchable: their bytes are not in its JSON; give a picture as `images` beside the patch, or place or relink it with its commands",
        ));
    }
    // An open document that is not itself as its saved file would read (one imported, or made
    // before a range was checked) is patched as reading would make it: what reading changes is
    // noted in the answer, and what the patch changes is held to the file's ranges.
    let (base, notes) = as_read(&before).map_err(|e| bad(C, format!("the document does not read back as a file: {e}")))?;
    let base: &Document = base.as_deref().unwrap_or(&before);
    let mut applied = crate::patch::apply(p, saved_form(base).map_err(json)?).map_err(|e| bad(C, e))?;
    // What the patch wrote, to find keys the model does not have once it is read.
    let written: Vec<(String, Value)> = applied.written().into_iter().filter_map(|w| applied.value.pointer(&w).cloned().map(|v| (w, v))).collect();
    let mut doc = vectorcraft_format::read_document_json(std::mem::take(&mut applied.value))
        .map_err(|e| bad(C, format!("the patched document does not load: {e}")))?;
    if doc.mask_edit.is_some() {
        return Err(bad(C, "`mask_edit` is opacity-mask editing's state, not part of the document; enter mask editing with its command"));
    }
    // A key the model does not have is dropped by reading: refused, not lost. (Before anything
    // moves what the patch wrote: tidying the ruler guides below.)
    if let Some(at) = unknown_key(&doc, base, &written).map_err(json)? {
        return Err(bad(
            C,
            format!("`{at}` is not a field of the document model (reading the patched document drops it); document.schema lists each type's fields"),
        ));
    }
    if doc.artboards.is_empty() && !base.artboards.is_empty() {
        return Err(bad(C, "a document needs at least one artboard"));
    }
    // Picture bytes are not in the JSON: the patched document keeps the ones it had (the pictures
    // the patch gives are added below). Nor is what the document keeps without saving it.
    doc.images = before.images.clone();
    doc.retired_artboard_id = before.retired_artboard_id.clone();
    doc.opened_artboard = before.opened_artboard;
    doc.units_from_file = before.units_from_file;
    for gone in base.artboards.iter().filter(|a| !doc.artboards.iter().any(|b| b.id == a.id)) {
        doc.retire_artboard_id(gone.id);
    }
    // Ids the patch repeats, leaves out or takes back from what was deleted: fresh ones, the
    // copy's, never the original's. The counter never goes down, whatever the patch wrote in it.
    let artboard_ids = fresh_artboard_ids(&mut doc, base, |i| applied.added(&format!("/artboards/{i}")));
    doc.raise_next_id(before.peek_next_id());
    let mut fresh = doc.give_fresh_ids(|pointer| applied.added(pointer)).ok_or_else(|| bad(C, "the document has no object ids left to give"))?;
    doc.fix_next_id();
    // A deleted object leaves a saved selection naming it, as Delete does.
    doc.tidy_saved_selections();
    // Ruler guides go above their layer's art, as reading a file puts them: art added at the end
    // of a layer that holds guides goes below them. One anywhere else is refused.
    let misplaced = doc.tidy_ruler_guides();
    if misplaced > 0 {
        return Err(bad(C, "a ruler guide goes directly in a layer or sublayer, not in a group, another object, a symbol or a pattern"));
    }
    doc.version = doc.version.max(vectorcraft_doc::FORMAT_VERSION);
    reads_back(&doc, "keep values in their ranges")?;
    // What the patch left as it was stays shared with the undo history.
    share_unchanged(&mut doc, &before);
    // The pictures the patch gives, each kept under its key as Relink keeps a linked one: read only
    // now, once the patched document has passed every other check. On a replay, the keys the
    // journal recorded in their place, held by the document.
    let given = &inputs.given;
    let images_given = p.get("images").is_some_and(|v| !v.is_null());
    let shown = if images_given || inputs.held.is_some() { shown_keys(&doc, &before) } else { BTreeMap::new() };
    let held = held_image_keys(&mut doc, inputs.held.as_deref().unwrap_or_default(), &shown)?;
    let keys = keep_patch_images(&mut doc, given, &shown)?;
    // When a stored brush's art shows one of the patch's pictures, the Color Masks out of date in
    // the stored brushes' art are made again for its pixels (the edit's own refresh doesn't reach
    // that art; Relink does it in links::editing_brush_art), as much on a replay as when the
    // pictures were given, and the document is checked again as a file would read it, the library
    // rewritten. A patch giving none leaves that art as it wrote it.
    let pictures = if images_given { &keys } else { &held };
    let in_brush_art: Vec<String> = pictures.iter().filter(|k| shown.get(*k).is_some_and(|on| on.in_brush_art)).cloned().collect();
    if !in_brush_art.is_empty() {
        // The art of the brushes written back may be numbered afresh: those ids are new too.
        fresh.extend(super::links::refresh_brush_art_masks(&mut doc, &in_brush_art));
        reads_back(&doc, "remaking the color masks of the images in a stored brush's art made it so")?;
    }
    Session::refresh_text_bounds(&mut doc);
    let mut answer = json!({"applied": applied.ops, "freshIds": fresh.len(), "newIds": fresh, "newArtboardIds": artboard_ids});
    if !notes.is_empty() {
        answer["notes"] = json!(notes);
    }
    // A picture past what a decode may take is shown at reduced size, or not drawn: said as Place
    // says it.
    let mut warnings: Vec<String> = vec![];
    for note in keys.iter().filter_map(|k| doc.images.get(k)).filter_map(|b| super::fileio::size_note(&b.bytes)) {
        if !warnings.contains(&note) {
            warnings.push(note);
        }
    }
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
    }
    Ok(Patched { doc, answer, keys, gave: !given.is_empty() })
}

/// What reading a file does to `doc` leaves it as it is: else a value is out of range or the art
/// cannot be held, and the saved file would read back otherwise (refused, naming the first value
/// reading changes, then `why`).
fn reads_back(doc: &Document, why_changed: &str) -> Result<()> {
    const C: &str = "document.patch";
    let mut read_back = doc.clone();
    let read_notes = vectorcraft_format::fix_read(&mut read_back).map_err(|e| bad(C, format!("the patched document does not load: {e}")))?;
    if read_back == *doc {
        return Ok(());
    }
    let at = match (saved_form(doc), saved_form(&read_back)) {
        (Ok(a), Ok(b)) => first_difference(&a, &b, String::new()).unwrap_or_default(),
        _ => String::new(),
    };
    let why = if read_notes.is_empty() { String::new() } else { format!(" ({})", read_notes.join("; ")) };
    Err(bad(C, format!("the patched document is not one a file can hold: reading it back would change `{at}`{why}; {why_changed}")))
}

/// `document.patch`'s `imageKeys`, what its journal entry records in place of `images` (never
/// given with them): a list of at most [`MAX_PATCH_IMAGES`] picture keys (`None` when not given).
fn image_keys(p: &Value, images_given: bool) -> Result<Option<Vec<String>>> {
    const C: &str = "document.patch";
    let Some(held) = p.get("imageKeys").filter(|v| !v.is_null()) else { return Ok(None) };
    if images_given {
        return Err(bad(C, "imageKeys is what the journal records in place of images; give one or the other"));
    }
    let held = held
        .as_array()
        .filter(|a| a.len() <= MAX_PATCH_IMAGES)
        .ok_or_else(|| bad(C, format!("imageKeys is a list of at most {MAX_PATCH_IMAGES} picture keys")))?;
    let keys = held.iter().enumerate().map(|(i, k)| k.as_str().map(String::from).ok_or_else(|| bad(C, format!("imageKeys[{i}] is a picture's key"))));
    keys.collect::<Result<_>>().map(Some)
}

/// `document.patch`'s `imageKeys` (`held`, [`image_keys`]) on the patched `doc`: each must be a
/// picture `doc` holds in full (not a linked image's preview), so a replay runs only where the
/// pictures are; refused, naming the first that isn't. One a linked image of `doc` shows
/// (`shown`) gets the preview the run that gave it kept, when it has none (the picture came from
/// an embedded one) → the keys.
fn held_image_keys(doc: &mut Document, held: &[String], shown: &BTreeMap<String, Shown>) -> Result<Vec<String>> {
    const C: &str = "document.patch";
    for (i, k) in held.iter().enumerate() {
        if !doc.images.get(k).is_some_and(|b| !b.is_proxy()) {
            return Err(bad(
                C,
                format!(
                    "the document doesn't hold picture {k} (imageKeys[{i}]) in full, so this recorded patch can't play here; place or relink its picture first (or give its file in images)"
                ),
            ));
        }
    }
    let keys = held.to_vec();
    for k in &keys {
        if shown.get(k).is_some_and(|on| !on.linked.is_empty())
            && let Some(blob) = doc.images.get(k).filter(|b| b.proxy.is_none()).cloned()
        {
            super::links::store_image(doc, k, blob.with_proxy(), true);
        }
    }
    Ok(keys)
}

/// The most pictures one `document.patch` takes.
pub(crate) const MAX_PATCH_IMAGES: usize = 64;

/// `document.patch`'s `images`, each a picture file's bytes as base64, checked before any is
/// decoded: at most [`MAX_PATCH_IMAGES`], and as many bytes in all as link sources are bounded to.
fn patch_images(p: &Value) -> Result<Vec<&str>> {
    patch_images_within(p, crate::link_sources::MAX_SUPPLIED)
}

/// [`patch_images`] with at most `max` bytes of pictures in all, counted from their base64.
pub(crate) fn patch_images_within(p: &Value, max: usize) -> Result<Vec<&str>> {
    const C: &str = "document.patch";
    let Some(given) = p.get("images").filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let given = given.as_array().ok_or_else(|| bad(C, "images is a list of pictures, each its file's bytes as base64"))?;
    if given.len() > MAX_PATCH_IMAGES {
        return Err(bad(C, format!("at most {MAX_PATCH_IMAGES} images a patch")));
    }
    let given: Vec<&str> = given
        .iter()
        .enumerate()
        .map(|(i, v)| v.as_str().ok_or_else(|| bad(C, format!("images[{i}] is a picture file's bytes as base64"))))
        .collect::<Result<_>>()?;
    if given.iter().map(|d| d.len() / 4 * 3).sum::<usize>() > max {
        return Err(bad(C, format!("images are larger than {} MiB in all", max >> 20)));
    }
    Ok(given)
}

/// A linked image showing a key: its id and its link, and whether the patch left the link as it
/// was (the document before it showed the key with that link).
struct LinkedShow {
    id: NodeId,
    link: vectorcraft_doc::LinkInfo,
    untouched: bool,
}

/// What the images showing one key ask of its picture.
#[derive(Default)]
struct Shown {
    /// The pixel sizes they show it at.
    sizes: BTreeSet<(u32, u32)>,
    /// The linked ones.
    linked: Vec<LinkedShow>,
    /// Whether one is in a stored brush's art.
    in_brush_art: bool,
}

/// The keys the images of the patched `doc` show, those in its stored brushes' art too (as Relink
/// reaches them, [`super::links::with_brush_art`]). Keeping a picture changes no image, so it
/// holds once the pictures are kept. A linked image showing a key with a link that an image of
/// `before`, the document before the patch, showed it with (its subject aside, [`same_file`]) (in the layers, masks, definitions or
/// a stored brush's art) is one whose link the patch left as it was, wherever the patch put it.
fn shown_keys(doc: &Document, before: &Document) -> BTreeMap<String, Shown> {
    let mut was: HashMap<String, Vec<vectorcraft_doc::LinkInfo>> = HashMap::new();
    super::links::with_brush_art(before).visit_stored(|n, _| {
        if let NodeKind::Image(im) = &n.kind
            && let Some(link) = &im.link
        {
            was.entry(im.key.clone()).or_default().push(link.clone());
        }
    });
    let mut keys: BTreeMap<String, Shown> = BTreeMap::new();
    super::links::with_brush_art(doc).visit_stored(|n, place| {
        let NodeKind::Image(im) = &n.kind else { return };
        let shown = keys.entry(im.key.clone()).or_default();
        shown.sizes.insert((im.width, im.height));
        shown.in_brush_art |= matches!(place.root, vectorcraft_doc::StoredRoot::Mounted(_));
        if let Some(link) = &im.link {
            // The subject is the patch's to write for the file: a link that changed only that
            // still names the file it named.
            let untouched = was.get(&im.key).is_some_and(|links| links.iter().any(|l| same_file(l, link)));
            shown.linked.push(LinkedShow { id: n.id, link: link.clone(), untouched });
        }
    });
    keys
}

/// Whether links `a` and `b` describe one file as they record it: equal but for their subjects.
fn same_file(a: &vectorcraft_doc::LinkInfo, b: &vectorcraft_doc::LinkInfo) -> bool {
    vectorcraft_doc::LinkInfo { subject: None, ..a.clone() } == vectorcraft_doc::LinkInfo { subject: None, ..b.clone() }
}

/// A picture `document.patch` was given, read as `file.place` reads it (a file kept as it is as far
/// as its header; one stored re-encoded, such as a TIFF or PSD, decoded): its key, its file's hash
/// and length, and what reading it made.
struct GivenPicture {
    key: String,
    file: String,
    len: u64,
    unread: bool,
    blob: vectorcraft_doc::ImageBlob,
}

/// The pictures `given` kept in the patched `doc`, a linked image's with its preview as Relink
/// keeps it → their keys, in order. `shown` is [`shown_keys`] of `doc`. Each picture is read in turn
/// as [`GivenPicture`] says (a file kept as it is only as far as its header), and it is refused when
/// no image shows it or one that does has another pixel size.
/// Then each linked image the patch added or changed that shows a given picture must describe one
/// of the files given for its key, as Links finds a file: its link's `hash`, when it has one, is that file's (without one, any
/// file decoding to its key); its `size`, when it has one, is that file's length; and it records no
/// `modified` time or `sidecar` (only reading the file gives them, and Links trusts an unchanged
/// size and time without reading it). A linked image the patch left as it is is held to its link's
/// `hash` and `size` alone, and only where the document holds its key's preview and no more (its
/// picture is then the one given, which must be its file: keys are 64-bit hashes, which two files
/// can share). Last, each picture's pixels are decoded once to check that they can be read, and it
/// is kept.
fn keep_patch_images(doc: &mut Document, given: &[Vec<u8>], shown: &BTreeMap<String, Shown>) -> Result<Vec<String>> {
    const C: &str = "document.patch";
    if given.is_empty() {
        return Ok(vec![]);
    }
    let mut read = Vec::with_capacity(given.len());
    for (i, bytes) in given.iter().enumerate() {
        let unread = super::links::kept_unread(bytes);
        let r = super::fileio::raster_image(bytes).map_err(|e| bad(C, format!("images[{i}]: {e}")))?;
        let Some(on) = shown.get(&r.key) else {
            return Err(bad(C, format!("images[{i}] is shown by no image of the patched document (its key is {})", r.key)));
        };
        let (w, h) = (r.width, r.height);
        if let Some((iw, ih)) = on.sizes.iter().find(|&&size| size != (w, h)) {
            return Err(bad(
                C,
                format!("images[{i}] is {w} × {h} pixels, but an image showing it is {iw} × {ih}; write the image's width and height with its key"),
            ));
        }
        let file = vectorcraft_doc::links::hash_bytes(bytes);
        read.push(GivenPicture { key: r.key, file, len: bytes.len() as u64, unread, blob: r.blob });
    }
    let mut named = vec![];
    for (key, on) in shown.iter().filter(|(k, _)| read.iter().any(|g| &g.key == *k)) {
        // A link the patch left as it is still names its file: where the document holds only its
        // preview, the picture given becomes that file's pixels, so it must be the file the link
        // names (a key is a 64-bit hash of what is kept, which two files can share).
        let held = doc.images.get(key).is_some_and(|b| !b.is_proxy());
        for l in on.linked.iter().filter(|l| !l.untouched || !held) {
            check_given_link(l, key, &read)?;
            if l.untouched {
                named.push((key.as_str(), &l.link));
            }
        }
    }
    let keys: Vec<String> = read.iter().map(|g| g.key.clone()).collect();
    let order = store_order(&read, &named);
    let mut read: Vec<Option<GivenPicture>> = read.into_iter().map(Some).collect();
    for i in order {
        let Some(g) = read.get_mut(i).and_then(Option::take) else { continue };
        let linked = shown.get(&g.key).is_some_and(|on| !on.linked.is_empty());
        let blob = super::links::readable(g.blob, g.unread, linked).map_err(|e| bad(C, format!("images[{i}]: {e}")))?;
        super::links::store_image(doc, &g.key, blob, linked);
    }
    Ok(keys)
}

/// The order to keep the pictures `read` in (indexes into it): the first kept under a key is the
/// one the document holds ([`super::links::store_image`] keeps it), so for each key of `named`
/// (the keys of links the patch left as they are, the document holding only a preview, with the
/// link) the file its link names comes first; the others follow as given.
fn store_order(read: &[GivenPicture], named: &[(&str, &vectorcraft_doc::LinkInfo)]) -> Vec<usize> {
    let mut order: Vec<usize> = vec![];
    for &(key, link) in named {
        let Some(i) = read.iter().position(|g| g.key == key && names_file(link, g)) else { continue };
        if !order.iter().any(|&j| read.get(j).is_some_and(|g| g.key == key)) {
            order.push(i);
        }
    }
    let first = order.clone();
    order.extend((0..read.len()).filter(|i| !first.contains(i)));
    order
}

/// Whether `link` names the file of picture `g` by what it records: its hash (when it has one)
/// and its size (when it has one).
fn names_file(link: &vectorcraft_doc::LinkInfo, g: &GivenPicture) -> bool {
    link.hash.as_ref().is_none_or(|h| *h == g.file) && link.size.is_none_or(|s| s == g.len)
}

/// Linked image `l`, which shows `key`, describes the file of one of the pictures given (`read`)
/// as [`keep_patch_images`] asks: one the patch left as it is ([`LinkedShow::untouched`]) only by
/// its `hash` and `size`, which it keeps from reading its file with its time and sidecar.
fn check_given_link(l: &LinkedShow, key: &str, read: &[GivenPicture]) -> Result<()> {
    const C: &str = "document.patch";
    let (id, link) = (l.id.0, &l.link);
    let files: Vec<&GivenPicture> = read.iter().filter(|g| g.key == key).collect();
    let named: Vec<&GivenPicture> = files.iter().copied().filter(|g| link.hash.as_ref().is_none_or(|h| *h == g.file)).collect();
    if named.is_empty() {
        let given = match files.first() {
            _ if l.untouched => "; give the file it names".to_string(),
            Some(g) => format!("; write the link with the file's hash {} and size {}", g.file, g.len),
            None => String::new(),
        };
        return Err(bad(C, format!("linked image {id} shows {key}, but its link ({}) names another file than any given for it{given}", link.path)));
    }
    if let Some(size) = link.size.filter(|&s| !named.iter().any(|g| g.len == s)) {
        // A link without a hash takes any of the files given for its key: name each one's size.
        // Each size once, in the order given.
        let mut sizes: Vec<u64> = vec![];
        for g in &named {
            if !sizes.contains(&g.len) {
                sizes.push(g.len);
            }
        }
        let files = match (named.as_slice(), sizes.as_slice()) {
            ([one], _) => format!("its file is {} bytes", one.len),
            (_, [each]) => format!("the files given for it are {each} bytes each"),
            (_, sizes) => {
                let sizes: Vec<String> = sizes.iter().map(u64::to_string).collect();
                let (last, rest) = sizes.split_last().map_or((String::new(), &[][..]), |(l, r)| (l.clone(), r));
                format!("the files given for it are {} and {last} bytes", rest.join(", "))
            }
        };
        let fix = if l.untouched { "give the file it names" } else { "write its size or leave it out" };
        return Err(bad(C, format!("linked image {id}'s link ({}) records a size of {size} bytes, but {files}; {fix}", link.path)));
    }
    // A link the patch left as it is keeps what reading its file recorded.
    if !l.untouched && (link.modified.is_some() || link.sidecar.is_some()) {
        return Err(bad(
            C,
            format!(
                "linked image {id}'s link ({}) records a modified time or a sidecar's, which only reading its file gives; leave modified and sidecar out",
                link.path
            ),
        ));
    }
    Ok(())
}

/// `before` as reading its saved file would make it, with what reading noted, when that differs
/// from `before` (`None` when it does not).
fn as_read(before: &Document) -> std::result::Result<(Option<Box<Document>>, Vec<String>), vectorcraft_format::FormatError> {
    let mut d = before.clone();
    d.tidy_saved_selections();
    d.version = d.version.max(vectorcraft_doc::FORMAT_VERSION);
    let mut read = d.clone();
    let mut notes = vectorcraft_format::fix_read(&mut read)?;
    if read == d {
        return Ok((None, vec![]));
    }
    if let (Ok(a), Ok(b)) = (saved_form(&d), saved_form(&read))
        && let Some(at) = first_difference(&a, &b, String::new())
    {
        notes.insert(0, format!("the document was first made as reading its file makes it, which changed `{at}`"));
    }
    Ok((Some(Box::new(read)), notes))
}

/// The first key the patch wrote (`written`: each value's pointer and JSON) that the patched
/// document `doc` does not have, read from it: a key of no field, dropped by reading. A top-level
/// key the document keeps for a newer version only (`Document::extra`) counts as dropped too,
/// unless `base` kept it already. Where `doc` holds a value of another form than the one written
/// (a field read from either), nothing below it is compared.
fn unknown_key(doc: &Document, base: &Document, written: &[(String, Value)]) -> serde_json::Result<Option<String>> {
    if let Some(k) = doc.extra.keys().find(|k| !base.extra.contains_key(*k)) {
        return Ok(Some(format!("/{}", k.replace('~', "~0").replace('/', "~1"))));
    }
    if written.is_empty() {
        return Ok(None);
    }
    let out = serde_json::to_value(doc)?;
    for (at, w) in written {
        let Some(o) = out.pointer(at) else {
            // Absent from the model's JSON: a field the model leaves out at its default, or no field.
            if crate::schema::unknown_field(&out, at) {
                return Ok(Some(at.clone()));
            }
            // A field of the model written at its default: its own keys are checked too.
            if let Some(bad) = crate::schema::unknown_key_within(&out, at, w) {
                return Ok(Some(bad));
            }
            continue;
        };
        let mut stack = vec![(w, o, at.clone())];
        while let Some((w, o, at)) = stack.pop() {
            match (w, o) {
                (Value::Object(w), Value::Object(o)) => {
                    for (k, v) in w {
                        let here = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
                        match o.get(k) {
                            Some(x) => stack.push((v, x, here)),
                            None if crate::schema::unknown_field(&out, &here) => return Ok(Some(here)),
                            None => {
                                if let Some(bad) = crate::schema::unknown_key_within(&out, &here, v) {
                                    return Ok(Some(bad));
                                }
                            }
                        }
                    }
                }
                (Value::Array(w), Value::Array(o)) if w.len() == o.len() => {
                    stack.extend(w.iter().zip(o).enumerate().map(|(i, (v, x))| (v, x, format!("{at}/{i}"))));
                }
                _ => {}
            }
        }
    }
    Ok(None)
}

/// Give each artboard whose id another artboard has, or 0, or one `base` does not have that was
/// given out or deleted before ([`Document::retired_artboard_id`]), a fresh id; of those sharing
/// one, one `added` (by index) does not name keeps it. Answers the new ids.
fn fresh_artboard_ids(doc: &mut Document, base: &Document, added: impl Fn(usize) -> bool) -> Vec<u32> {
    let retired = doc.retired_artboard_id.get();
    let had: BTreeSet<u32> = base.artboards.iter().map(|a| a.id).collect();
    let mut taken = BTreeSet::new();
    let mut renumber = vec![];
    for pass in [false, true] {
        for (i, a) in doc.artboards.iter().enumerate().filter(|(i, _)| added(*i) == pass) {
            if a.id == 0 || (a.id <= retired && !had.contains(&a.id)) || !taken.insert(a.id) {
                renumber.push(i);
            }
        }
    }
    renumber.sort_unstable();
    let mut fresh = vec![];
    for i in renumber {
        let id = doc.next_artboard_id();
        if let Some(a) = doc.artboards.get_mut(i) {
            a.id = id;
            fresh.push(id);
        }
    }
    fresh
}

/// The first JSON Pointer where `a` and `b` differ, `None` when they don't.
fn first_difference(a: &Value, b: &Value, at: String) -> Option<String> {
    match (a, b) {
        _ if a == b => None,
        (Value::Object(x), Value::Object(y)) => x
            .iter()
            .find_map(|(k, v)| y.get(k).map_or(Some(format!("{at}/{k}")), |w| first_difference(v, w, format!("{at}/{k}"))))
            .or_else(|| y.keys().find(|k| !x.contains_key(*k)).map(|k| format!("{at}/{k}"))),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).enumerate().find_map(|(i, (v, w))| first_difference(v, w, format!("{at}/{i}")))
        }
        _ => Some(at),
    }
}

/// `doc`'s art, wherever it equals `before`'s, the very objects `before` holds, so the undo
/// history keeps one copy of what a patch did not change.
fn share_unchanged(doc: &mut Document, before: &Document) {
    fn share(n: &mut Arc<Node>, old: &Arc<Node>) {
        if Arc::ptr_eq(n, old) {
            return;
        }
        if **n == **old {
            *n = Arc::clone(old);
            return;
        }
        let Some(old_children) = old.children() else { return };
        let by_id: HashMap<NodeId, &Arc<Node>> = old_children.iter().map(|c| (c.id, c)).collect();
        if let Some(children) = Arc::make_mut(n).children_mut() {
            for c in children {
                if let Some(old) = by_id.get(&c.id) {
                    share(c, old);
                }
            }
        }
    }
    let old_layers: HashMap<NodeId, &Arc<Node>> = before.layers.iter().map(|l| (l.id, l)).collect();
    for l in &mut doc.layers {
        if let Some(old) = old_layers.get(&l.id) {
            share(l, old);
        }
    }
    for s in &mut doc.symbols {
        if let Some(old) = before.symbols.iter().find(|o| o.name == s.name) {
            share(&mut s.art, &old.art);
        }
    }
}

fn doc_schema(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.schema";
    // The document is read only for `at`.
    let document = || -> std::result::Result<Value, String> { shown_form(s.doc().map_err(|e| e.to_string())?).map_err(|e| e.to_string()) };
    crate::schema::answer(p, document).map_err(|e| bad(C, e))
}

/// Document Setup's units (also `document.setup {units}`).
fn set_units(s: &mut Session, p: &Value) -> Result<Value> {
    let u = str_param(p, "units").and_then(Unit::named).ok_or_else(|| bad("document.setUnits", "unknown units"))?;
    s.set_document_units(u)?;
    ok()
}

/// Switch Units: the unit after the document's in [`Unit::ALL`], wrapping around.
fn switch_units(s: &mut Session, _: &Value) -> Result<Value> {
    let now = s.doc()?.doc.units;
    let next = Unit::ALL.iter().position(|u| *u == now).and_then(|i| Unit::ALL.get((i + 1) % Unit::ALL.len())).copied().unwrap_or_default();
    s.set_document_units(next)?;
    Ok(json!({ "units": next.label() }))
}

/// The `artboard` param of the ruler origin commands: an artboard index, 0 when left out or null. A
/// value that is not a whole number is "`artboard` must be a whole number"; one past the artboards
/// is "index out of range".
fn artboard_param(s: &Session, p: &Value, c: &str) -> Result<usize> {
    let index = super::index_opt(p, "artboard", c)?.unwrap_or(0);
    if index >= s.doc()?.doc.artboards.len() {
        return Err(bad(c, "index out of range"));
    }
    Ok(index)
}

fn ruler_origin(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    // A document without artboards measures from its global zero point.
    let index =
        if d.artboards.is_empty() && p.get("artboard").is_none_or(Value::is_null) { 0 } else { artboard_param(s, p, "document.rulerOrigin")? };
    Ok(json!(s.doc()?.doc.ruler_origin_for(index)))
}

fn set_ruler_origin(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "document.setRulerOrigin";
    let origin = Point::new(f64_req(p, "x", C)?, f64_req(p, "y", C)?);
    let index = if s.doc()?.doc.rulers == RulerMode::Global && p.get("artboard").is_none_or(Value::is_null) { 0 } else { artboard_param(s, p, C)? };
    change_ruler_origin(s, index, Some(origin), "Ruler Origin")
}

fn reset_ruler_origin(s: &mut Session, p: &Value) -> Result<Value> {
    let index = artboard_param(s, p, "document.resetRulerOrigin")?;
    change_ruler_origin(s, index, None, "Reset Ruler Origin")
}

/// Move the rulers' zero point to `origin`, or back to artboard `index`'s top-left corner: the
/// document's (global rulers) or that artboard's (artboard rulers, kept as an offset from its
/// corner so it follows the artboard).
fn change_ruler_origin(s: &mut Session, index: usize, origin: Option<Point>, label: &str) -> Result<Value> {
    let d = &s.doc()?.doc;
    let global = d.rulers == RulerMode::Global;
    let corner = d.artboards.get(index).map(|ab| Point::new(ab.rect.x0, ab.rect.y0));
    let target = origin.or(corner).unwrap_or(Point::ZERO);
    if !target.is_finite() || target.x.abs() > crate::MAX_COORD || target.y.abs() > crate::MAX_COORD {
        return Err(EngineError::Other("result would exceed the canvas (coordinates out of range)".into()));
    }
    if global {
        if d.ruler_origin != target {
            s.edit(label, |d, _| {
                d.ruler_origin = target;
                Ok(())
            })?;
        }
        return Ok(json!(target));
    }
    let Some((id, corner)) = d.artboards.get(index).map(|ab| ab.id).zip(corner) else {
        return Err(bad("document.setRulerOrigin", "index out of range"));
    };
    let offset = Some(target - corner).filter(|o| *o != Vec2::ZERO);
    if d.artboard_ruler_origins.get(&id).copied() != offset {
        s.edit(label, |d, _| {
            // Origins of artboards that no longer exist go too.
            let ids: BTreeSet<u32> = d.artboards.iter().map(|ab| ab.id).collect();
            d.artboard_ruler_origins.retain(|id, _| ids.contains(id));
            match offset {
                Some(o) => d.artboard_ruler_origins.insert(id, o),
                None => d.artboard_ruler_origins.remove(&id),
            };
            Ok(())
        })?;
    }
    Ok(json!(target))
}

/// View › Rulers › Change to Global / Artboard Rulers.
fn global_rulers(s: &mut Session, p: &Value) -> Result<Value> {
    let current = s.doc()?.doc.rulers == RulerMode::Global;
    let global = match p.get("global") {
        None => !current,
        Some(v) => v.as_bool().ok_or_else(|| bad("view.globalRulers", "global must be true or false"))?,
    };
    if global != current {
        let label = if global { "Change to Global Rulers" } else { "Change to Artboard Rulers" };
        s.edit(label, |d, _| {
            d.rulers = if global { RulerMode::Global } else { RulerMode::Artboard };
            Ok(())
        })?;
    }
    Ok(json!({ "global": global }))
}

/// A typing session in progress (the Type tool previews the whole session as one interaction).
pub(crate) fn typing_in_progress(s: &Session) -> bool {
    s.active().and_then(|d| d.interaction.as_ref()).is_some_and(|it| it.label == "Typing" && it.preview.is_some())
}

/// The active document's interaction is a dialog's live preview ([`crate::Interaction::dialog_preview`]).
fn dialog_preview_open(s: &Session) -> bool {
    s.active().and_then(|d| d.interaction.as_ref()).is_some_and(|it| it.dialog_preview)
}

fn undo_group_begin(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "edit.undoGroup.begin";
    if s.previewing {
        return Err(bad(C, "an undo group does not begin in a preview"));
    }
    let label = match p.get("label") {
        None | Some(Value::Null) => None,
        Some(Value::String(l)) if !l.trim().is_empty() && l.chars().count() <= 200 => Some(l.trim().to_string()),
        Some(_) => return Err(bad(C, "`label` must be a non-empty name of at most 200 characters")),
    };
    s.explicit_undo_group = Some(label.clone());
    s.begin_named_undo_group(label);
    ok()
}

fn undo_group_end(s: &mut Session, p: &Value) -> Result<Value> {
    let cancel = switch_or(p, "cancel", false, "edit.undoGroup.end")?;
    if s.previewing {
        return Err(bad("edit.undoGroup.end", "an undo group does not end in a preview"));
    }
    s.end_undo_group(cancel);
    ok()
}

/// What is still in progress (typing, a drag) is a step of its own: keep it before the history
/// moves, so Undo takes back only that and Redo brings it back, instead of dropping it and undoing
/// the step before. As any new edit it ends the steps to redo, so Redo never swaps the document
/// under an interaction that would then preview on, or cancel to, the document from before (#1719).
/// A typing session also ends in the Type tool, whose caret and marked text (IME) must follow the
/// document. A preview that Real-time Drawing off left unapplied is applied first, as the tool's own
/// commit applies it; when it fails, the interaction is canceled. The applied preview's warning
/// goes to the running command's result or the tool's status messages, as the tool's own commit
/// reports it ([`Session::note_settled_warning`]). A dialog's live preview is canceled instead:
/// only the dialog's OK keeps its values. Commands that ran on the preview, such as Copy,
/// stay in the journal for their effects outside the document.
pub(crate) fn settle_interaction(s: &mut Session) -> Result<()> {
    s.put_back_interaction();
    if !s.previewing && dialog_preview_open(s) {
        return s.discard_dialog_preview();
    }
    let typing = typing_in_progress(s);
    match (!s.previewing).then(|| s.interaction_preview_for_commit()).flatten() {
        Some((cmd, p)) => match s.preview(&cmd, &p) {
            Ok(v) => {
                if let Some(w) = v.get("warning").and_then(Value::as_str) {
                    s.note_settled_warning(w);
                }
                s.commit_interaction()?
            }
            Err(_) => s.cancel_interaction()?,
        },
        None => s.commit_interaction()?,
    }
    if typing {
        s.set_tool_option("endTyping", &Value::Bool(true));
    }
    Ok(())
}

/// The document state that commands also change without an undo step: the perspective grid's view
/// options (whether it shows, Lock Grid, Lock Station Point, Snap to Grid and Show Rulers), its
/// active plane, the grid preferences, the export settings, and the current brush and symbol. Each
/// undo and redo step keeps it as the document on its other side had it
/// ([`crate::HistoryEntry::unrecorded`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unrecorded {
    grid: vectorcraft_doc::GridPrefs,
    export_settings: serde_json::Map<String, Value>,
    brush: Option<Value>,
    symbol: Option<Value>,
    options: [bool; 5],
    plane: Plane,
}

impl Unrecorded {
    pub(crate) fn of(d: &Document) -> Self {
        let g = PerspectiveGrid::current(d);
        Unrecorded {
            grid: d.grid.clone(),
            export_settings: d.export_settings.clone(),
            brush: d.unknown.get(vectorcraft_brush::CURRENT_KEY).cloned(),
            symbol: d.unknown.get(super::brushsym::CURRENT_SYMBOL).cloned(),
            options: [g.visible, g.locked, g.lock_station, g.snap, g.rulers],
            plane: g.plane,
        }
    }

    /// This state after a step from `step` to `back`: a part the step did not change stays as it is,
    /// and a part it changed is as in `back`.
    pub(crate) fn moved(&self, step: &Self, back: &Self) -> Self {
        fn pick<T: Clone + PartialEq>(back: &T, step: &T, now: &T) -> T {
            if back == step { now.clone() } else { back.clone() }
        }
        Unrecorded {
            grid: pick(&back.grid, &step.grid, &self.grid),
            export_settings: pick(&back.export_settings, &step.export_settings, &self.export_settings),
            brush: pick(&back.brush, &step.brush, &self.brush),
            symbol: pick(&back.symbol, &step.symbol, &self.symbol),
            options: std::array::from_fn(|i| pick(&back.options[i], &step.options[i], &self.options[i])),
            plane: pick(&back.plane, &step.plane, &self.plane),
        }
    }

    /// This state as `d` can have it: a current brush or symbol that `d` does not hold is as in `back`,
    /// the state that comes with `d`.
    pub(crate) fn held_by(mut self, d: &Document, back: &Self) -> Self {
        if self.brush != back.brush && self.brush.as_ref().and_then(Value::as_str).is_some_and(|n| vectorcraft_brush::find(d, n).is_none()) {
            self.brush = back.brush.clone();
        }
        if self.symbol != back.symbol && self.symbol.as_ref().and_then(Value::as_str).is_some_and(|n| !d.symbols.iter().any(|s| s.name == n)) {
            self.symbol = back.symbol.clone();
        }
        self
    }
}

/// Undo and redo bring back `d`; `step` is that state as the document on the step's other side had
/// it. A part the step did not change (`d` has it as `step` does) stays as it is in `now`, the
/// document before the undo or redo, since it changed after the step without an undo step. A part
/// the step changed comes back with `d`. Returns that state as `d` had it.
fn keep_unrecorded(now: &Document, step: &Unrecorded, d: &mut Arc<Document>) -> Unrecorded {
    let back = Unrecorded::of(d);
    put_unrecorded(Unrecorded::of(now).moved(step, &back), d);
    back
}

/// Give `d` the state `want`. A current brush or symbol that `d` does not hold stays as `d` has it.
/// So does the point Automatic Plane Positioning holds, which is let go when the active plane of
/// `want` is not the one it holds.
pub(crate) fn put_unrecorded(want: Unrecorded, d: &mut Arc<Document>) {
    let back = Unrecorded::of(d);
    let want = want.held_by(d, &back);
    if want == back {
        return;
    }
    let m = Arc::make_mut(d);
    for (key, v) in [(vectorcraft_brush::CURRENT_KEY, &want.brush), (super::brushsym::CURRENT_SYMBOL, &want.symbol)] {
        match v {
            Some(v) => m.unknown.insert(key.into(), v.clone()),
            None => m.unknown.remove(key),
        };
    }
    if (want.options, want.plane) != (back.options, back.plane) {
        let mut g = PerspectiveGrid::current(m);
        [g.visible, g.locked, g.lock_station, g.snap, g.rulers] = want.options;
        if g.plane != want.plane {
            g.plane = want.plane;
            g.inferred = None;
        }
        g.keep_positioning_valid();
        super::distortcmds::store_grid(m, &g);
    }
    m.grid = want.grid;
    m.export_settings = want.export_settings;
}

/// What Transform Again repeated at the history state Undo or Redo leaves, for the step they make:
/// `back`, what it repeated at the state they go to, becomes what it repeats when `follow` (General ›
/// Transform Again Follows Undo History) is on. Off, it stays as it is.
fn follow_transform_again(
    st: &mut crate::DocState,
    back: crate::history::TransformAgain,
    follow: bool,
    group_step: bool,
) -> crate::history::TransformAgain {
    let now = crate::history::TransformAgain::at(st);
    back.go_to(st, follow);
    if !group_step && st.undo_group.is_some() {
        let live = follow.then(|| st.live_transform_again());
        if let Some(group) = &mut st.undo_group {
            group.transform_again.moved(live, st.history_transform_again.clone());
        }
    }
    now
}

/// Keep what Undo (or Redo, without `undone`) of a step outside the open undo group leaves while a
/// scope that joined the group is open ([`crate::UndoGroup::moved_states`]). The step goes from `step`
/// to `back`, as [`keep_unrecorded`] takes and returns them.
fn note_moved_state(st: &mut crate::DocState, undone: bool, group_step: bool, step: &Unrecorded, back: &Unrecorded) {
    if !group_step
        && let Some(group) = &mut st.undo_group
        && !group.joined_scopes.is_empty()
    {
        for scope in &mut group.joined_scopes {
            scope.kept = scope.kept.moved(step, back).held_by(&st.doc, back);
        }
        group.moved_states.push(crate::interaction::MovedState { undone, selection: st.selection.clone() });
    }
}

/// The `transformAgainFollowsHistory` param of `edit.undo` and `edit.redo`: General › Transform
/// Again Follows Undo History when omitted, and off when an entry without it plays back.
fn follows_history(s: &Session, p: &Value, id: &str) -> Result<bool> {
    if !p.is_null() && !p.is_object() {
        return Err(bad(id, "params must be an object or null"));
    }
    switch_or(p, "transformAgainFollowsHistory", s.prefs.transform_again_follows_history && !s.replaying(), id)
}

/// Record [`follows_history`]'s value in the journal entry when it is on. Called after
/// [`settle_interaction`], whose preview would otherwise take the note.
fn note_follows_history(s: &mut Session, follow: bool) {
    if follow {
        s.note_journal("transformAgainFollowsHistory", json!(true));
    }
}

fn prune_reselect_target(st: &mut crate::DocState) {
    let Some(last) = &mut st.last_selection_cmd else { return };
    if last.target.is_some_and(|id| st.doc.node(id).is_none()) {
        last.undone_target = last.target.take();
    }
    if last.undone_target.is_some_and(|id| st.doc.node(id).is_some()) {
        last.target = last.undone_target.take();
    }
}

fn undo(s: &mut Session, p: &Value) -> Result<Value> {
    let follow = follows_history(s, p, "edit.undo")?;
    settle_interaction(s)?;
    note_follows_history(s, follow);
    let menu = s.menu.clone();
    let marks = s.gradient_marks();
    let paint = s.paint.clone();
    let appearance_item = s.active_appearance_item.clone();
    let st = s.doc_mut()?;
    let e = st.history.pop_undo().ok_or_else(|| EngineError::Other("nothing to undo".into()))?;
    s.history_steps += 1;
    let st = s.doc_mut()?;
    let (uid, restored) = (st.uid, e.gradient_marks);
    let marks = if let Some((_, after)) = &e.color_mode_paints { marks.matching_defaults(&paint, after) } else { marks };
    let group_step = st.undo_group.as_mut().is_some_and(|group| {
        let recorded = group.first.as_ref().is_some_and(|first| Arc::ptr_eq(first, &e.doc));
        if recorded {
            group.first = None;
        }
        recorded
    });
    let label = e.label.clone();
    let name = e.described();
    let costs = e.costs();
    let swatch_edits = e.swatch_edits.clone();
    let editing = st.doc.mask_edit.map(|m| m.layer);
    let editing_symbol = st.doc.symbol_edit.clone();
    let doc = std::mem::replace(&mut st.doc, e.doc);
    let back = keep_unrecorded(&doc, &e.unrecorded, &mut st.doc);
    let selection = std::mem::replace(&mut st.selection, Arc::unwrap_or_clone(e.selection));
    st.selections = st.selections.wrapping_add(1);
    let selection = shared_selection(selection, st.history.redo.last());
    let mut turned = crate::HistoryEntry::turned(e.label, doc, selection, &st.doc, costs);
    turned.group_redo = group_step;
    turned.swatch_edits = e.swatch_edits;
    turned.named = e.named;
    turned.effect = e.effect;
    turned.subject = e.subject;
    let restored_item = if e.appearance_item_changed { e.appearance_item } else { None };
    turned.appearance_item_changed = e.appearance_item_changed;
    turned.appearance_item_remaps = e.appearance_item_remaps;
    turned.appearance_item = restored_item.as_ref().map(|_| appearance_item);
    let paints = e.color_mode_paints.clone();
    turned.color_mode_paints = e.color_mode_paints;
    turned.gradient_marks = restored.map(|step| marks.undoing(step));
    turned.transform_again = follow_transform_again(st, e.transform_again, follow, group_step);
    // Move ordinary stamps for IDs the restored allocator can give to a new object.
    let previous_next_id = turned.doc.peek_next_id();
    turned.svg_source_targets = st.take_freed_svg_source_targets(previous_next_id);
    turned.recost_paints();
    st.history.push_redo(turned);
    st.history.trim();
    st.note_history_restore(previous_next_id);
    st.revision += 1;
    st.selection.prune(&st.doc);
    prune_reselect_target(st);
    // Guides locked and slices locked or hidden since the step was made stay deselected.
    crate::deselect_hidden(&menu, &st.doc, &mut st.selection);
    st.sync_new_art();
    super::maskedit::follow_history(st, editing);
    super::symboledit::follow_history(st, editing_symbol.as_ref());
    st.leave_isolation_if_gone();
    super::globaledit::follow_history(st);
    st.drop_stale_variables_highlight();
    note_moved_state(st, true, group_step, &e.unrecorded, &back);
    let restore_gradient_row = restored_item.is_none();
    if let Some(item) = restored_item {
        s.restore_appearance_item(item);
    }
    let paint_restored = paints.is_some();
    if let Some((before, _)) = paints {
        s.paint = before;
    }
    if let Some(marks) = restored {
        let after = s.paint.clone();
        s.restore_gradient_marks(uid, marks, paint_restored.then_some((&paint, &after)), restore_gradient_row);
    }
    s.deliver_swatch_changes(uid, &swatch_edits, Delivery::Undo);
    Ok(json!({ "undone": label, "name": name }))
}

fn redo(s: &mut Session, p: &Value) -> Result<Value> {
    let follow = follows_history(s, p, "edit.redo")?;
    settle_interaction(s)?;
    note_follows_history(s, follow);
    let menu = s.menu.clone();
    let marks = s.gradient_marks();
    let paint = s.paint.clone();
    let appearance_item = s.active_appearance_item.clone();
    let st = s.doc_mut()?;
    let e = st.history.pop_redo().ok_or_else(|| EngineError::Other("nothing to redo".into()))?;
    s.history_steps += 1;
    let st = s.doc_mut()?;
    let (uid, restored) = (st.uid, e.gradient_marks);
    let marks = if let Some((before, _)) = &e.color_mode_paints { marks.matching_defaults(&paint, before) } else { marks };
    let label = e.label.clone();
    let name = e.described();
    let costs = e.costs();
    let swatch_edits = e.swatch_edits.clone();
    let editing = st.doc.mask_edit.map(|m| m.layer);
    let editing_symbol = st.doc.symbol_edit.clone();
    let doc = std::mem::replace(&mut st.doc, e.doc);
    let back = keep_unrecorded(&doc, &e.unrecorded, &mut st.doc);
    let selection = std::mem::replace(&mut st.selection, Arc::unwrap_or_clone(e.selection));
    st.selections = st.selections.wrapping_add(1);
    let selection = shared_selection(selection, st.history.undo.last());
    let mut turned = crate::HistoryEntry::turned(e.label, doc, selection, &st.doc, costs);
    if e.group_redo
        && let Some(group) = &mut st.undo_group
    {
        group.first = Some(turned.doc.clone());
    }
    turned.swatch_edits = e.swatch_edits;
    turned.named = e.named;
    turned.effect = e.effect;
    turned.subject = e.subject;
    let restored_item = if e.appearance_item_changed { e.appearance_item } else { None };
    turned.appearance_item_changed = e.appearance_item_changed;
    turned.appearance_item_remaps = e.appearance_item_remaps;
    turned.appearance_item = restored_item.as_ref().map(|_| appearance_item);
    let paints = e.color_mode_paints.clone();
    turned.color_mode_paints = e.color_mode_paints;
    turned.gradient_marks = restored.map(|step| step.redoing(marks));
    turned.transform_again = follow_transform_again(st, e.transform_again, follow, e.group_redo);
    st.svg_source_targets.extend(e.svg_source_targets);
    let previous_next_id = turned.doc.peek_next_id();
    turned.recost_paints();
    st.history.push_undo(turned);
    st.history.trim();
    st.note_history_restore(previous_next_id);
    st.revision += 1;
    st.selection.prune(&st.doc);
    prune_reselect_target(st);
    crate::deselect_hidden(&menu, &st.doc, &mut st.selection);
    st.sync_new_art();
    super::maskedit::follow_history(st, editing);
    super::symboledit::follow_history(st, editing_symbol.as_ref());
    st.leave_isolation_if_gone();
    super::globaledit::follow_history(st);
    st.drop_stale_variables_highlight();
    note_moved_state(st, false, e.group_redo, &e.unrecorded, &back);
    let restore_gradient_row = restored_item.is_none();
    if let Some(item) = restored_item {
        s.restore_appearance_item(item);
    }
    let paint_restored = paints.is_some();
    if let Some((_, after)) = paints {
        s.paint = after;
    }
    if let Some(marks) = restored {
        let after = s.paint.clone();
        s.restore_gradient_marks(uid, marks, paint_restored.then_some((&paint, &after)), restore_gradient_row);
    }
    s.deliver_swatch_changes(uid, &swatch_edits, Delivery::Redo);
    Ok(json!({ "redone": label, "name": name }))
}

/// History panel › Clear History: removes the steps after the current state and the steps before
/// it, and leaves the document as it is. Typing or a drag still in progress is first kept as a
/// step, as Undo keeps it, so it is removed with the others and its change stays in the document.
fn clear_history(s: &mut Session, _: &Value) -> Result<Value> {
    settle_interaction(s)?;
    let st = s.doc_mut()?;
    let cleared = st.history.undo.len() + st.history.redo.len();
    st.history.clear();
    if let Some(last) = &mut st.last_selection_cmd {
        last.undone_target = None;
    }
    if let Some(group) = &mut st.undo_group {
        group.saved_redo.clear();
        group.earlier_redo.clear();
        group.undone_target = None;
    }
    st.revision += 1;
    Ok(json!({ "cleared": cleared }))
}

/// History panel › New Document from State: a new document with the art of a state, and without
/// the editing state that state may hold (opacity-mask or symbol editing, Puppet Warp pins, new art).
/// Its links point at the files the source finds, which may be in the source's folder away from
/// the links' paths. Later artboards in the two documents take their ids separately. A later save of the new document
/// over the file its art was read from asks first, as a save of the source does.
fn new_document_from_state(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "edit.newDocumentFromState";
    let created = date_param(p, "created", C)?;
    // The row as the panel lists it now, with a drag in progress on show: keeping it below
    // changes the rows.
    s.put_back_interaction();
    let st = s.doc()?;
    let chosen = match super::index_opt(p, "index", C)? {
        None => None,
        Some(row) => {
            let v = &p["index"];
            let now = st.interaction.as_ref().filter(|it| it.dialog_preview && !s.previewing).map_or(&st.doc, |it| &it.doc);
            Some(st.history.state(now, row).ok_or_else(|| bad(C, format!("no history state {v}")))?.clone())
        }
    };
    settle_interaction(s)?;
    let st = s.doc()?;
    let mut doc = Document::clone(chosen.as_ref().unwrap_or(&st.doc));
    let (imported_from, import_losses, opened_by) = (st.imported_from.clone(), st.import_losses.clone(), st.opened_by.clone());
    let base = super::links::LinkBase::of(st);
    if base.doc.is_some() {
        // Files are looked for within the asking caller's roots, else within those of the caller that opened the source.
        let roots = crate::file_access::current().or_else(|| opened_by.clone());
        crate::file_access::confine(roots.as_ref(), || super::links::with_found_paths(&mut doc, base));
    }
    // The copy's links keep their relative paths, which name places from the same file.
    let links_from = base.relative.map(str::to_string);
    doc.drop_edit_modes();
    if doc.pattern_edit.is_some() {
        super::patterncmds::finish_edit(&mut doc, &mut vectorcraft_doc::Selection::default())?;
    }
    doc.puppet = None;
    doc.new_art.set(Arc::default());
    let retired = vectorcraft_doc::RetiredArtboardId::default();
    retired.raise(doc.retired_artboard_id.get());
    doc.retired_artboard_id = retired;
    doc.title = s.next_untitled();
    doc.metadata.created = clock_date(s, "created", created);
    doc.metadata.modified = None;
    let i = s.add_document(doc, None);
    let st = s.doc_mut()?;
    st.imported_from = imported_from;
    st.import_losses = import_losses;
    st.links_from = links_from;
    st.opened_by = st.opened_by.take().or(opened_by);
    st.mark_unsaved();
    Ok(json!({ "index": i, "title": st.title() }))
}

/// `selection` for an undo (redo) step, sharing that of `like`, the step beside it, when the same.
fn shared_selection(selection: vectorcraft_doc::Selection, like: Option<&crate::HistoryEntry>) -> Arc<vectorcraft_doc::Selection> {
    match like {
        Some(l) if *l.selection == selection && l.selection.pen_endpoint.0 == selection.pen_endpoint.0 => l.selection.clone(),
        _ => Arc::new(selection),
    }
}

/// Selected top-level objects in paint order, dropping any whose ancestor is also selected.
///
/// Refused with [`super::brushsym::part_only`] while an object of a dynamic symbol instance's art
/// is selected ([`super::brushsym::selected_part`]): only the paint commands change that object,
/// and only its solid fill and stroke, so a command that gathers the selection here leaves the
/// instance as it is. Copy copies the instance whole ([`copy_cut_targets`]).
pub(crate) fn selected_roots(s: &Session) -> Result<Vec<NodeId>> {
    refuse_symbol_part(s)?;
    Ok(selection_roots(s.doc()?))
}

/// [`selected_roots`] of one document's selection, found once for each document version and set of selected
/// objects and kept on this thread: the menus' enabled checks read it many times for one selection.
pub(crate) fn selection_roots(st: &crate::DocState) -> Vec<NodeId> {
    let at = Arc::as_ptr(&st.doc);
    ROOTS.with_borrow_mut(|kept| {
        if let Some((doc, objects, roots)) = kept.as_ref()
            && doc.as_ptr() == at
            && *objects == st.selection.objects
        {
            return roots.clone();
        }
        #[cfg(test)]
        ROOTS_FOUND.set(ROOTS_FOUND.get() + 1);
        let (ids, paths) = placed_in_paint_order(&st.doc, &st.selection.objects);
        let roots = roots_placed(&st.doc, ids, &paths, |_, _| false);
        *kept = Some((Arc::downgrade(&st.doc), st.selection.objects.clone(), roots.clone()));
        roots
    })
}

/// The selected objects and roots of the last [`selection_roots`], with the document version they belong to. It is
/// held weakly, so its address is not reused while it is kept, and an edit in place moves it.
type KeptRoots = Option<(std::sync::Weak<Document>, Vec<NodeId>, Vec<NodeId>)>;

thread_local! {
    static ROOTS: std::cell::RefCell<KeptRoots> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many times [`selection_roots`] found the roots on this thread.
    static ROOTS_FOUND: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times [`selection_roots`] has found the roots on this thread.
#[cfg(test)]
pub(crate) fn roots_found() -> u64 {
    ROOTS_FOUND.get()
}

/// [`super::brushsym::part_only`] while an object of a dynamic symbol instance's art is selected:
/// for the commands that read the selected objects without [`selected_roots`]. A command that
/// changes nothing in the document ([`Session::reading`]) reads the instance instead.
pub(crate) fn refuse_symbol_part(s: &Session) -> Result<()> {
    if !s.reading && s.doc()?.selection.symbol_part.is_some() { Err(super::brushsym::part_only()) } else { Ok(()) }
}

/// [`refuse_symbol_part`] as a command's `enabled` check: the command is dimmed, and refused with
/// [`super::brushsym::part_only`]'s message, while an object of a dynamic symbol instance's art is
/// selected.
pub(crate) fn no_symbol_part(s: &Session) -> std::result::Result<(), String> {
    if !s.reading && s.active().is_some_and(|st| st.selection.symbol_part.is_some()) { Err(super::brushsym::part_only().to_string()) } else { Ok(()) }
}

/// [`selected_roots`] for the commands that move or reshape the art (Move, Transform, Rotate…): a
/// path of a compound path selected on its own (Group Selection, or in the isolated compound path)
/// is an object of its own, so the hole of a ring moves without the ring (#2441). Paint and the
/// rest still go to the compound path, which holds the paint. Refused while an object of a symbol
/// instance's art is selected, as [`selected_roots`] is: it moves with its instance only.
pub(crate) fn selected_roots_to_transform(s: &Session) -> Result<Vec<NodeId>> {
    refuse_symbol_part(s)?;
    let st = s.doc()?;
    let (ids, paths) = placed_in_paint_order(&st.doc, &st.selection.objects);
    Ok(roots_placed(&st.doc, ids, &paths, |_, _| true))
}

/// Shape Pathfinder can replace selected members of a Repeater's compound boundary in place.
pub(crate) fn selected_roots_for_pathfinder(s: &Session) -> Result<Vec<NodeId>> {
    refuse_symbol_part(s)?;
    let st = s.doc()?;
    let (ids, paths) = placed_in_paint_order(&st.doc, &st.selection.objects);
    Ok(roots_placed(&st.doc, ids, &paths, |compound, member| {
        paths
            .get(&member)
            .and_then(|p| p.split_last())
            .and_then(|(_, up)| up.split_last())
            .and_then(|(_, above)| st.doc.node_at(above))
            .is_some_and(|n| matches!(&n.kind, NodeKind::Repeat(r) if r.boundary().is_some_and(|b| b.id == compound)))
    }))
}

/// The objects of `objects` that are in `doc`, in paint order as
/// [`vectorcraft_doc::Selection::in_paint_order`] gives them, with their places in the tree. One
/// walk finds the places for both the order and [`roots_placed`] ([`roots_within`] after
/// `in_paint_order` walks the tree twice).
fn placed_in_paint_order(doc: &Document, objects: &[NodeId]) -> (Vec<NodeId>, HashMap<NodeId, Vec<usize>>) {
    let paths = doc.index_paths(objects.iter().copied());
    let mut ids: Vec<NodeId> = objects.iter().copied().filter(|id| paths.contains_key(id)).collect();
    ids.sort_by(|a, b| paths.get(a).cmp(&paths.get(b)));
    (ids, paths)
}

/// [`selected_roots`] for the selected objects inside the isolated object `root`
/// ([`super::inside_isolation`]): `root` itself and objects outside it are left out before the
/// objects held by another selected object are dropped. A selected path of a compound path stands
/// for its compound unless the compound is `root` or `members` is set (as in
/// [`selected_roots_to_transform`]). Refused while an object of a symbol instance's art is
/// selected, as [`selected_roots`] is.
pub(crate) fn selected_roots_inside(s: &Session, root: NodeId, members: bool) -> Result<Vec<NodeId>> {
    refuse_symbol_part(s)?;
    let st = s.doc()?;
    let (ids, paths) = placed_in_paint_order(&st.doc, &st.selection.objects);
    let ids = ids.into_iter().filter(|id| super::inside_isolation(&st.doc, root, *id)).collect();
    Ok(roots_placed(&st.doc, ids, &paths, |compound, _| members || compound == root))
}

/// The top-level objects among `ids` (in paint order): compound-path members stand for their
/// compound, and ids whose ancestor is also listed, and layers, are dropped.
pub(crate) fn roots_of(doc: &Document, ids: Vec<NodeId>) -> Vec<NodeId> {
    roots_within(doc, ids, |_, _| false)
}

/// [`roots_of`]; a compound path's member listed stays itself when `keep_member` holds for the
/// compound's id or the member's id.
fn roots_within(doc: &Document, ids: Vec<NodeId>, keep_member: impl Fn(NodeId, NodeId) -> bool) -> Vec<NodeId> {
    // Every id's place in the tree, found in one walk (a lookup per id is a walk per id).
    let paths = doc.index_paths(ids.iter().copied());
    roots_placed(doc, ids, &paths, keep_member)
}

/// [`roots_within`] with `paths`, the places of `ids` in `doc`'s tree, found already.
fn roots_placed(doc: &Document, ids: Vec<NodeId>, paths: &HashMap<NodeId, Vec<usize>>, keep_member: impl Fn(NodeId, NodeId) -> bool) -> Vec<NodeId> {
    // A compound-path member acts as its compound (compounds are one object).
    let mut sel: Vec<(NodeId, Option<Vec<usize>>)> = ids
        .into_iter()
        .map(|id| {
            let path = paths.get(&id);
            let parent = path.and_then(|p| p.split_last()).map(|(_, up)| up).filter(|up| !up.is_empty());
            match parent.and_then(|up| doc.node_at(up).map(|n| (up, n))) {
                Some((up, n)) if matches!(n.kind, vectorcraft_doc::NodeKind::Compound { .. }) && !keep_member(n.id, id) => (n.id, Some(up.to_vec())),
                _ => (id, path.cloned()),
            }
        })
        .collect();
    sel.dedup_by_key(|(id, _)| *id);
    without_inner(doc, sel)
        .filter(|(_, path)| path.as_deref().and_then(|p| doc.node_at(p)).is_some_and(|n| !n.is_layer()))
        .map(|(id, _)| id)
        .collect()
}

/// `ids` in the order given, less those whose ancestor is also listed: an object listed with a
/// group that holds it is dropped, as [`roots_of`] drops it from a selection. Nothing else is
/// dropped or replaced: unlike `roots_of`, it keeps layers, ids that aren't in the document and
/// compound-path members.
pub(crate) fn outermost(doc: &Document, ids: Vec<NodeId>) -> Vec<NodeId> {
    let paths = doc.index_paths(ids.iter().copied());
    let placed = ids.into_iter().map(|id| (id, paths.get(&id).cloned())).collect();
    without_inner(doc, placed).map(|(id, _)| id).collect()
}

/// The entries of `placed` (ids with their index paths) whose id has no ancestor among its ids.
fn without_inner(doc: &Document, placed: Vec<(NodeId, Option<Vec<usize>>)>) -> impl Iterator<Item = (NodeId, Option<Vec<usize>>)> + '_ {
    let listed: std::collections::HashSet<NodeId> = placed.iter().map(|(id, _)| *id).collect();
    placed.into_iter().filter(move |(_, path)| {
        let anc = path.as_deref().and_then(|p| doc.ancestry_at(p)).unwrap_or_default();
        !anc[..anc.len().saturating_sub(1)].iter().any(|a| listed.contains(a))
    })
}

/// The direct-selection flag and resolved root nodes for Copy and Cut operations. A compound-path
/// member selected on its own (whole, with Direct or Group Selection, or by some of its anchors or
/// segments) is taken as itself, so Copy copies it as an ordinary path and Cut removes it alone. The
/// compound is taken whole when it is selected, or when every one of its members is selected whole
/// outside isolation mode; in an isolated compound every member is taken as itself.
fn copy_cut_targets(s: &Session) -> Result<(bool, Vec<NodeId>)> {
    let st = s.doc()?;
    // The Pen and the Curvature tool leave the anchor they placed or edited selected: Copy takes
    // the whole path then (#2122), unless a selection tool Cmd lent them picked the anchors (#6123).
    let picked = s.lent_selection.as_ref().is_some_and(|(uid, sel)| *uid == st.uid && *sel == st.selection);
    let in_drawing_tool = matches!(s.tool_id(), "pen" | "curvature") && !picked;
    let direct = !in_drawing_tool && (!st.selection.anchors.is_empty() || !st.selection.segments.is_empty());
    let in_isolated_compound = st.isolation.is_some_and(|iso| st.doc.node(iso).is_some_and(|n| matches!(n.kind, NodeKind::Compound { .. })));
    // A member counts as selected whole when Copy would take it unchanged: no anchors or segments
    // of it are picked, the picked ones cover every segment, or a drawing tool's own anchor is
    // all that is picked.
    let selected: std::collections::HashSet<NodeId> = st.selection.objects.iter().copied().collect();
    let whole = |m: &vectorcraft_doc::Node| selected.contains(&m.id) && (!direct || super::clipboard::copied_whole(m, &st.selection));
    // Worked out once per compound: every selected member asks about its compound.
    let checked = std::cell::RefCell::new(std::collections::HashMap::new());
    let all_members_whole = |compound: NodeId| {
        *checked.borrow_mut().entry(compound).or_insert_with(|| {
            st.doc.node(compound).and_then(|n| n.children()).is_some_and(|members| !members.is_empty() && members.iter().all(|m| whole(m)))
        })
    };
    let (ids, paths) = placed_in_paint_order(&st.doc, &st.selection.objects);
    let roots = roots_placed(&st.doc, ids, &paths, |compound, _member| in_isolated_compound || !all_members_whole(compound));
    Ok((direct, roots))
}

/// Copy or Cut takes artboards: the Artboard tool is chosen, or the journal recorded the artboards
/// it took then.
fn takes_artboards(s: &Session, p: &Value) -> bool {
    s.tool_id() == "artboard" || p.get("selectedArtboards").is_some()
}

/// Copy or Cut of artboards: `selectedArtboards`, `art` and `lockedAndHidden` of `p`, or their
/// defaults from the Artboard tool, which the journal entry records.
fn copy_artboards(s: &mut Session, p: &Value, cut: bool) -> Result<Value> {
    let given: serde_json::Map<String, Value> =
        ["selectedArtboards", "art", "lockedAndHidden"].into_iter().filter_map(|key| p.get(key).map(|v| (key.to_string(), v.clone()))).collect();
    let given = Value::Object(given);
    super::panelcmds::boards_and_art_noted(s, &given, if cut { "edit.cut" } else { "edit.copy" })?;
    super::panelcmds::artboard_copy(s, &given, cut)
}

fn clipboard_node_on_artboard(node: &Node, doc: &Document, symbols: &SymbolBoxes<'_>) -> bool {
    if matches!(node.kind, NodeKind::Group { clip: false, .. }) && node.appearance.items.is_empty() && node.appearance.effects.is_empty() {
        return node.editing_children().iter().any(|child| clipboard_node_on_artboard(child, doc, symbols));
    }
    node.visual_bounds_with(symbols).is_some_and(|bounds| doc.artboard_for_bounds(bounds).is_some())
}

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    switch_or(p, "art", false, "edit.copy")?;
    // The Artboard tool copies its artboard (and the art on it).
    if takes_artboards(s, p) {
        return copy_artboards(s, p, false);
    }
    // With an object of a dynamic symbol instance's art selected, the instance is copied.
    let (direct, targets) = copy_cut_targets(s)?;
    let st = s.doc()?;
    // Selected ruler guides come along (#3226), as canvas guides: their layer and artboard stay
    // behind.
    let guides: Vec<vectorcraft_doc::Guide> = st
        .selection
        .guides
        .iter()
        .filter_map(|i| st.doc.ruler_guide(*i))
        .map(|g| vectorcraft_doc::Guide { layer: None, artboard: None, id: None, ..g })
        .collect();
    let roots = if st.selection.is_empty() && !guides.is_empty() { vec![] } else { targets };
    let mut clip = Clipboard::copy(st, &roots, direct);
    // Direct-selected anchors or segments that make no segment: nothing to copy, so the
    // clipboard keeps what it held.
    if direct && clip.nodes.is_empty() {
        return Ok(json!({ "copied": 0 }));
    }
    // Guides alone: the artboard the first one belongs to, or crosses, is where in-place pastes
    // measure from, as the objects' artboard is.
    if clip.nodes.is_empty()
        && let Some(g) = st.selection.guides.first().and_then(|i| st.doc.ruler_guide(*i))
    {
        // A guide crosses an artboard when the artboard's corners are not all on one side of it.
        let crosses = |r: craft_geom::Rect| {
            let offsets = [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)].map(|(x, y)| g.offset(Point::new(x, y)));
            offsets.iter().any(|o| *o <= 0.0) && offsets.iter().any(|o| *o >= 0.0)
        };
        let board =
            g.artboard.and_then(|id| st.doc.artboards.iter().find(|a| a.id == id)).or_else(|| st.doc.artboards.iter().find(|a| crosses(a.rect)));
        clip.source_artboard = board.map(|a| a.rect);
    }
    if let Some(value) = p.get("artboard") {
        let board = value
            .as_u64()
            .and_then(|v| st.doc.artboards.get(index(v)))
            .ok_or_else(|| bad("edit.copy", "`artboard` must be the index of an artboard of the document"))?;
        clip.source_artboard = Some(board.rect);
    }
    // Pasteboard art keeps its document coordinates in an in-place paste. A plain group's combined
    // bounds can straddle an artboard even when all of its members are on the pasteboard.
    if !clip.nodes.is_empty() {
        clip.source_artboard = clip.source_artboard.filter(|_| {
            let symbols = st.doc.symbol_boxes();
            clip.nodes.iter().any(|node| clipboard_node_on_artboard(node, &st.doc, &symbols))
        });
    }
    clip.guides = guides;
    s.clipboard = clip;
    s.note_copy();
    Ok(json!({ "copied": s.clipboard.nodes.len(), "guides": s.clipboard.guides.len() }))
}

fn cut(s: &mut Session, p: &Value) -> Result<Value> {
    switch_or(p, "art", false, "edit.cut")?;
    if takes_artboards(s, p) {
        return copy_artboards(s, p, true);
    }
    refuse_symbol_part(s)?;
    // Ruler guides selected on their own: Copy takes them, Clear removes them.
    if s.doc()?.selection.is_empty() {
        copy(s, p)?;
        return clear(s, &json!({}));
    }
    // Cut removes the same objects Copy takes: a compound member selected on its own, or the
    // whole compound when it is selected or every member is selected whole.
    let (direct, roots) = copy_cut_targets(s)?;
    let res = copy(s, p)?;
    if res.get("copied").and_then(Value::as_u64) == Some(0) {
        return Ok(res);
    }
    // The selected ruler guides it copied go with the objects, in the same undo step (#3226).
    if !direct { clear(s, &json!({ "ids": roots, "guides": true })) } else { cut_direct_selection(s, &roots) }
}

/// Remove the geometry copied by a direct-selection Cut, including selected guides in one edit.
/// Select every surviving piece while retaining intentional compound-path structure.
/// `roots` contains the copied targets: whole-object roots are removed in full, while partial paths
/// lose only the copied geometry. An exhausted partial path is removed, along with its compound
/// parent if now empty; a compound left with one member stays a compound path, as after Clear;
/// layers remain. Removed and replaced roots go through one [`super::pathops::Beside`], which
/// rebuilds each parent's children once when the roots are separate. Returns JSON `null` on
/// success, replacing direct-selection references with surviving object IDs.
fn cut_direct_selection(s: &mut Session, roots: &[NodeId]) -> Result<Value> {
    let st = s.doc()?;
    let sel = st.selection.clone();
    s.edit("Cut", |d, selection| {
        // The selected ruler guides were copied too (#3226): they go in the same undo step.
        let gone = selection.guides.clone();
        d.retain_guides(selection, |g| !g.id.is_some_and(|id| gone.contains(&id)));
        // The compound paths that hold a root; one left with no members goes too.
        let compounds: BTreeSet<NodeId> = roots
            .iter()
            .filter_map(|id| d.parent_of(*id).filter(|p| matches!(d.node(*p).map(|n| &n.kind), Some(NodeKind::Compound { .. }))))
            .collect();
        let mut survivors = vec![];
        let mut pieces = super::pathops::Beside::replacing(d, roots);
        for id in roots {
            let Some(node) = d.node(*id) else { continue };
            let has_direct = sel.anchors.contains_key(id) || sel.segments.contains_key(id);
            if !has_direct || node.path_data().is_none() {
                pieces.put(d, *id, vec![])?;
                continue;
            }
            let original = super::path::deletion_source(d, *id)?;

            let seg_refs = sel.segments.get(id);
            let anchor_refs = sel.anchors.get(id);
            let mut subpaths = Vec::new();
            let owned = std::mem::take(&mut super::path::path_mut(d, *id)?.subpaths);
            for (si, sp) in owned.into_iter().enumerate() {
                let cuts = super::clipboard::subpath_selected_segments(&sp, si, seg_refs, anchor_refs);
                if cuts.is_empty() {
                    subpaths.push(sp);
                } else if seg_refs.is_some_and(|segments| !segments.is_empty()) {
                    subpaths.extend(super::path::without_segments(sp, &cuts));
                } else {
                    // Picked anchors leave the path with their connections, as Clear removes them.
                    let gone: BTreeSet<usize> = anchor_refs.into_iter().flat_map(|refs| super::path::subpath_refs(refs, si)).collect();
                    subpaths.extend(super::path::without_anchors(sp, &gone));
                }
            }
            subpaths.retain(|sp| sp.anchors.len() >= 2);
            if subpaths.is_empty() {
                pieces.put(d, *id, vec![])?;
            } else {
                survivors.extend(super::path::replace_deleted_pieces(d, &mut pieces, original, subpaths)?);
            }
        }
        pieces.finish(d)?;
        let emptied: Vec<NodeId> = compounds.into_iter().filter(|p| d.node(*p).is_some_and(|n| n.children().is_some_and(|c| c.is_empty()))).collect();
        super::pathops::remove_each(d, &emptied)?;
        selection.set(survivors);
        selection.anchors.clear();
        selection.segments.clear();
        Ok(())
    })?;
    ok()
}

pub(super) fn clipped_ancestors(d: &Document, ids: impl IntoIterator<Item = NodeId>) -> BTreeSet<NodeId> {
    ids.into_iter().flat_map(|id| d.ancestry(id).unwrap_or_default()).filter(|id| d.node(*id).is_some_and(Node::clips)).collect()
}

pub(super) fn release_empty_clips(d: &mut Document, ids: BTreeSet<NodeId>) {
    for id in ids {
        if let Some(n) = d.node_mut(id)
            && n.children().is_some_and(|c| c.iter().all(|n| n.is_ruler_guide()))
        {
            n.set_clips(false);
        }
    }
}

fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    let guides = switch_or(p, "guides", false, "edit.clear")?;
    let keep_empty = switch_or(p, "keepEmpty", false, "edit.clear")?;
    switch_or(p, "keepJoined", false, "edit.clear")?;
    let explicit = if p.get("ids").is_some() { Some(checked_ids_param(s, p, "ids", "edit.clear")?) } else { None };
    // An object of a symbol instance's art can't be removed from the instance alone.
    if explicit.is_none() && s.doc()?.selection.symbol_part.is_some() {
        return Err(super::brushsym::part_only());
    }
    // Direct-selected anchors or segments: remove those, and any objects selected whole with them.
    if explicit.is_none() && (!s.doc()?.selection.anchors.is_empty() || !s.doc()?.selection.segments.is_empty()) {
        let keep_joined = keeps_paths_joined(s, p)?;
        return super::path::delete_anchors_joined(s, p, keep_joined);
    }
    // Selected ruler guides (selected on their own).
    if explicit.is_none() && s.doc()?.selection.is_empty() {
        return super::docmenu::guide_remove(s, &json!({}));
    }
    let st = s.doc()?;
    // Guides selected with the art go with it (not when ids are given, unless `guides` says so:
    // Cut, which names the objects it copied).
    let with_guides = explicit.is_none() || guides;
    let is_explicit = explicit.is_some();
    let targets = explicit.unwrap_or_else(|| st.selection.in_paint_order(&st.doc));
    // Keep the selected ids themselves, without promoting compound members. Delete a selected
    // ancestor just once; its selected descendants leave with it. Layers themselves are kept.
    let targets: BTreeSet<_> = targets.into_iter().filter(|id| st.doc.node(*id).is_some_and(|n| !n.is_layer())).collect();
    let ids: Vec<_> = targets
        .iter()
        .copied()
        .filter(|id| !st.doc.ancestry(*id).unwrap_or_default().iter().rev().skip(1).any(|ancestor| targets.contains(ancestor)))
        .collect();
    if ids.is_empty() {
        return ok();
    }
    s.edit("Clear", |d, sel| {
        let clipped = clipped_ancestors(d, ids.iter().copied());
        let emptied = if keep_empty { Vec::new() } else { emptied_compounds(d, &ids) };
        // A compound path inside another emptied one leaves with it.
        let outer: Vec<NodeId> = emptied
            .iter()
            .copied()
            .filter(|p| !d.ancestry(*p).unwrap_or_default().iter().rev().skip(1).any(|a| emptied.binary_search(a).is_ok()))
            .collect();
        d.remove_many(&ids)?;
        d.remove_many(&outer)?;
        if with_guides {
            let gone = sel.guides.clone();
            d.retain_guides(sel, |g| !g.id.is_some_and(|id| gone.contains(&id)));
        }
        release_empty_clips(d, clipped);
        if is_explicit {
            sel.remove_all(ids.iter().copied());
            sel.prune(d);
        } else {
            sel.clear();
        }
        Ok(())
    })?;
    ok()
}

/// The compound paths that deleting the objects `ids` together leaves with no members, sorted by
/// id: a compound path counts when each of its members is deleted or is such a compound path, so
/// a compound path holding only an emptied inner one is emptied too.
fn emptied_compounds(d: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let mut gone: BTreeSet<NodeId> = ids.iter().copied().collect();
    let mut emptied = BTreeSet::new();
    loop {
        let parents: BTreeSet<NodeId> = gone.iter().filter_map(|i| d.parent_of(*i)).filter(|p| !gone.contains(p)).collect();
        let found: BTreeSet<NodeId> = parents
            .into_iter()
            .filter(|p| d.node(*p).is_some_and(|n| matches!(n.kind, NodeKind::Compound { .. })))
            .filter(|p| d.children(Some(*p)).is_some_and(|k| k.iter().all(|n| gone.contains(&n.id))))
            .collect();
        if found.is_empty() {
            return emptied.into_iter().collect();
        }
        gone.extend(found.iter().copied());
        emptied.extend(found);
    }
}

/// Does Clear remove direct-selected anchors without opening their paths (`keepJoined` param, else
/// General › Delete Removes Anchor Points and Keeps Paths Joined)? Noted in the journal, so a
/// replay removes them the same way whatever the preference is at the time. A saved step without `keepJoined`
/// was recorded before the preference existed, so it opens the paths as it did then.
fn keeps_paths_joined(s: &mut Session, p: &Value) -> Result<bool> {
    let default = s.prefs.delete_keeps_paths_joined && !s.replaying();
    let on = switch_or(p, "keepJoined", default, "edit.clear")?;
    s.note_journal("keepJoined", json!(on));
    Ok(on)
}

/// Document ids scope node ids: two tabs may contain objects with the same node id.
fn drop_selection(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "edit.dropSelection";
    u64_req(p, "sourceDocument", CMD)?;
    let point = |key: &str| finite_numbers::<2>(&p[key]).ok_or_else(|| bad(CMD, format!("{key} must be [x, y] with finite coordinates")));
    let grab = point("grab")?;
    let at = point("at")?;
    let profile = super::colormgmt::PasteProfile::param(p, CMD)?;
    let clip = drop_clip(s, p, CMD)?;
    let bounds = clip.bounds().ok_or_else(|| bad(CMD, "the art has no bounds"))?;
    let center = bounds.center() + Vec2::new(at[0] - grab[0], at[1] - grab[1]);
    if !center.x.is_finite() || !center.y.is_finite() {
        return Err(bad(CMD, "result would exceed the canvas (coordinates out of range)"));
    }
    // A drop preserves the source colours even when the flyer has same-named swatches.
    let choices = SwatchChoices::parse(PasteMode::Drag.label(), &json!({"swatchConflict": "add"}))?;
    // Colors from another profile keep their numbers or convert, as `profileMismatch` says, else as
    // the policies say.
    let st = s.doc()?;
    let (converted, report) = super::colormgmt::paste_profiles(&clip, &st.doc, profile, true, clip.source_doc == Some(st.uid));
    let mut r = paste_clip(s, &json!({"center": [center.x, center.y]}), PasteMode::Drag, converted.as_ref().unwrap_or(&clip), &choices);
    if let Ok(v) = &mut r {
        report_paste_profiles(v, report);
    }
    r
}

/// The objects `ids` of the open document `sourceDocument` that `edit.dropSelection` drops, copied
/// as a clipboard is (errors name command `cmd`).
pub(crate) fn drop_clip(s: &Session, p: &Value, cmd: &str) -> Result<Clipboard> {
    let uid = u64_req(p, "sourceDocument", cmd)?;
    let source = s.documents().iter().find(|d| d.uid == uid).ok_or_else(|| bad(cmd, "that document is no longer open"))?;
    let key = "ids";
    let values = p[key].as_array().ok_or_else(|| bad(cmd, format!("{key} must be an array of non-negative integer object ids")))?;
    if values.is_empty() || values.len() > 10000 {
        return Err(bad(cmd, "ids must contain 1–10000 object ids"));
    }
    let ids = values
        .iter()
        .map(|value| value.as_u64().map(NodeId).ok_or_else(|| bad(cmd, format!("invalid object id {value}: expected a non-negative integer"))))
        .collect::<Result<Vec<_>>>()?;
    // Validate the entire batch in one walk; node ids are local to the source document.
    let paths = source.doc.index_paths(ids.iter().copied());
    if let Some(id) = ids.iter().find(|id| !paths.contains_key(id)) {
        return Err(EngineError::NoNode(*id));
    }
    Ok(Clipboard::copy(source, &roots_of(&source.doc, ids), false))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PasteMode {
    Offset,
    Front,
    Back,
    InPlace,
    AllArtboards,
    /// A graphic from the Libraries panel: centred where it is placed, as Paste centres.
    Library,
    Drag,
}

impl PasteMode {
    /// Return the user-visible action label for this insertion mode.
    fn label(self) -> &'static str {
        match self {
            PasteMode::Front => "Paste in Front",
            PasteMode::Back => "Paste in Back",
            PasteMode::InPlace => "Paste in Place",
            PasteMode::AllArtboards => "Paste on All Artboards",
            PasteMode::Offset => "Paste",
            PasteMode::Library => "Place from Library",
            PasteMode::Drag => "Drop Artwork",
        }
    }
}

fn paste(s: &mut Session, p: &Value, mode: PasteMode) -> Result<Value> {
    let choices = SwatchChoices::parse(mode.label(), p)?;
    if mode == PasteMode::Offset {
        check_numbers(p, &["dx", "dy"], "edit.paste")?;
    }
    let profile = super::colormgmt::PasteProfile::param(p, mode.label())?;
    // Taken out of the session for the edit (and put back whatever happens).
    let clip = std::mem::take(&mut s.clipboard);
    // Colors copied from a document with other profiles keep their numbers or convert
    // (Edit › Color Settings' policies, or `profileMismatch`). Paste on All Artboards leaves the
    // copied artboards, and so their backgrounds, behind.
    let (converted, report) = match s.doc() {
        Ok(st) => super::colormgmt::paste_profiles(&clip, &st.doc, profile, mode != PasteMode::AllArtboards, clip.source_doc == Some(st.uid)),
        Err(_) => (None, vec![]),
    };
    let mut r = paste_clip(s, p, mode, converted.as_ref().unwrap_or(&clip), &choices);
    s.clipboard = clip;
    if let Ok(v) = &mut r {
        report_paste_profiles(v, report);
    }
    r
}

fn report_paste_profiles(reply: &mut Value, report: Vec<Value>) {
    if report.iter().any(|line| line["blackPointCompensationSkipped"] == true) {
        reply["warning"] = json!(super::colormgmt::CMYK_BPC_WARNING);
    }
    if !report.is_empty() {
        reply["profileMismatch"] = json!(report);
    }
}

/// Place the objects of `clip` (a library graphic) into the active document centred on `center`,
/// as one undo step: their resources come along as a paste's do, a swatch whose name the document
/// gives another colour merged into the document's. In a CMYK document their RGB colors become
/// CMYK, as a paste's do ([`super::colormgmt::paste_profiles`]).
pub(crate) fn place_clip(s: &mut Session, clip: &Clipboard, center: craft_geom::Point) -> Result<Value> {
    let choices = SwatchChoices::parse(PasteMode::Library.label(), &json!({}))?;
    let st = s.doc()?;
    let (converted, _) = super::colormgmt::paste_profiles(clip, &st.doc, None, true, clip.source_doc == Some(st.uid));
    paste_clip(s, &json!({ "center": [center.x, center.y] }), PasteMode::Library, converted.as_ref().unwrap_or(clip), &choices)
}

/// The artboards Paste in Place, in Front or in Back puts a copy on, in artboard order: `artboard`
/// (the active one, #693), else `artboards`, else, while the Artboard tool is chosen with several
/// artboards selected, those (noted in the journal as `artboards`, so a replay pastes on the same
/// ones); `None` when none is named. A named value that is not a whole number (null included), a
/// named index that is not an artboard of the document, a repeated one or an empty list is an
/// error; every value is checked for its form before any is checked against the artboards.
fn paste_targets(s: &mut Session, p: &Value, cmd: &str) -> Result<Option<Vec<usize>>> {
    let n = s.doc()?.doc.artboards.len();
    let single = p.get("artboard").map(|v| v.as_u64().map(index).ok_or_else(|| bad(cmd, "`artboard` must be a whole number"))).transpose()?;
    let entries = match p.get("artboards") {
        Some(v) => {
            let list = v.as_array().filter(|a| !a.is_empty()).ok_or_else(|| bad(cmd, "`artboards` must be a list of artboard indices"))?;
            let all = list.iter().map(|i| i.as_u64().map(index)).collect::<Option<Vec<usize>>>();
            Some(all.ok_or_else(|| bad(cmd, "`artboards` must contain whole numbers"))?)
        }
        None => None,
    };
    if single.is_some_and(|i| i >= n) {
        return Err(bad(cmd, "`artboard` must be the index of an artboard of the document"));
    }
    let listed = match entries {
        Some(mut all) => {
            if all.iter().any(|i| *i >= n) {
                return Err(bad(cmd, "`artboards` names an artboard the document does not have"));
            }
            all.sort_unstable();
            if all.windows(2).any(|w| w[0] == w[1]) {
                return Err(bad(cmd, "`artboards` names an artboard twice"));
            }
            Some(all)
        }
        None => None,
    };
    if let Some(i) = single {
        return Ok(Some(vec![i]));
    }
    if listed.is_some() {
        return Ok(listed);
    }
    let picked = artboard_tool_picks(s);
    if picked.is_empty() {
        return Ok(None);
    }
    s.note_journal("artboards", json!(picked));
    Ok(Some(picked))
}

/// The artboards of the active document the Artboard tool has selected, in artboard order, while
/// that tool is chosen with two or more of them selected; otherwise none. Indices the document
/// does not have are left out.
pub(crate) fn artboard_tool_picks(s: &Session) -> Vec<usize> {
    if s.tool_id() != "artboard" {
        return Vec::new();
    }
    let n = s.active().map_or(0, |d| d.doc.artboards.len());
    let mut picked: Vec<usize> = s.tool_options_of("artboard")["selected"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()))
        .filter(|i| *i < n)
        .collect();
    picked.sort_unstable();
    picked.dedup();
    if picked.len() < 2 {
        picked.clear();
    }
    picked
}

/// Paste in Place, in Front or in Back onto artboards `targets`: one copy on each, where the objects
/// were on the artboard they were copied from. A copy from no artboard keeps its place on the first
/// target and its offset to that one on the others; without targets, the objects go where they were.
fn onto_artboards(doc: &Document, targets: Option<&[usize]>, clip: &Clipboard) -> Vec<Affine> {
    let rects: Vec<_> = targets.unwrap_or_default().iter().filter_map(|i| doc.artboards.get(*i)).map(|a| a.rect.origin()).collect();
    let Some(first) = rects.first().copied() else { return vec![Affine::IDENTITY] };
    let src = clip.source_artboard.map_or(first, |r| r.origin());
    rects.iter().map(|o| Affine::translate(*o - src)).collect()
}

/// Insert clipboard resources atomically in the active editable context using the requested placement mode.
fn paste_clip(s: &mut Session, p: &Value, mode: PasteMode, clip: &Clipboard, choices: &SwatchChoices) -> Result<Value> {
    let off = s.prefs.paste_offset;
    let boards_at = match p.get("artboardsAt") {
        Some(v) if mode == PasteMode::Offset => Some(
            point_param(p, "artboardsAt")
                .filter(|c| v.as_array().is_some_and(|a| a.len() == 2) && c.x.is_finite() && c.y.is_finite())
                .ok_or_else(|| bad("edit.paste", "`artboardsAt` must be [x, y]"))?,
        ),
        _ => None,
    };
    let targets = match mode {
        PasteMode::Front => paste_targets(s, p, "edit.pasteInFront")?,
        PasteMode::Back => paste_targets(s, p, "edit.pasteInBack")?,
        PasteMode::InPlace => paste_targets(s, p, "edit.pasteInPlace")?,
        _ => None,
    };
    let st = s.doc()?;
    let same_doc = clip.source_doc == Some(st.uid);
    let parent = st.target_parent_for_path()?;
    // Copied artboards come back with their art: together right of the last artboard, as they lay,
    // or centered on `artboardsAt`, or where they were (Paste in Place, in Front, in Back). Paste on
    // All Artboards pastes only the art.
    let boards = clip.artboards.iter().map(|a| a.rect).reduce(|a, b| a.union(b)).filter(|_| mode != PasteMode::AllArtboards).map(|all| {
        let dv = match (mode, boards_at) {
            (PasteMode::Offset, Some(c)) => c - all.center(),
            (PasteMode::Offset, None) => super::panelcmds::beside_artboards(&st.doc, all),
            _ => Vec2::ZERO,
        };
        (&clip.artboards, dv)
    });
    // Drawing modes (#3705): Draw Inside puts what Paste, Paste in Place and Paste on All
    // Artboards bring inside the object it draws into; Draw Behind puts what Paste in Place and
    // Paste on All Artboards bring behind the selection, as Paste in Back does. Paste in Front and
    // Paste in Back keep their own places, and copied artboards' art goes back into its layers.
    let modal = boards.is_none() && matches!(mode, PasteMode::Offset | PasteMode::InPlace | PasteMode::AllArtboards);
    // (Only with objects to paste: an artboard copied without art makes no clip group.)
    let inside = s.draw_inside.filter(|t| modal && !clip.nodes.is_empty() && s.draw_mode == crate::DrawMode::Inside && st.doc.node(*t).is_some());
    let behind = modal && mode != PasteMode::Offset && s.draw_mode == crate::DrawMode::Behind;
    let (front, back) = (mode == PasteMode::Front, mode == PasteMode::Back || behind);
    // Paste Remembers Layers (not while isolating a group: pastes stay in it, nor in Draw
    // Inside); an artboard's art always goes back into its layers.
    // A drop goes into the current editable insertion context, not a same-named source layer.
    let remember = mode != PasteMode::Drag
        && inside.is_none()
        && (st.doc.paste_remembers_layers || boards.is_some())
        && parent.is_some_and(|p| st.doc.node(p).is_some_and(Node::is_layer));
    // Screen print marks copied with an artboard that is pasted once go back into the marks layer,
    // locked or hidden as it is.
    let pasted_once: Vec<u32> = match boards {
        Some((all, _)) => all.iter().map(|a| a.id).filter(|id| all.iter().filter(|a| a.id == *id).count() == 1).collect(),
        None => vec![],
    };
    let marks: Vec<bool> = clip.nodes.iter().map(|n| super::addons::screen_marks_of(n, &pasted_once)).collect();
    // Each object's remembered layer, found before anything is pasted: a hidden or locked one
    // refuses the whole paste.
    let remembered = if remember { remembered_layers(&st.doc, &clip.source_layers, &marks, same_doc)? } else { vec![] };
    // Front/back: relative to the selection (top-most / bottom-most selected object); with
    // nothing selected, the top / bottom of the current layer. Art other than paths goes beside
    // the compound path that holds the selected object, not into it.
    let anchor = if front || back {
        let order = st.selection.in_paint_order(&st.doc);
        let a = if front { order.last() } else { order.first() };
        let isolated_compound = st.isolation.is_some_and(|iso| st.doc.node(iso).is_some_and(|n| matches!(n.kind, NodeKind::Compound { .. })));
        let can_enter_compound = clip.nodes.iter().all(|n| matches!(n.kind, NodeKind::Path { .. }))
            || (isolated_compound && clip.nodes.iter().all(|n| matches!(n.kind, NodeKind::Path { .. } | NodeKind::Compound { .. })));
        a.map(|id| paste_anchor(&st.doc, *id, can_enter_compound)).and_then(|id| st.doc.position(id))
    } else {
        None
    };
    let placements: Vec<Affine> = match (mode, boards) {
        (_, Some((_, dv))) => vec![Affine::translate(dv)],
        (PasteMode::Offset | PasteMode::Library | PasteMode::Drag, None) => vec![match point_param(p, "center") {
            Some(c) => clip.bounds().map_or(Affine::IDENTITY, |b| Affine::translate(c - b.center())),
            None => Affine::translate((number_or(p, "dx", off, mode.label())?, number_or(p, "dy", off, mode.label())?)),
        }],
        (PasteMode::AllArtboards, None) => {
            let src = clip.source_artboard.or_else(|| st.doc.artboards.first().map(|a| a.rect)).map(|r| r.origin()).unwrap_or_default();
            st.doc.artboards.iter().map(|a| Affine::translate(a.rect.origin() - src)).collect()
        }
        // In place, in front, in back: onto the active artboard when the UI names it, or onto each
        // artboard the Artboard tool has selected.
        _ => onto_artboards(&st.doc, targets.as_deref(), clip),
    };
    // Guides alone don't follow a plain paste's offset or the view centre: they stay where they
    // were. With objects they move as the objects do.
    let guide_placements: Vec<Affine> = if !clip.nodes.is_empty() || !matches!(mode, PasteMode::Offset | PasteMode::Library | PasteMode::Drag) {
        placements.clone()
    } else {
        vec![Affine::IDENTITY]
    };
    let (ids, imported, artboards, into) = s.edit(mode.label(), |d, sel| {
        // Converted colors are compared with the document's resources, as another document's are
        // (`Clipboard::import_into`); its images are still the document's own.
        let mut imported = clip.import_into(d, choices, same_doc)?;
        // Draw Inside: the clip group of the object drawn into, made on the first paste.
        let into = inside.map(|t| super::create::draw_inside_group(d, t)).transpose()?;
        let made_boards: Vec<(u32, usize)> = boards
            .into_iter()
            .flat_map(|(all, dv)| all.iter().map(move |a| (a, dv)))
            .map(|(a, dv)| (a.id, super::panelcmds::push_artboard_copy(d, a, a.rect + dv)))
            .collect();
        let artboards: Vec<usize> = made_boards.iter().map(|(_, i)| *i).collect();
        // Screen print marks copied with an artboard pasted once belong to the pasted artboard.
        let board_ids: Vec<(u32, u32)> = made_boards
            .iter()
            .filter(|(src, _)| made_boards.iter().filter(|(s, _)| s == src).count() == 1)
            .filter_map(|(src, i)| d.artboards.get(*i).map(|a| (*src, a.id)))
            .collect();
        // The layers made for remembered layers the document lacks, by parent and name.
        let mut made = HashMap::new();
        // The marks layer made for screen print marks, kept apart from ordinary layers of its name.
        let mut made_marks: HashMap<(Option<NodeId>, String), NodeId> = HashMap::new();
        // Objects pasted into each parent so far (keeps their order in front and back pastes).
        let mut placed: BTreeMap<Option<NodeId>, usize> = BTreeMap::new();
        let mut new_ids = vec![];
        for xf in placements {
            for (k, n) in clip.nodes.iter().enumerate() {
                let mut c = d.reid(n);
                // A pasted object never goes in as a clip group's clipping path, so a copied clipping
                // path comes back as an ordinary path that the path commands work on (#9227).
                c.set_clipping_path(false);
                // A pasted symbol set packs from the density recorded for it at Copy.
                d.carry_set_densities(n, &c, &clip.set_densities);
                imported.apply(&mut c, d);
                let marks = board_ids.iter().any(|(from, to)| super::addons::retag_screen_marks(&mut c, *from, *to));
                let sc = vectorcraft_doc::Scaling { patterns: mode == PasteMode::Drag, ..Default::default() };
                if xf != Affine::IDENTITY {
                    // A cross-document drag carries the graphic's appearance with it,
                    // including the pattern phase, independently of transform-tool settings.
                    c.transform(xf, sc);
                }
                let layer = match remembered.get(k) {
                    Some(Some(Remembered::Layer(l))) => Some(*l),
                    Some(Some(Remembered::Make { parent, names })) => make_remembered(d, &mut made, &mut made_marks, marks, *parent, names)?,
                    _ => None,
                };
                // In a clip group or a clipping layer the bottom child is the clipping path: art pasted
                // in back goes above it, not below it.
                let floor = |d: &Document, par: Option<NodeId>| usize::from(par.and_then(|p| d.node(p)).is_some_and(Node::clips));
                let (par, idx) = match (into, anchor, layer) {
                    // Inside the object Draw Inside draws into, on top of what is in it already.
                    (Some(group), ..) => (Some(group), usize::MAX),
                    // Next to the anchor, unless the object goes back to another layer.
                    (None, Some((par, i, _)), l) if l.is_none() || l == par => {
                        let k = placed.get(&par).copied().unwrap_or(0);
                        (par, if front { i + 1 + k } else { i.max(floor(d, par)) + k })
                    }
                    (None, _, l) => {
                        let par = l.or(parent);
                        (par, if back { floor(d, par) + placed.get(&par).copied().unwrap_or(0) } else { usize::MAX })
                    }
                };
                *placed.entry(par).or_default() += 1;
                let compound_par = par.filter(|p| d.node(*p).is_some_and(|n| matches!(n.kind, NodeKind::Compound { .. })));
                if let Some(par_id) = compound_par {
                    match c.kind {
                        NodeKind::Compound { children, .. } => {
                            let count = children.len();
                            for (offset, child) in children.into_iter().enumerate() {
                                let mut child_node = Arc::unwrap_or_clone(child);
                                let child_id = d.alloc_id();
                                child_node.id = child_id;
                                child_node.appearance = Default::default();
                                if let NodeKind::Path { live, .. } = &mut child_node.kind {
                                    *live = None;
                                }
                                if child_node.extras().pixel_aligned {
                                    child_node.extras_mut().pixel_aligned = false;
                                }
                                let insert_idx = if idx == usize::MAX { usize::MAX } else { idx.saturating_add(offset) };
                                new_ids.push(d.insert(par, insert_idx, child_node)?);
                            }
                            if count > 1 {
                                *placed.entry(par).or_default() += count - 1;
                            }
                        }
                        NodeKind::Path { .. } => {
                            c.appearance = Default::default();
                            if let NodeKind::Path { live, .. } = &mut c.kind {
                                *live = None;
                            }
                            // A path inside a compound path snaps with the compound path, whose property it takes.
                            if c.extras().pixel_aligned {
                                c.extras_mut().pixel_aligned = false;
                            }
                            new_ids.push(d.insert(par, idx, c)?);
                        }
                        _ => {
                            let outer_par = d.parent_of(par_id);
                            let beside_idx = d.position(par_id).map(|(_, i, _)| i + 1).unwrap_or(usize::MAX);
                            let offset = *placed.entry(outer_par).or_default();
                            *placed.entry(outer_par).or_default() += 1;
                            let insert_idx = if beside_idx == usize::MAX { usize::MAX } else { beside_idx.saturating_add(offset) };
                            super::object::keep_pixel_aligned(&mut c, sc);
                            new_ids.push(d.insert(outer_par, insert_idx, c)?);
                        }
                    }
                } else {
                    super::object::keep_pixel_aligned(&mut c, sc);
                    super::buildcmds::clear_part_name(d, par, &mut c);
                    new_ids.push(d.insert(par, idx, c)?);
                }
            }
        }
        for id in &new_ids {
            super::object::keep_compound_aligned(d, *id, vectorcraft_doc::Scaling::default());
        }
        // A pasted graph whose design the document has under the same name draws with the document's,
        // in the pasted objects and in the art of the symbols the paste added.
        if !imported.kept_designs.is_empty() {
            super::graph::redraw_with_designs(d, &new_ids, &imported.kept_designs)?;
            super::graph::redraw_symbols_with_designs(d, &imported.added_symbols, &imported.kept_designs);
        }
        // The graphs already in the document that draw with a design the paste added are drawn
        // again with it; the pasted ones already draw with it.
        if !imported.added_designs.is_empty() {
            super::graph::refresh_graphs(d, &imported.added_designs, &new_ids, &imported.added_symbols)?;
        }
        sel.set(new_ids.iter().copied());
        // Copied ruler guides (#3226): on the layer new art goes to, moved as the objects are (a
        // paste of guides alone keeps them where they were, but onto another artboard or every
        // artboard as the in-place pastes put art); they are selected with the objects.
        let guide_layer = parent.and_then(|p| if d.node(p).is_some_and(Node::is_layer) { Some(p) } else { d.layer_containing(p) });
        for xf in &guide_placements {
            let dv = xf.translation();
            for g in &clip.guides {
                let pos = g.moved(dv).pos;
                if pos.is_finite() {
                    sel.guides.push(d.add_ruler_guide(&vectorcraft_doc::Guide { pos, layer: guide_layer, ..g.clone() }));
                }
            }
        }
        // Pasted type arrives without the layout bounds cache: fill it so boxes and alignment are
        // right away (opening the file later would, but paste must not depend on a reopen).
        super::typecmd::refresh_bounds_of(d, &new_ids);
        Ok((new_ids, imported, artboards, into))
    })?;
    if let (Some(target), Some(group)) = (inside, into) {
        super::create::isolate_draw_inside_group(s, target, group)?;
    }
    // The Artboard tool selects the pasted artboards, the first one active.
    if !artboards.is_empty() && s.tool_id() == "artboard" {
        s.set_tool_option("selected", &json!(artboards));
    }
    Ok(json!({
        "ids": ids.iter().map(|i| i.0).collect::<Vec<_>>(),
        "guides": clip.guides.len() * guide_placements.len(),
        "artboard": artboards.first(),
        "artboards": artboards,
        "added": imported.added,
        "merged": imported.merged,
        "renamed": imported.renamed,
        "warnings": imported.warnings,
    }))
}

/// What pasted art goes beside: `id`, or the compound path holding it when the art cannot enter
/// the compound path (a compound path holds paths only; compound paths unpack into isolated compounds).
fn paste_anchor(doc: &Document, id: NodeId, can_enter_compound: bool) -> NodeId {
    match doc.parent_of(id) {
        Some(p) if !can_enter_compound && doc.node(p).is_some_and(|n| matches!(n.kind, vectorcraft_doc::NodeKind::Compound { .. })) => p,
        _ => id,
    }
}

/// Where Paste Remembers Layers puts an object: a layer or sublayer of the document, or new
/// layers `names`, each inside the one before, the first under `parent` (none: on top).
#[derive(Clone, Debug, PartialEq)]
enum Remembered {
    Layer(NodeId),
    Make { parent: Option<NodeId>, names: Vec<String> },
}

/// [`remembered_layer`] for each object's source layer, worked out once for each layer. The objects
/// `marks` marks are screen print marks groups, which may go back into the marks layer while it
/// is locked or hidden.
fn remembered_layers(d: &Document, sources: &[Option<SourceLayer>], marks: &[bool], same_doc: bool) -> Result<Vec<Option<Remembered>>> {
    let mut found: HashMap<(&SourceLayer, bool), Remembered> = HashMap::new();
    sources
        .iter()
        .enumerate()
        .map(|(k, src)| {
            // A marks group goes into the marks layer even when the layer it was copied from has
            // no name.
            if marks.get(k).copied().unwrap_or(false) && src.is_none() {
                return Ok(Some(marks_layer_target(d)));
            }
            let Some(src) = src else { return Ok(None) };
            let key = (src, marks.get(k).copied().unwrap_or(false));
            if let Some(r) = found.get(&key) {
                return Ok(Some(r.clone()));
            }
            let r = remembered_layer(d, src, key.1, same_doc)?;
            found.insert(key, r.clone());
            Ok(Some(r))
        })
        .collect()
}

/// The layer `src` names in `d`. In the document it was copied from, the layer that held the
/// object is kept while it is there with its name, wherever it was moved; else the layers around
/// it still where they were (by id) are kept. Below them, and in another document from the top,
/// each name is matched among the layers inside the one above (the topmost of the same name whose
/// layers match the most names, a shown and unlocked one first). The names left unmatched are
/// made. A matched layer that is hidden or locked, or inside one that is, is an error. A screen
/// print marks group (`marks`) goes into the document's marks layer, locked or hidden as it is,
/// or into a new top-level marks layer when the document has none.
fn remembered_layer(d: &Document, src: &SourceLayer, marks: bool, same_doc: bool) -> Result<Remembered> {
    // A marks group goes into the document's marks layer, never into an ordinary layer of the
    // same name.
    if marks {
        return Ok(marks_layer_target(d));
    }
    let held = |id: &NodeId| d.node(*id).is_some_and(|n| n.is_layer() && n.name.as_ref() == src.names.last());
    let kept = if same_doc && src.ids.last().is_some_and(held) {
        src.ids.len()
    } else if same_doc {
        (1..=src.ids.len())
            .rev()
            .find(|&j| d.node(src.ids[j - 1]).is_some_and(Node::is_layer) && d.ancestry(src.ids[j - 1]).is_some_and(|a| a == src.ids[..j]))
            .unwrap_or(0)
    } else {
        0
    };
    let rest = &src.names[kept..];
    let (end, matched, _) = named_chain(d, kept.checked_sub(1).map(|j| src.ids[j]), rest);
    if let Some(l) = end
        && !d.ancestry(l).is_some_and(|a| a.iter().all(|i| d.node(*i).is_some_and(|n| n.visible && !n.locked)))
    {
        return Err(EngineError::Other("the target layer is locked or hidden".into()));
    }
    Ok(match end {
        Some(l) if matched == rest.len() => Remembered::Layer(l),
        parent => Remembered::Make { parent, names: rest[matched..].to_vec() },
    })
}

/// Where a screen print marks group goes: the document's marks layer, locked or hidden as it is,
/// or a new top-level marks layer when the document has none.
fn marks_layer_target(d: &Document) -> Remembered {
    match super::addons::screen_marks_layer(d) {
        Some(l) => Remembered::Layer(l),
        None => Remembered::Make { parent: None, names: vec![super::addons::SCREEN_MARKS_LAYER.to_string()] },
    }
}

/// The deepest chain of layers inside `parent` (none: the top level) named `names` one inside the
/// other: its last layer (`parent` when none matches), how many names it matched and whether all
/// its layers are shown and unlocked. Of chains as deep, the topmost shown and unlocked one wins.
fn named_chain(d: &Document, parent: Option<NodeId>, names: &[String]) -> (Option<NodeId>, usize, bool) {
    let mut best = (parent, 0, true);
    let Some((name, rest)) = names.split_first() else { return best };
    let siblings = match parent {
        None => Some(&d.layers),
        Some(p) => d.node(p).and_then(Node::children),
    };
    // Ordinary art never goes into the screen print marks layer by its name.
    let marks_layer = parent.is_none().then(|| super::addons::screen_marks_layer(d)).flatten();
    for l in siblings.into_iter().flatten().rev().filter(|l| l.is_layer() && l.name.as_deref() == Some(name.as_str()) && Some(l.id) != marks_layer) {
        let (end, n, open) = named_chain(d, Some(l.id), rest);
        let chain = (end, n + 1, open && l.visible && !l.locked);
        if (chain.1, chain.2) > (best.1, best.2) {
            best = chain;
        }
    }
    best
}

/// Makes the layers of a `Remembered::Make` for one pasted object. The marks layer for a screen
/// print marks group (`marks`) is made apart from ordinary layers of its name (`made_marks`) and
/// becomes the marks layer, so Create Screen Print Marks finds the copy there.
fn make_remembered(
    d: &mut Document,
    made: &mut HashMap<(Option<NodeId>, String), NodeId>,
    made_marks: &mut HashMap<(Option<NodeId>, String), NodeId>,
    marks: bool,
    parent: Option<NodeId>,
    names: &[String],
) -> Result<Option<NodeId>> {
    let is_marks = marks && parent.is_none() && matches!(names, [n] if n == super::addons::SCREEN_MARKS_LAYER);
    let last = make_layers(d, if is_marks { made_marks } else { made }, parent, names)?;
    if let (true, Some(l)) = (is_marks, last) {
        super::addons::adopt_screen_marks_layer(d, l);
    }
    Ok(last)
}

/// Layers `names`, each inside the one before, the first under `parent` (none: on top); `made`
/// keeps the ones a paste has made, by parent and name, so they are made once. The last one, or
/// none when `names` is empty.
fn make_layers(
    d: &mut Document,
    made: &mut HashMap<(Option<NodeId>, String), NodeId>,
    parent: Option<NodeId>,
    names: &[String],
) -> Result<Option<NodeId>> {
    let mut at = parent;
    for name in names {
        let key = (at, name.clone());
        let id = match made.get(&key) {
            Some(id) => *id,
            None => {
                let id = match at {
                    None => d.add_layer(Some(name)),
                    Some(p) => {
                        let layer = super::layer::make_layer(d, Some(name));
                        d.insert(Some(p), usize::MAX, layer)?
                    }
                };
                made.insert(key, id);
                id
            }
        };
        at = Some(id);
    }
    Ok(at.filter(|_| !names.is_empty()))
}

fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let roots = selected_roots(s)?;
    let dx = number_or(p, "dx", 0.0, "edit.duplicate")?;
    let dy = number_or(p, "dy", 0.0, "edit.duplicate")?;
    let ids = s.edit("Duplicate", |d, sel| duplicate_in(d, sel, &roots, Affine::translate((dx, dy))))?;
    Ok(json!({ "ids": ids.iter().map(|i| i.0).collect::<Vec<_>>() }))
}

/// Duplicate `roots` directly above each original, transform the copies, select them
/// ([`copy_above`]).
pub(crate) fn duplicate_in(d: &mut Document, sel: &mut vectorcraft_doc::Selection, roots: &[NodeId], xf: Affine) -> Result<Vec<NodeId>> {
    duplicate_beside(d, sel, roots, xf, false)
}

/// [`duplicate_in`], with each copy directly below its original when `below` is true
/// ([`copy_beside`]).
pub(crate) fn duplicate_beside(
    d: &mut Document,
    sel: &mut vectorcraft_doc::Selection,
    roots: &[NodeId],
    xf: Affine,
    below: bool,
) -> Result<Vec<NodeId>> {
    let out = copy_beside(d, roots, below, |_, _, c| {
        c.transform(xf, true);
        super::object::keep_pixel_aligned(c, true.into());
    })?;
    sel.set(out.iter().copied());
    Ok(out)
}

/// Copy `roots` directly above each original and return the copies' ids. `change` gets the
/// document, each original and its copy before the copy goes in, and must leave the document's
/// tree as it is. The copies take new ids in the order of `roots`. Roots listed twice, or inside
/// another root, are copied one at a time: each copy is made from the document as the copies
/// before it left it. Copied type whose layout caches [`Document::reid`] dropped has them again.
pub(crate) fn copy_above(d: &mut Document, roots: &[NodeId], change: impl FnMut(&mut Document, &Node, &mut Node)) -> Result<Vec<NodeId>> {
    copy_beside(d, roots, false, change)
}

/// [`copy_above`], with each copy directly below its original, in the same parent, when `below`
/// is true. The clipping path of a clip group or a clipping layer stays the bottom child: its copy
/// goes directly above it.
pub(crate) fn copy_beside(
    d: &mut Document,
    roots: &[NodeId],
    below: bool,
    mut change: impl FnMut(&mut Document, &Node, &mut Node),
) -> Result<Vec<NodeId>> {
    let paths = d.index_paths(roots.iter().copied());
    let mut found: Vec<_> = roots.iter().filter_map(|id| paths.get(id)).collect();
    found.sort_unstable();
    // The bottom child of a parent that clips is its clipping path.
    let clips_at = |d: &Document, up: &[usize], i: usize| i == 0 && !up.is_empty() && d.node_at(up).is_some_and(Node::clips);
    let out = if found.windows(2).all(|w| !w[1].starts_with(w[0])) {
        let (mut copies, mut above) = (Vec::with_capacity(roots.len()), vec![]);
        let mut out = Vec::with_capacity(roots.len());
        for id in roots {
            let Some(p) = paths.get(id) else { continue };
            let Some(n) = d.node_at(p).cloned() else { continue };
            let mut c = d.reid(&n);
            c.set_clipping_path(false);
            change(d, &n, &mut c);
            out.push(c.id);
            let on_floor = below && p.split_last().is_some_and(|(i, up)| clips_at(d, up, *i));
            if !below || on_floor { above.push((*id, vec![c])) } else { copies.push((*id, vec![c])) }
        }
        if !copies.is_empty() {
            d.insert_below(copies)?;
        }
        if !above.is_empty() {
            d.insert_beside(above, false)?;
        }
        out
    } else {
        let mut out = vec![];
        for id in roots {
            let Some((par, idx, _)) = d.position(*id) else { continue };
            let Some(n) = d.node(*id).cloned() else { continue };
            let mut c = d.reid(&n);
            c.set_clipping_path(false);
            change(d, &n, &mut c);
            let floor = usize::from(par.and_then(|p| d.node(p)).is_some_and(Node::clips));
            out.push(d.insert(par, if below { idx.max(floor) } else { idx + 1 }, c)?);
        }
        out
    };
    super::typecmd::refresh_bounds_of(d, &out);
    Ok(out)
}

#[allow(dead_code)]
pub(crate) fn arc_nodes(v: Vec<Node>) -> Vec<Arc<Node>> {
    v.into_iter().map(Arc::new).collect()
}

#[cfg(test)]
mod tests;
