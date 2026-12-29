//! The document model's JSON read and changed a part at a time: `document.query`,
//! `document.schema` and `document.jsonPatch`.

use super::*;

/// `document.query` counts its answer as its caller writes it: compact unless `layout` says
/// pretty, which the MCP server always does. A match past the limit is refused either way, and
/// the refusal says which layout it counted.
#[test]
fn document_query_counts_the_answer_in_the_callers_layout() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let long = "x".repeat(crate::document_json::query::MAX_BYTES + 1);
    s.execute("object.setProps", &json!({"ids": [a], "name": long})).unwrap();
    let path = "$.layers[0].kind.children[0].name";
    let compact = s.execute("document.query", &json!({"path": path})).unwrap_err().to_string();
    assert!(compact.contains("more than 1 MiB, the most") && !compact.contains("pretty"), "{compact}");
    let pretty = s.execute("document.query", &json!({"path": path, "layout": "pretty"})).unwrap_err().to_string();
    assert!(pretty.contains("more than 1 MiB pretty-printed"), "{pretty}");
    assert_eq!(s.execute("document.query", &json!({"path": path, "limit": 0, "layout": "pretty"})).unwrap()["total"], 1);
    let bad = s.execute("document.query", &json!({"path": path, "layout": "sideways"})).unwrap_err().to_string();
    assert!(bad.contains("`layout` must be compact or pretty"), "{bad}");
}

/// `document.query` and `document.schema` read a large model a part at a time: a JSONPath's
/// matches with their normalized paths, bounded by `limit` and `depth`; one type's schema, or
/// the type of the value at a path.
#[test]
fn document_query_and_schema_read_the_model_a_part_at_a_time() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    s.execute("object.setProps", &json!({"ids": [a], "name": "Hero Banner"})).unwrap();
    let v = s.execute("document.query", &json!({"path": "$..[?@.name == 'Hero Banner'].id"})).unwrap();
    assert_eq!(v["total"], 1);
    assert_eq!(v["matches"][0]["value"], a);
    let v = s.execute("document.query", &json!({"path": "$.layers[0]", "depth": 2})).unwrap();
    assert_eq!(v["matches"][0]["value"]["kind"]["children"], "[…1 items]", "{v}");
    assert!(s.execute("document.query", &json!({})).is_err());
    assert!(s.execute("document.query", &json!({"path": "$.x", "limit": "many"})).is_err());

    let v = s.execute("document.schema", &json!({})).unwrap();
    assert_eq!(v["type"], "Document");
    let v = s.execute("document.schema", &json!({"at": "$.layers[0].kind.children[0].kind"})).unwrap();
    assert!(v["properties"].as_array().unwrap().iter().any(|p| p["name"] == "path"), "{v}");
    assert!(v["variants"].is_null(), "the value's variant alone, not every kind: {v}");
    assert!(s.execute("document.schema", &json!({"type": "Node", "at": "$"})).is_err());
    assert!(s.execute("document.schema", &json!({"type": 5})).is_err());
    assert_eq!(s.execute("document.schema", &json!({"index": true})).unwrap()["start"], "Document");
    // Another application's attributes on a node have a schema too (`Node.foreign`).
    let foreign = s.execute("document.schema", &json!({"type": "ForeignAttribute"})).unwrap();
    assert!(foreign["properties"].as_array().unwrap().iter().any(|p| p["name"] == "ns"), "{foreign}");
    // A paragraph's list (Paragraph panel › Bullets) has a schema too (`ParaStyle.list`).
    let list = s.execute("document.schema", &json!({"type": "ParaList"})).unwrap();
    assert!(list["properties"].as_array().unwrap().iter().any(|p| p["name"] == "bullet"), "{list}");
    assert!(list["properties"].as_array().unwrap().iter().any(|p| p["name"] == "number"), "a numbered list's style too: {list}");
}

/// `document.jsonPatch` edits the model by JSON Patch at the pointers `document.query` answers: one
/// undo step, journaled, all or none, with fresh ids for what is added or copied.
#[test]
fn json_patch_edits_the_model_at_query_pointers_as_one_undo_step() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let v = s.execute("document.query", &json!({"path": format!("$.layers[0].kind.children[?@.id == {a}]")})).unwrap();
    let pointer = v["matches"][0]["pointer"].as_str().unwrap().to_string();
    assert_eq!(pointer, "/layers/0/kind/children/0");
    let journal = s.journal.len();
    let r = s
        .execute(
            "document.jsonPatch",
            &json!({"label": "Fade and copy", "patch": [
                {"op": "add", "path": format!("{pointer}/opacity"), "value": 0.5},
                {"op": "copy", "from": pointer, "path": "/layers/0/kind/children/-"},
                {"op": "replace", "path": "/artboards/0/name", "value": "ace"}
            ]}),
        )
        .unwrap();
    let copy_id = s.doc().unwrap().doc.layers[0].children().unwrap()[1].id.0;
    assert_eq!(r, json!({"applied": 3, "freshIds": 1, "newIds": [copy_id], "newArtboardIds": [], "madeStep": true, "historyStep": 2}));
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(d.node(NodeId(a)).unwrap().opacity, 0.5);
    let copy = d.layers[0].children().unwrap()[1].clone();
    assert_ne!(copy.id.0, a, "the copy has its own id");
    assert_eq!(copy.opacity, 0.5);
    assert_eq!(d.artboards[0].name, "ace");
    assert!(d.peek_next_id() > copy.id.0);
    assert_eq!(s.journal.len(), journal + 1, "one journal entry");
    assert_eq!(s.doc().unwrap().history.undo.last().unwrap().label, "Fade and copy");
    s.execute("edit.undo", &json!({})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_eq!((d.node(NodeId(a)).unwrap().opacity, d.layers[0].children().unwrap().len(), d.artboards[0].name.as_str()), (1.0, 1, "Artboard 1"));

    // All or none: a failing `test` leaves the document as it was, naming the operation.
    let before = s.doc().unwrap().doc.clone();
    let err = s.execute("document.jsonPatch", &json!({"patch": [{"op": "replace", "path": "/artboards/0/name", "value": "x"}, {"op": "test", "path": "/artboards/0/name", "value": "nope"}]})).unwrap_err().to_string();
    assert!(err.contains("'/1'"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
    // What the model refuses is refused whole.
    let err =
        s.execute("document.jsonPatch", &json!({"patch": [{"op": "replace", "path": "/artboards", "value": "not a list"}]})).unwrap_err().to_string();
    assert!(err.contains("does not load"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
    assert!(s.execute("document.jsonPatch", &json!({"patch": []})).is_err());
    assert!(s.execute("document.jsonPatch", &json!({"patch": [{"op": "frobnicate", "path": "/x"}]})).is_err());
}

/// `document.query`, `document.jsonPatch` and `document.schema` read the document's JSON as a saved
/// file holds it: a pointer a query answers resolves in the file's JSON,
/// and a field the model leaves out at its default is absent from both and set with `add`.
#[test]
fn query_pointers_resolve_in_the_saved_file() {
    let mut s = session();
    let t =
        s.execute("text.create", &json!({"x": 10, "y": 10, "text": "Ace", "area": {"width": 100, "height": 40}})).unwrap()["id"].as_u64().unwrap();
    let v = s.execute("document.query", &json!({"path": format!("$..[?@.id == {t}].kind")})).unwrap();
    let pointer = v["matches"][0]["pointer"].as_str().unwrap().to_string();
    let saved: Value = serde_json::from_slice(&vectorcraft_format::save(&s.doc().unwrap().doc, false)).unwrap();
    let in_file = saved["document"].pointer(&pointer).expect("the query's pointer is in the file");
    assert_eq!(in_file, &v["matches"][0]["value"], "the query reads what the file holds");
    // Area options at their defaults are left out too, and set with add.
    assert!(in_file.get("area").is_none(), "{in_file}");
    // A field left out is set with add; replace finds nothing to replace.
    let err =
        s.execute("document.jsonPatch", &json!({"patch": [{"op": "replace", "path": format!("{pointer}/area/gutter"), "value": 12}]})).unwrap_err();
    assert!(err.to_string().contains("area"), "{err}");
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": format!("{pointer}/area"), "value": {"gutter": 12}}]})).unwrap();
    let NodeKind::Text(text) = &s.doc().unwrap().doc.node(NodeId(t)).unwrap().kind else { panic!("text") };
    assert_eq!(text.area.gutter, 12.0);
    // The schema lists the field, optional.
    let schema = s.execute("document.schema", &json!({"type": "AreaOptions"})).unwrap();
    let gutter = schema["properties"].as_array().unwrap().iter().find(|p| p["name"] == "gutter").unwrap().clone();
    assert!(!gutter.get("required").and_then(Value::as_bool).unwrap_or(false), "{gutter}");
}

/// A copy placed before what it copies, in the layer or in a mask's art, takes the fresh id: the
/// original keeps its own, and the answer names the new ids. An artboard copied gets an id of its
/// own too, and one the patch removes is never given out again.
#[test]
fn json_patch_gives_the_copy_the_fresh_id_and_the_original_keeps_its_own() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let r = s
        .execute("document.jsonPatch", &json!({"patch": [{"op": "copy", "from": "/layers/0/kind/children/0", "path": "/layers/0/kind/children/0"}]}))
        .unwrap();
    let d = s.doc().unwrap().doc.clone();
    let ids: Vec<u64> = d.layers[0].children().unwrap().iter().map(|c| c.id.0).collect();
    assert_eq!(ids[1], a, "the original keeps its id: {ids:?}");
    assert_ne!(ids[0], a);
    assert_eq!(r["newIds"], json!([ids[0]]));
    let first = d.artboards[0].id;
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "copy", "from": "/artboards/0", "path": "/artboards/0"}]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(d.artboards[1].id, first, "the original artboard keeps its id");
    let copy = d.artboards[0].id;
    assert_ne!(copy, first);
    assert_eq!(r["newArtboardIds"], json!([copy]));
    // An artboard removed by a patch leaves its id retired: the next copy gets another.
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "remove", "path": "/artboards/0"}]})).unwrap();
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "copy", "from": "/artboards/0", "path": "/artboards/-"}]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert!(d.artboards.iter().all(|a| a.id != copy), "{:?}", d.artboards.iter().map(|a| a.id).collect::<Vec<_>>());
}

/// What reading the saved file would change is refused: a value out of its range, art too deep.
/// An object a saved selection names may still be removed, as Delete removes it.
#[test]
fn json_patch_refuses_what_a_file_would_read_back_otherwise() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let before = s.doc().unwrap().doc.clone();
    let err =
        s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/raster_effects_ppi", "value": 5000}]})).unwrap_err().to_string();
    assert!(err.contains("/raster_effects_ppi"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
    // Groups nested past what the model holds, well within the levels of JSON a file holds: the
    // depth limit reading applies refuses them.
    let mut deep = json!({"kind": {"type": "group", "children": []}});
    for _ in 0..vectorcraft_doc::depth::MAX_DEPTH + 2 {
        deep = json!({"kind": {"type": "group", "children": [deep]}});
    }
    let err = s
        .execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/layers/0/kind/children/-", "value": deep}]}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("not one a file can hold"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    s.execute("select.save", &json!({"name": "Mark"})).unwrap();
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "remove", "path": "/layers/0/kind/children/0"}]})).unwrap();
    assert!(s.doc().unwrap().doc.node(NodeId(a)).is_none());
}

/// While symbol editing is on, the document's JSON does not hold the art being edited: a patch
/// waits until it ends. Nor may a patch start opacity-mask editing by writing its state.
#[test]
fn json_patch_waits_for_editing_modes_and_cannot_start_one() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    s.execute("symbol.new", &json!({"name": "Mark", "ids": [a]})).unwrap();
    s.execute("symbol.edit", &json!({"name": "Mark"})).unwrap();
    let patch = json!({"patch": [{"op": "replace", "path": "/artboards/0/name", "value": "x"}]});
    let err = s.execute("document.jsonPatch", &patch).unwrap_err().to_string();
    assert!(err.contains("symbol"), "{err}");
    s.execute("symbol.exitEditing", &json!({})).unwrap();
    s.execute("document.jsonPatch", &patch).unwrap();
    // Puppet Warp's pins are kept outside the JSON too.
    let b = rect(&mut s, 20.0, 0.0, 10.0, 10.0).0;
    s.execute("object.puppetWarp", &json!({"id": b, "pins": [[25, 5]], "moved": [[25, 5]], "rest": true})).unwrap();
    assert!(s.doc().unwrap().doc.puppet.is_some());
    let err = s.execute("document.jsonPatch", &patch).unwrap_err().to_string();
    assert!(err.contains("Puppet Warp"), "{err}");
    s.execute("select.none", &json!({})).unwrap();
    s.execute("document.jsonPatch", &patch).unwrap();
    let layer = s.doc().unwrap().doc.layers[0].id.0;
    let err = s
        .execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/mask_edit", "value": {"layer": layer, "object": layer}}]}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("mask_edit"), "{err}");
}

/// A field the model leaves out at its default is not in the JSON: `replace` and `test` find
/// nothing there, and `add` sets it.
#[test]
fn json_patch_adds_a_field_left_out_at_its_default() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let pointer = "/layers/0/kind/children/0/opacity";
    let v = s.execute("document.query", &json!({"path": "$.layers[0].kind.children[0]"})).unwrap();
    assert!(v["matches"][0]["value"].get("opacity").is_none(), "{v}");
    for op in ["replace", "test"] {
        let err = s.execute("document.jsonPatch", &json!({"patch": [{"op": op, "path": pointer, "value": 1.0}]})).unwrap_err().to_string();
        assert!(err.contains("opacity") && err.contains("left at its default") | err.contains("leaves a field at its default"), "{op}: {err}");
        // `add` takes the place of `replace`, not of `test`, which has no value to compare.
        assert_eq!(err.contains("use add"), op == "replace", "{op}: {err}");
    }
    // A field the model does not have gets no such advice.
    for op in ["replace", "test"] {
        let err = s
            .execute("document.jsonPatch", &json!({"patch": [{"op": op, "path": "/layers/0/kind/children/0/nonesuch", "value": 1}]}))
            .unwrap_err()
            .to_string();
        assert!(!err.contains("use add"), "{op}: {err}");
    }
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": pointer, "value": 0.5}]})).unwrap();
    s.execute(
        "document.jsonPatch",
        &json!({"patch": [{"op": "test", "path": pointer, "value": 0.5}, {"op": "replace", "path": pointer, "value": 0.25}]}),
    )
    .unwrap();
    assert_eq!(s.doc().unwrap().doc.node(NodeId(a)).unwrap().opacity, 0.25);
    // A field at its default added is still a field: the model reads it back as it was.
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/layers/0/kind/children/0/locked", "value": false}]})).unwrap();
}

/// The pictures' bytes are not in the JSON and a patch never changes them: a patch under
/// `/images` is refused, not answered and dropped.
#[test]
fn json_patch_refuses_what_it_writes_under_images() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let before = s.doc().unwrap().doc.clone();
    for op in [
        json!({"op": "add", "path": "/images/key", "value": {"mime": "image/png", "data": ""}}),
        json!({"op": "add", "path": "/images", "value": {}}),
        json!({"op": "remove", "path": "/images/key"}),
        json!({"op": "move", "from": "/images/key", "path": "/title"}),
    ] {
        let err = s.execute("document.jsonPatch", &json!({"patch": [op.clone()]})).unwrap_err().to_string();
        assert!(err.contains("/images") && err.contains("not patchable"), "{op}: {err}");
        assert_eq!(s.doc().unwrap().doc, before);
    }
    // The whole document replaced by one holding `images` is the same write, refused the same way.
    let root = json!({"images": {"key": {"mime": "image/png", "data": ""}}});
    for op in ["replace", "add"] {
        let err = s.execute("document.jsonPatch", &json!({"patch": [{"op": op, "path": "", "value": root}]})).unwrap_err().to_string();
        assert!(err.contains("/images") && err.contains("not patchable"), "{op}: {err}");
        assert_eq!(s.doc().unwrap().doc, before);
    }
}

/// `document.schema {at}` takes an enum tagged in `kind` (an appearance item) as the variant its
/// tag names, as it does one tagged in `type`; and the schema lists a field the model leaves out at
/// its default.
#[test]
fn document_schema_at_follows_kind_tags_and_lists_fields_left_out_at_their_default() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let doc = s.execute("document.query", &json!({"path": format!("$..[?@.id == {a}].appearance.items[*].kind")})).unwrap();
    let kinds: Vec<&str> = doc["matches"].as_array().unwrap().iter().filter_map(|m| m["value"].as_str()).collect();
    assert!(kinds.len() >= 2 && kinds[0] != kinds[1], "{doc}");
    for (i, kind) in kinds.iter().enumerate().take(2) {
        let at = s.execute("document.schema", &json!({"at": format!("$..[?@.id == {a}].appearance.items[{i}]")})).unwrap();
        assert_eq!(at["tag"], json!(kind), "{at}");
    }
    let artboard = s.execute("document.schema", &json!({"type": "Artboard"})).unwrap();
    let locked = artboard["properties"].as_array().unwrap().iter().find(|p| p["name"] == "locked").unwrap().clone();
    assert_eq!(locked["type"], "boolean", "{locked}");
    let root = s.execute("document.schema", &json!({})).unwrap();
    let rulers = root["properties"].as_array().unwrap().iter().find(|p| p["name"] == "rulers").unwrap().clone();
    assert_eq!(rulers["default"], json!("global"), "{rulers}");
}

/// Art added at the end of a layer that holds ruler guides (as a deck's guides layer does) goes
/// below them, where reading a file would put it; a ruler guide put in a group is refused.
#[test]
fn json_patch_appends_art_to_a_layer_holding_ruler_guides() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    s.execute("guide.add", &json!({"pos": 50})).unwrap();
    let v = s.execute("document.query", &json!({"path": format!("$.layers[0].kind.children[?@.id == {a}]")})).unwrap();
    let mut art = v["matches"][0]["value"].clone();
    art.as_object_mut().unwrap().remove("id");
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/layers/0/kind/children/-", "value": art}]})).unwrap();
    let new = r["newIds"][0].as_u64().unwrap();
    let d = s.doc().unwrap().doc.clone();
    let kids: Vec<(u64, bool)> = d.layers[0].children().unwrap().iter().map(|c| (c.id.0, c.is_ruler_guide())).collect();
    assert_eq!(kids.iter().map(|k| k.1).collect::<Vec<_>>(), [false, false, true], "{kids:?}");
    assert_eq!(kids[1].0, new, "the new art goes below the guide: {kids:?}");
    // A guide moved into a group is refused, not dropped.
    s.execute("select.set", &json!({"ids": [a, new]})).unwrap();
    s.execute("object.group", &json!({})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let err = s
        .execute(
            "document.jsonPatch",
            &json!({"patch": [{"op": "move", "from": "/layers/0/kind/children/1", "path": "/layers/0/kind/children/0/kind/children/-"}]}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("ruler guide"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
}

/// An artboard added without an `id` gets a fresh one, as an object does.
#[test]
fn json_patch_gives_an_artboard_added_without_an_id_a_fresh_one() {
    let mut s = session();
    let v = s.execute("document.query", &json!({"path": "$.artboards[0]"})).unwrap();
    let mut board = v["matches"][0]["value"].clone();
    board.as_object_mut().unwrap().remove("id");
    board["name"] = json!("Two");
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/artboards/-", "value": board}]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(d.artboards.len(), 2);
    assert_ne!(d.artboards[1].id, d.artboards[0].id);
    assert_eq!(r["newArtboardIds"], json!([d.artboards[1].id]));
}

/// A document that reads back otherwise than it is (an imported one, made before a range was
/// checked) is patched as reading makes it, said in the answer's `notes`; a value the patch
/// itself puts out of its range is still refused.
#[test]
fn json_patch_on_a_document_reading_would_change_notes_it_and_refuses_the_patchs_own_out_of_range_values() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).raster_effects_ppi = 5000.0;
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "replace", "path": "/artboards/0/name", "value": "ace"}]})).unwrap();
    assert!(r["notes"].to_string().contains("/raster_effects_ppi"), "{r}");
    let d = s.doc().unwrap().doc.clone();
    assert_eq!((d.raster_effects_ppi, d.artboards[0].name.as_str()), (2400.0, "ace"));
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).raster_effects_ppi = 5000.0;
    let before = s.doc().unwrap().doc.clone();
    let err = s
        .execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/raster_effects", "value": {"add_around": 1.0e9}}]}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("add_around"), "{err}");
    assert_eq!(s.doc().unwrap().doc, before);
}

/// A key no field of the model has is refused, not dropped: on an object, inside a value added,
/// or at the top level (where a newer version's keys are kept). Foreign data stays open.
#[test]
fn json_patch_refuses_a_key_the_model_does_not_have() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    s.execute("object.setProps", &json!({"ids": [a], "name": "Named"})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let v = s.execute("document.query", &json!({"path": format!("$.layers[0].kind.children[?@.id == {a}]")})).unwrap();
    let mut art = v["matches"][0]["value"].clone();
    art.as_object_mut().unwrap().remove("id");
    art["nmae"] = json!("typo");
    for (op, key) in [
        (json!({"op": "add", "path": "/layers/0/kind/children/0/opacty", "value": 0.5}), "/layers/0/kind/children/0/opacty"),
        (json!({"op": "add", "path": "/layers/0/kind/children/-", "value": art}), "/layers/0/kind/children/1/nmae"),
        (json!({"op": "add", "path": "/raster_effect_ppi", "value": 300}), "/raster_effect_ppi"),
        (json!({"op": "move", "from": "/layers/0/kind/children/0/name", "path": "/layers/0/kind/children/0/nmae"}), "/layers/0/kind/children/0/nmae"),
    ] {
        let err = s.execute("document.jsonPatch", &json!({"patch": [op]})).unwrap_err().to_string();
        assert!(err.contains(key) && err.contains("not a field"), "{err}");
    }
    assert_eq!(s.doc().unwrap().doc.layers, before.layers);
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/unknown", "value": {"vendor": {"any": [1]}}}]})).unwrap();
    assert_eq!(s.doc().unwrap().doc.unknown.get("vendor"), Some(&json!({"any": [1]})));
}

/// A patch never gives an id out again: not by lowering the document's counter, nor by naming a
/// deleted artboard's id.
#[test]
fn json_patch_never_gives_an_id_out_again() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let b = rect(&mut s, 20.0, 0.0, 10.0, 10.0).0;
    let next = s.doc().unwrap().doc.peek_next_id();
    let v = s.execute("document.query", &json!({"path": format!("$.layers[0].kind.children[?@.id == {a}]")})).unwrap();
    let mut art = v["matches"][0]["value"].clone();
    art.as_object_mut().unwrap().remove("id");
    let r = s
        .execute(
            "document.jsonPatch",
            &json!({"patch": [
                {"op": "remove", "path": "/layers/0/kind/children/1"},
                {"op": "replace", "path": "/next_id", "value": 1},
                {"op": "add", "path": "/layers/0/kind/children/-", "value": art}
            ]}),
        )
        .unwrap();
    let new = r["newIds"][0].as_u64().unwrap();
    assert!(new >= next && new != b, "{new}: the removed object's id {b} is not given out again");
    assert!(s.doc().unwrap().doc.peek_next_id() > new);
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "copy", "from": "/artboards/0", "path": "/artboards/-"}]})).unwrap();
    let copy = r["newArtboardIds"][0].as_u64().unwrap();
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "remove", "path": "/artboards/1"}]})).unwrap();
    let v = s.execute("document.query", &json!({"path": "$.artboards[0]"})).unwrap();
    let mut board = v["matches"][0]["value"].clone();
    board["id"] = json!(copy);
    let r = s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": "/artboards/-", "value": board}]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_ne!(u64::from(d.artboards[1].id), copy, "the deleted artboard's id is retired");
    assert_eq!(r["newArtboardIds"], json!([d.artboards[1].id]));
}

/// The last artboard cannot be patched away; isolation mode ends with the object isolated gone;
/// `document.schema` describes the model with no document open (only `at` reads one).
#[test]
fn json_patch_keeps_an_artboard_and_leaves_isolation_and_schema_needs_no_document() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let b = rect(&mut s, 20.0, 0.0, 10.0, 10.0).0;
    let err = s.execute("document.jsonPatch", &json!({"patch": [{"op": "remove", "path": "/artboards/0"}]})).unwrap_err().to_string();
    assert!(err.contains("at least one artboard"), "{err}");
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let g = s.execute("object.group", &json!({})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.isolate", &json!({"id": g})).unwrap();
    assert!(s.doc().unwrap().isolation.is_some());
    s.execute("document.jsonPatch", &json!({"patch": [{"op": "remove", "path": "/layers/0/kind/children/0"}]})).unwrap();
    assert_eq!(s.doc().unwrap().isolation, None);

    let mut bare = Session::new();
    assert_eq!(bare.execute("document.schema", &json!({"type": "Artboard"})).unwrap()["type"], "Artboard");
    assert!(bare.execute("document.schema", &json!({"at": "$.artboards[0]"})).is_err());
}

/// The object of the saved file at `pointer`.
fn in_saved_file(s: &Session, pointer: &str) -> Value {
    let saved: Value = serde_json::from_slice(&vectorcraft_format::save(&s.doc().unwrap().doc, false)).unwrap();
    saved["document"].pointer(pointer).unwrap_or_else(|| panic!("{pointer} is not in the file")).clone()
}

fn pointer_of(s: &mut Session, id: u64) -> String {
    let v = s.execute("document.query", &json!({"path": format!("$.layers..[?@.id == {id} && @.kind]")})).unwrap();
    assert_eq!(v["total"], 1, "{v}");
    v["matches"][0]["pointer"].as_str().unwrap().to_string()
}

/// The open document keeps a clip's clipping path on top of its art, and a file lists it first. A
/// query, the schema and a patch all count the members as the file does, whether the clip is a path
/// or type (whose mark no file holds).
#[test]
fn a_pointer_into_a_clip_group_names_the_same_object_as_in_the_saved_file() {
    for type_clips in [false, true] {
        let mut s = session();
        let a = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
        let b = rect(&mut s, 5.0, 5.0, 10.0, 10.0).0;
        let clip = if type_clips {
            s.execute("text.create", &json!({"x": 0, "y": 10, "text": "Ace"})).unwrap()["id"].as_u64().unwrap()
        } else {
            rect(&mut s, 2.0, 2.0, 10.0, 10.0).0
        };
        s.execute("select.set", &json!({"ids": [a, b, clip]})).unwrap();
        s.execute("object.clippingMask.make", &json!({})).unwrap();
        let group = s.doc().unwrap().doc.layers[0].children().unwrap()[0].clone();
        let in_memory: Vec<u64> = group.children().unwrap().iter().map(|c| c.id.0).collect();
        assert_eq!(in_memory, [a, b, clip], "the clipping path is on top in the open document");
        for (id, member) in [(clip, 0), (a, 1), (b, 2)] {
            let pointer = pointer_of(&mut s, id);
            assert_eq!(pointer, format!("/layers/0/kind/children/0/kind/children/{member}"));
            assert_eq!(in_saved_file(&s, &pointer)["id"], id);
            assert_eq!(s.execute("document.json", &json!({})).unwrap().pointer(&pointer).unwrap()["id"], id);
        }
        // The schema's `at` counts the members the same way.
        let at = s.execute("document.schema", &json!({"at": "$.layers[0].kind.children[0].kind.children[0].kind"})).unwrap();
        assert_eq!(at["tag"], if type_clips { "text" } else { "path" }, "{at}");
        // A patch at the pointers changes those objects, and a copy of the one after the clipping
        // path takes the fresh id, though it moves down when the clipping path goes back on top.
        let (at_a, at_clip) = (pointer_of(&mut s, a), pointer_of(&mut s, clip));
        let r = s
            .execute(
                "document.jsonPatch",
                &json!({"patch": [
                    {"op": "add", "path": format!("{at_a}/opacity"), "value": 0.5},
                    {"op": "add", "path": format!("{at_clip}/name"), "value": "Window"},
                    {"op": "copy", "from": at_a, "path": at_a}
                ]}),
            )
            .unwrap();
        let copy = r["newIds"][0].as_u64().unwrap();
        assert!(r.get("notes").is_none(), "{r}");
        let d = s.doc().unwrap().doc.clone();
        let members: Vec<u64> = d.layers[0].children().unwrap()[0].children().unwrap().iter().map(|c| c.id.0).collect();
        assert_eq!(members, [copy, a, b, clip], "the clipping path is on top again");
        assert_eq!((d.node(NodeId(a)).unwrap().opacity, d.node(NodeId(b)).unwrap().opacity), (0.5, 1.0));
        assert_eq!(d.node(NodeId(clip)).unwrap().name.as_deref(), Some("Window"));
        assert_eq!(in_saved_file(&s, &at_clip)["id"], clip);
        // The file gives back what the patch left: the same art in the same order.
        let back = vectorcraft_format::load(&vectorcraft_format::save(&d, false)).unwrap();
        let json = |d: &Document| serde_json::to_value(&d.layers).unwrap();
        assert_eq!(json(&back), json(&d));
    }
}

/// A patch changes the canvas as Document Setup does: an infinite canvas always, a standard one only
/// when the whole document lies within its limit.
#[test]
fn json_patch_changes_the_canvas_only_as_document_setup_would() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let infinite = json!({"patch": [{"op": "add", "path": "/canvas", "value": "infinite"}]});
    let standard = json!({"patch": [{"op": "remove", "path": "/canvas"}]});
    s.execute("document.jsonPatch", &infinite).unwrap();
    assert_eq!(s.execute("document.setup", &json!({})).unwrap()["canvas"], "infinite");
    let far = vectorcraft_doc::MAX_COORD * 2.0;
    let out = rect(&mut s, far, 0.0, 10.0, 10.0).0;
    let before = s.doc().unwrap().doc.clone();
    let setup = s.execute("document.setup", &json!({"canvas": "standard"})).unwrap_err().to_string();
    let patched = s.execute("document.jsonPatch", &standard).unwrap_err().to_string();
    assert_eq!(patched.replace("document.jsonPatch", "document.setup"), setup, "refused for the same reason");
    assert_eq!(s.doc().unwrap().doc, before);
    s.execute("select.set", &json!({"ids": [out]})).unwrap();
    s.execute("edit.clear", &json!({})).unwrap();
    s.execute("document.jsonPatch", &standard).unwrap();
    let patched = s.doc().unwrap().doc.clone();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("document.setup", &json!({"canvas": "standard"})).unwrap();
    let set_up = &s.doc().unwrap().doc;
    assert_eq!((patched.canvas, patched.canvas_center, patched.large_canvas), (set_up.canvas, set_up.canvas_center, set_up.large_canvas));
    assert!(patched.canvas.is_standard());
    // On a standard canvas, art past its limit is refused.
    let pointer = "/layers/0/kind/children/0/kind/path/subpaths/0/anchors/0/p";
    let err = s.execute("document.jsonPatch", &json!({"patch": [{"op": "replace", "path": pointer, "value": [far, 0.0]}]})).unwrap_err().to_string();
    assert!(err.contains("not one a file can hold"), "{err}");
}

/// Every key the model writes is a field the schema lists, in the art of a document that uses much
/// of it: a field added to a type without its schema would be refused as no field of the model.
#[test]
fn the_schema_lists_every_field_the_model_writes() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0, 40.0, 40.0).0;
    let b = rect(&mut s, 20.0, 20.0, 40.0, 40.0).0;
    let c = rect(&mut s, 80.0, 20.0, 40.0, 40.0).0;
    let t =
        s.execute("text.create", &json!({"x": 10, "y": 90, "text": "Ace", "area": {"width": 100, "height": 40}})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.setProps", &json!({"ids": [t], "name": "Title", "opacity": 0.5, "blend": "multiply"})).unwrap();
    s.execute("effect.apply", &json!({"ids": [c], "effect": "stylize.dropShadow", "params": {}})).unwrap();
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    s.execute("object.clippingMask.make", &json!({})).unwrap();
    s.execute("symbol.new", &json!({"name": "Mark", "ids": [c]})).unwrap();
    s.execute("guide.add", &json!({"pos": 50})).unwrap();
    let doc = crate::document_json::schema::ROOT;
    let model = s.execute("document.json", &json!({})).unwrap();
    for (key, value) in model.as_object().unwrap() {
        let empty = json!({});
        assert_eq!(crate::document_json::schema::unknown_key_within(&empty, &format!("/{key}"), value), None, "{doc}.{key}");
        assert!(!crate::document_json::schema::unknown_field(&empty, &format!("/{key}")), "{doc}.{key}");
    }
}

/// Undo and redo take a patch back and make it again, and the journal's patch replayed in another
/// session makes the same document, new ids included.
#[test]
fn json_patch_undoes_redoes_and_replays() {
    let make = || {
        let mut s = session();
        rect(&mut s, 0.0, 0.0, 10.0, 10.0);
        s
    };
    let mut s = make();
    let before = s.doc().unwrap().doc.layers.clone();
    let copy = json!({"patch": [{"op": "copy", "from": "/layers/0/kind/children/0", "path": "/layers/0/kind/children/-"}]});
    s.execute("document.jsonPatch", &copy).unwrap();
    let after = s.doc().unwrap().doc.layers.clone();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.layers, before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.layers, after);
    let (id, params) = s.journal.iter().find(|(id, _)| id == "document.jsonPatch").cloned().unwrap();
    let mut other = make();
    other.replay(&id, &params).unwrap();
    assert_eq!(other.doc().unwrap().doc.layers, after);
}

/// `document.inspect`'s count of the undo steps' changes.
fn history_step(s: &mut Session) -> u64 {
    s.execute("document.inspect", &json!({"limit": 0})).unwrap()["historyStep"].as_u64().unwrap()
}

fn rename(name: &str) -> Value {
    json!({"patch": [{"op": "replace", "path": "/artboards/0/name", "value": name}]})
}

/// `historyStep` moves by one with each change of the undo steps, whatever made it and however many
/// old steps are let go.
#[test]
fn history_step_counts_each_change_of_the_undo_steps() {
    let mut s = session();
    let square = json!({"x": 20, "y": 20, "width": 10, "height": 10});
    let text = |s: &mut Session| s.execute("text.create", &json!({"x": 10, "y": 80, "text": ""})).unwrap()["id"].clone();
    let expect = |s: &mut Session, what: &str, changes: u64, run: &mut dyn FnMut(&mut Session)| {
        let before = history_step(s);
        run(s);
        assert_eq!(history_step(s), before + changes, "{what}");
    };
    let draw = |s: &mut Session| {
        s.execute("shape.rectangle", &square).unwrap();
    };
    let run = |s: &mut Session, id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    };
    expect(&mut s, "a step", 1, &mut |s| draw(s));
    expect(&mut s, "an undo", 1, &mut |s| run(s, "edit.undo", json!({})));
    expect(&mut s, "a redo", 1, &mut |s| run(s, "edit.redo", json!({})));
    expect(&mut s, "an undo group of two edits", 1, &mut |s| {
        run(s, "edit.undoGroup.begin", json!({}));
        draw(s);
        draw(s);
        run(s, "edit.undoGroup.end", json!({}));
    });
    expect(&mut s, "a group canceled: its step made and taken back", 2, &mut |s| {
        run(s, "edit.undoGroup.begin", json!({}));
        draw(s);
        run(s, "edit.undoGroup.end", json!({"cancel": true}));
    });
    let step = json!({"command": "shape.rectangle", "params": square});
    expect(&mut s, "a batch", 1, &mut |s| run(s, "command.batch", json!({"commands": [step, step]})));
    expect(&mut s, "a refused batch", 0, &mut |s| {
        let refused = json!({"commands": [step, {"command": "object.move", "params": {"ids": [999_999], "dx": 1, "dy": 0}}]});
        assert!(s.execute("command.batch", &refused).is_err());
    });
    let id = text(&mut s);
    expect(&mut s, "an empty text discarded", 1, &mut |s| run(s, "text.discardEmpty", json!({"id": id})));
    s.active_mut().unwrap().history.limit = 2;
    expect(&mut s, "steps past the limit", 4, &mut |s| (0..4).for_each(|_| draw(s)));
    assert_eq!(s.active().unwrap().history.undo.len(), 2);
    expect(&mut s, "Clear History", 1, &mut |s| run(s, "edit.clearHistory", json!({})));
}

/// `document.jsonPatch` answers whether it made a step, and the count after it. A drag that it ends
/// first is a step of its own.
#[test]
fn json_patch_says_whether_it_made_a_step() {
    let mut s = session();
    let id = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    let said = |r: &Value| (r["madeStep"].as_bool().unwrap(), r["historyStep"].as_u64().unwrap());
    let at = history_step(&mut s);
    let r = s.execute("document.jsonPatch", &rename("a")).unwrap();
    assert_eq!(said(&r), (true, at + 1));
    let r = s.execute("command.batch", &json!({"commands": [{"command": "document.jsonPatch", "params": rename("b")}]})).unwrap();
    assert!(!said(&r["results"][0]).0, "the batch's step: {r}");
    let steps = s.active().unwrap().history.undo.len();
    let at = history_step(&mut s);
    s.begin_interaction("Move").unwrap();
    s.preview("object.move", &json!({"ids": [id], "dx": 10, "dy": 0})).unwrap();
    // Refused whatever the document: the drag goes on.
    for p in [json!({"patch": [{"op": "frobnicate", "path": ""}]}), json!({"patch": [], "images": ["!"]}), json!({"patch": [], "imageKeys": 1})] {
        assert!(s.execute("document.jsonPatch", &p).is_err(), "{p}");
        assert!(s.in_interaction(), "{p}");
    }
    let r = s.execute("document.jsonPatch", &rename("c")).unwrap();
    assert!(!s.in_interaction());
    assert_eq!(said(&r), (true, at + 2), "the drag's step, then the patch's");
    assert_eq!(history_step(&mut s), at + 2);
    let labels: Vec<_> = s.active().unwrap().history.undo.iter().skip(steps).map(|e| e.label.clone()).collect();
    assert_eq!(labels, ["Move", "Patch"]);
}

/// `document.jsonPatch` refuses a value its field does not hold, which reading would clamp, cut or
/// drop, saying what it would be read as; one written at a field's default is noted.
#[test]
fn json_patch_refuses_values_reading_changes() {
    let mut s = session();
    let id = rect(&mut s, 0.0, 0.0, 10.0, 10.0).0;
    let patch = |s: &mut Session, path: &str, value: serde_json::Value| {
        s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": path, "value": value}]}))
    };
    let clamped = patch(&mut s, "/artboards/0/video_ruler_pixel_aspect_ratio", json!(50.0)).unwrap_err().to_string();
    assert!(
        clamped.contains("`/artboards/0/video_ruler_pixel_aspect_ratio` is not one its field holds") && clamped.contains("makes it 10"),
        "{clamped}"
    );
    let dropped = patch(&mut s, "/layers/0/kind/children/0/image_quad", json!([[0, 0], [1, 1]])).unwrap_err().to_string();
    assert!(dropped.contains("image_quad` is not one its field holds: reading the patched document drops it"), "{dropped}");
    assert_eq!(s.doc().unwrap().doc.node(NodeId(id)).unwrap().name, None, "nothing changed");
    // A whole number for a field of fractions, and a field of 32 bits, hold what was written.
    patch(&mut s, "/layers/0/kind/children/0/opacity", json!(0.3)).unwrap();
    // Written at a default the JSON leaves out, it is told, as nothing there says the field holds it.
    let text = s.execute("text.create", &json!({"x": 10, "y": 10, "text": "a"})).unwrap()["id"].as_u64().unwrap();
    let style = s.execute("document.query", &json!({"path": format!("$..children[?@.id == {text}]..style"), "limit": 1})).unwrap();
    let style = style["matches"][0]["pointer"].as_str().unwrap().to_string();
    let v = patch(&mut s, &format!("{style}/warichuCharsBefore"), json!(1)).unwrap();
    assert!(v["notes"].to_string().contains("/warichuCharsBefore` holds its default"), "{v}");
    let v = patch(&mut s, &format!("{style}/warichuCharsBefore"), json!(2)).unwrap();
    assert_eq!(v["notes"], json!(null), "{v}");
}

/// The schema of a custom Kinsoku Shori set is that of its saved form: its categories are text.
#[test]
fn the_kinsoku_set_schema_is_its_saved_form() {
    let mut s = session();
    let v = s.execute("document.schema", &json!({"type": "KinsokuSet"})).unwrap().to_string();
    assert!(v.contains("cannotStart") && !v.contains("cannot_start"), "{v}");
}

/// How the open document is viewed (the transparency grid, the view it reopens at, the open rows of the
/// Layers panel) is the session's until a save writes it: a patch of it is refused, not answered and lost.
#[test]
fn json_patch_refuses_what_the_session_keeps_of_the_view() {
    let mut s = session();
    let layer = s.doc().unwrap().doc.layers[0].id.0;
    for (at, value) in [
        ("transparency_grid", json!(true)),
        ("layers_open", json!([layer])),
        ("last_view", json!({"name": "", "center": {"x": 1.0, "y": 2.0}, "zoom": 2.0})),
    ] {
        let step = s.doc().unwrap().history.undo.len();
        let e = s.execute("document.jsonPatch", &json!({"patch": [{"op": "add", "path": format!("/{at}"), "value": value}]}));
        let e = e.expect_err(at).to_string();
        assert!(e.contains(at) && e.contains("session"), "{at}: {e}");
        assert_eq!(s.doc().unwrap().history.undo.len(), step, "{at}: no step");
    }
}

#[test]
fn moving_the_original_into_a_new_group_keeps_its_id() {
    let mut s = session();
    let id = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let layer = "/layers/0/kind/children";
    let r = s
        .execute(
            "document.jsonPatch",
            &json!({"patch":[
                {"op":"copy", "from":format!("{layer}/0"), "path":format!("{layer}/-")},
                {"op":"add", "path":format!("{layer}/-"), "value":{"kind":{"type":"group","children":[]}}},
                {"op":"move", "from":format!("{layer}/0"), "path":format!("{layer}/1/kind/children/-")}
            ]}),
        )
        .unwrap();
    let d = &s.doc().unwrap().doc;
    let children = d.layers[0].children().unwrap();
    assert_eq!(children[1].children().unwrap()[0].id, id, "{r}");
    assert_ne!(children[0].id, id);
}

#[test]
fn a_refused_patch_does_not_reserve_artboard_ids() {
    let mut s = session();
    let op = json!({"op":"copy", "from":"/artboards/0", "path":"/artboards/-"});
    let mut other = session();
    let copy = |s: &mut Session| s.execute("document.jsonPatch", &json!({"patch":[op]})).unwrap()["newArtboardIds"].clone();
    let err = s.execute("document.jsonPatch", &json!({"patch":[op], "imageKeys":["unknown"]})).unwrap_err();
    assert!(err.to_string().contains("unknown"));
    assert_eq!(copy(&mut s), copy(&mut other));
}

#[test]
fn undoing_a_patch_retires_an_explicit_artboard_id() {
    let mut s = session();
    let mut board = s.execute("document.query", &json!({"path":"$.artboards[0]"})).unwrap()["matches"][0]["value"].clone();
    let id = board["id"].as_u64().unwrap() + 1;
    board["id"] = json!(id);
    let add = |board: Value| json!({"patch":[{"op":"add","path":"/artboards/-","value":board}]});
    s.execute("document.jsonPatch", &add(board.clone())).unwrap();
    assert_eq!(u64::from(s.doc().unwrap().doc.artboards[1].id), id);
    s.execute("edit.undo", &json!({})).unwrap();
    board.as_object_mut().unwrap().remove("id");
    s.execute("document.jsonPatch", &add(board)).unwrap();
    assert_ne!(u64::from(s.doc().unwrap().doc.artboards[1].id), id);
}

#[test]
fn schema_follows_the_first_match_even_when_the_query_tests_the_tag() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let path = "$.layers[0].kind.children[0].appearance.items[?@.kind && !@.type]";
    let rows = s.execute("document.query", &json!({"path": path})).unwrap();
    assert!(rows["total"].as_u64().unwrap() > 1);
    let schema = s.execute("document.schema", &json!({"at": path})).unwrap();
    assert_eq!(schema["tag"], rows["matches"][0]["value"]["kind"], "{schema}");
    assert_eq!(schema["matches"], rows["total"]);
}

#[test]
fn copying_art_added_in_the_same_patch_preserves_the_first_assignment() {
    let mut s = session();
    let layer = "/layers/0/kind/children";
    let mut board = s.execute("document.query", &json!({"path":"$.artboards[0]"})).unwrap()["matches"][0]["value"].clone();
    let next = board["id"].as_u64().unwrap() + 1;
    board["id"] = json!(next);
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"add","path":format!("{layer}/-"),"value":{"id":50,"kind":{"type":"group","children":[]}}},
            {"op":"copy","from":format!("{layer}/0"),"path":format!("{layer}/0")},
            {"op":"add","path":"/artboards/-","value":board},
            {"op":"copy","from":"/artboards/1","path":"/artboards/1"}
        ]}),
    )
    .unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!((d.layers[0].children().unwrap()[1].id.0, u64::from(d.artboards[2].id)), (50, next));
}

#[test]
fn a_connector_moved_into_a_new_group_keeps_its_original_target() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let link = s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let id = NodeId(link["id"].as_u64().unwrap());
    // Leave a sibling between the connector and the new group so that
    // the destination pointer is not beneath the source pointer.
    rect(&mut s, 60.0, 0.0, 10.0, 10.0);
    let from = pointer_of(&mut s, target.0);
    let connector = pointer_of(&mut s, id.0);
    let layer = "/layers/0/kind/children";
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"add","path":format!("{layer}/-"),"value":{"kind":{"type":"group","children":[]}}},
            {"op":"copy","from":from,"path":format!("{layer}/3/kind/children/-")},
            {"op":"move","from":connector,"path":format!("{layer}/2/kind/children/-")}
        ]}),
    )
    .unwrap();
    let d = &s.doc().unwrap().doc;
    let end = d.node(id).unwrap().extras().connector.unwrap().end.unwrap();
    assert_eq!(end.object, target);
}

#[test]
fn a_copied_connector_follows_its_copy_across_layers() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    // Duplicate the diagram, then put its new connector on the original layer.
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"move","from":"/layers/1/kind/children/1","path":"/layers/0/kind/children/-"}
        ]}),
    )
    .unwrap();
    let layers = &s.doc().unwrap().doc.layers;
    let copied = layers[1].children().unwrap()[0].id;
    let endpoint = |i: usize| layers[0].children().unwrap()[i].extras().connector.unwrap().end.unwrap().object;
    assert_ne!(copied, target);
    assert_eq!(endpoint(1), target);
    assert_eq!(endpoint(2), copied);
}

#[test]
fn copying_an_id_cannot_take_it_away_from_its_owner() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    let target = rect(&mut s, 40.0, 0.0, 10.0, 10.0);
    let board = s.doc().unwrap().doc.artboards[0].id;
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0/kind/children/1/id","path":"/layers/0/kind/children/0/id"},
            {"op":"copy","from":"/artboards/0","path":"/artboards/0"},
            {"op":"replace","path":"/artboards/0/id","value":50}
        ]}),
    )
    .unwrap();
    s.execute("document.jsonPatch", &json!({"patch":[{"op":"replace","path":"/artboards/0/id","value":board}]})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!((d.layers[0].children().unwrap()[1].id, d.artboards[1].id), (target, board));
}

#[test]
fn replacing_the_original_after_a_copy_keeps_its_connections() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let mut shape = s.execute("document.query", &json!({"path":"$.layers[0].kind.children[0]"})).unwrap()["matches"][0]["value"].clone();
    shape["name"] = json!("Updated");
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"replace","path":"/layers/0/kind/children/0","value":shape}
        ]}),
    )
    .unwrap();
    let layers = &s.doc().unwrap().doc.layers;
    assert_eq!(layers[0].children().unwrap()[0].id, target);
    for layer in layers {
        let pair = layer.children().unwrap();
        assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
    }
}

#[test]
fn copying_a_layer_containing_two_copies_keeps_each_diagram_connected() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let layer = "/layers/0/kind/children";
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"add","path":format!("{layer}/0"),"value":{"kind":{"type":"group","children":[]}}},
            {"op":"move","from":format!("{layer}/1"),"path":format!("{layer}/0/kind/children/-")},
            {"op":"move","from":format!("{layer}/1"),"path":format!("{layer}/0/kind/children/-")},
            {"op":"copy","from":format!("{layer}/0"),"path":format!("{layer}/-")},
            {"op":"copy","from":"/layers/0","path":"/layers/-"}
        ]}),
    )
    .unwrap();
    for layer in &s.doc().unwrap().doc.layers {
        for group in layer.children().unwrap() {
            let pair = group.children().unwrap();
            assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
        }
    }
}

#[test]
fn omitting_the_id_of_a_copied_target_keeps_its_connector() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"remove","path":"/layers/1/kind/children/0/id"}
        ]}),
    )
    .unwrap();
    let layers = &s.doc().unwrap().doc.layers;
    assert_eq!(layers[0].children().unwrap()[0].id, target);
    for layer in layers {
        let pair = layer.children().unwrap();
        assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
    }
}

#[test]
fn replacing_a_shape_in_a_copied_group_before_copying_the_layer_keeps_its_links() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let mut shape = s.execute("document.query", &json!({"path":"$.layers[0].kind.children[0]"})).unwrap()["matches"][0]["value"].clone();
    shape["name"] = json!("Updated");
    let layer = "/layers/0/kind/children";
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"add","path":format!("{layer}/0"),"value":{"kind":{"type":"group","children":[]}}},
            {"op":"move","from":format!("{layer}/1"),"path":format!("{layer}/0/kind/children/-")},
            {"op":"move","from":format!("{layer}/1"),"path":format!("{layer}/0/kind/children/-")},
            {"op":"copy","from":format!("{layer}/0"),"path":format!("{layer}/-")},
            {"op":"replace","path":format!("{layer}/1/kind/children/0"),"value":shape},
            {"op":"copy","from":"/layers/0","path":"/layers/-"}
        ]}),
    )
    .unwrap();
    for layer in &s.doc().unwrap().doc.layers {
        for group in layer.children().unwrap() {
            let pair = group.children().unwrap();
            assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
        }
    }
}

#[test]
fn a_connector_copied_alone_follows_its_targets_fresh_id() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let layer = "/layers/0/kind/children";
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"remove","path":format!("{layer}/0/id")},
            {"op":"copy","from":format!("{layer}/1"),"path":format!("{layer}/-")}
        ]}),
    )
    .unwrap();
    let children = s.doc().unwrap().doc.layers[0].children().unwrap();
    assert_ne!(children[0].id, target);
    for link in &children[1..] {
        assert_eq!(link.extras().connector.unwrap().end.unwrap().object, children[0].id);
    }
}

#[test]
fn updating_a_target_after_removing_its_id_preserves_the_connection() {
    let mut s = session();
    let target = rect(&mut s, 0.0, 0.0, 10.0, 10.0);
    s.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let mut shape = s.execute("document.query", &json!({"path":"$.layers[0].kind.children[0]"})).unwrap()["matches"][0]["value"].clone();
    shape.as_object_mut().unwrap().remove("id");
    shape["name"] = json!("Updated");
    let layer = "/layers/0/kind/children";
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"remove","path":format!("{layer}/0/id")},
            {"op":"replace","path":format!("{layer}/0"),"value":shape},
            {"op":"copy","from":"/layers/0","path":"/layers/-"}
        ]}),
    )
    .unwrap();
    for layer in &s.doc().unwrap().doc.layers {
        let pair = layer.children().unwrap();
        assert_ne!(pair[0].id, target);
        assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
    }
}

#[test]
fn a_second_connector_to_a_newly_imported_shape_follows_its_fresh_id() {
    let mut source = session();
    let target = rect(&mut source, 0.0, 0.0, 10.0, 10.0);
    source.execute("connector.create", &json!({"start":[30,5], "end":{"object":target.0,"port":"right"}})).unwrap();
    let art = source.execute("document.query", &json!({"path":"$.layers[0]"})).unwrap()["matches"][0]["value"].clone();
    let mut s = session();
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"add","path":"/layers/-","value":art},
            {"op":"remove","path":"/layers/1/kind/children/0/id"},
            {"op":"copy","from":"/layers/1/kind/children/1","path":"/layers/1/kind/children/-"}
        ]}),
    )
    .unwrap();
    let children = s.doc().unwrap().doc.layers[1].children().unwrap();
    for link in &children[1..] {
        assert_eq!(link.extras().connector.unwrap().end.unwrap().object, children[0].id);
    }
}

#[test]
fn copying_a_shape_id_to_its_layer_does_not_take_the_shapes_links() {
    let mut s = session();
    let target = rect(&mut s, 0., 0., 10., 10.);
    s.execute("connector.create", &json!({"start":[30,5],"end":{"object":target.0,"port":"right"}})).unwrap();
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"copy","from":"/layers/0/kind/children/0/id","path":"/layers/1/id"}
        ]}),
    )
    .unwrap();
    let pair = s.doc().unwrap().doc.layers[1].children().unwrap();
    assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
}

#[test]
fn a_second_arrow_in_a_copied_layer_points_to_the_same_copy() {
    let mut s = session();
    let target = rect(&mut s, 0., 0., 10., 10.);
    s.execute("connector.create", &json!({"start":[30,5],"end":{"object":target.0,"port":"right"}})).unwrap();
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"copy","from":"/layers/1/kind/children/1","path":"/layers/1/kind/children/-"}
        ]}),
    )
    .unwrap();
    let art = s.doc().unwrap().doc.layers[1].children().unwrap();
    assert_eq!(art[2].extras().connector.unwrap().end.unwrap().object, art[0].id);
}

#[test]
fn updating_a_copied_connector_after_moving_its_id_keeps_its_endpoint() {
    let mut s = session();
    let target = rect(&mut s, 0., 0., 10., 10.);
    s.execute("connector.create", &json!({"start":[30,5],"end":{"object":target.0,"port":"right"}})).unwrap();
    let mut arrow = s.execute("document.query", &json!({"path":"$.layers[0].kind.children[1]"})).unwrap()["matches"][0]["value"].clone();
    arrow.as_object_mut().unwrap().remove("id");
    arrow["name"] = json!("Updated");
    s.execute(
        "document.jsonPatch",
        &json!({"patch":[
            {"op":"copy","from":"/layers/0","path":"/layers/-"},
            {"op":"move","from":"/layers/1/kind/children/1/id","path":"/layers/1/id"},
            {"op":"replace","path":"/layers/1/kind/children/1","value":arrow}
        ]}),
    )
    .unwrap();
    let pair = s.doc().unwrap().doc.layers[1].children().unwrap();
    assert_eq!(pair[1].extras().connector.unwrap().end.unwrap().object, pair[0].id);
}

#[test]
fn a_connector_copied_from_its_last_copy_many_times_keeps_its_target() {
    let mut s = session();
    let target = rect(&mut s, 0., 0., 10., 10.);
    s.execute("connector.create", &json!({"start":[30,5],"end":{"object":target.0,"port":"right"}})).unwrap();
    // Each copy has all of those before it in its history.
    let mut ops = vec![json!({"op":"copy","from":"/layers/0","path":"/layers/-"})];
    ops.extend((1..20_000).map(|i| json!({"op":"copy","from":format!("/layers/1/kind/children/{i}"),"path":"/layers/1/kind/children/-"})));
    s.execute("document.jsonPatch", &json!({"patch":ops})).unwrap();
    let art = s.doc().unwrap().doc.layers[1].children().unwrap();
    assert_eq!(art.len(), 20_001);
    assert!(art[1..].iter().all(|n| n.extras().connector.unwrap().end.unwrap().object == art[0].id));
}

mod jobs;
