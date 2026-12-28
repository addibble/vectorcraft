//! A node's index in the arena is its identity for the entire job.
//! JSON IDs may collide or disappear. No operation numbers or marks.
use super::*;
use vectorcraft_color::recolor::Rng;

#[derive(Clone)]
struct Item {
    value: Value,
    children: Vec<usize>,
    target: Option<usize>,
    owner: bool,
}

fn members(items: &[Item], parent: usize, path: &str, out: &mut Vec<(usize, String)>) {
    for (i, &child) in items[parent].children.iter().enumerate() {
        let at = format!("{path}/{i}");
        out.push((child, at.clone()));
        members(items, child, &format!("{at}/kind/children"), out);
    }
}

fn value(items: &[Item], id: usize) -> Value {
    let mut v = items[id].value.clone();
    if items[id].target.is_none() && v.pointer("/kind/children").is_some() {
        v["kind"]["children"] = Value::Array(items[id].children.iter().map(|&i| value(items, i)).collect());
    }
    v
}

// Duplicate a subtree, reconnecting precisely the edges with both ends in it.
fn duplicate(items: &mut Vec<Item>, id: usize) -> usize {
    let mut tree = vec![(id, String::new())];
    members(items, id, "", &mut tree);
    let first = items.len();
    let copy = |i| tree.iter().position(|&(j, _)| i == j).map_or(i, |n| first + n);
    for &(i, _) in &tree {
        let mut item = items[i].clone();
        item.owner = false;
        item.children = item.children.into_iter().map(copy).collect();
        item.target = item.target.map(copy);
        items.push(item);
    }
    first
}

fn cases() -> u64 {
    std::env::var("PATCH_JOB_CASES").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(256).clamp(256, 100_000)
}

#[test]
fn seeded_patches_keep_object_identity_and_connections() {
    diagrams("/layers", 0..cases());
}

#[test]
fn seeded_patches_keep_connectors_and_dimensions_inside_copied_masks_and_symbols() {
    diagrams("/layers/0/mask/art/kind/children", (0..cases()).step_by(2));
    diagrams("/symbols/0/art/kind/children", (1..cases()).step_by(2));
}

fn fixture(nested: bool, mask: bool) -> (Document, Vec<Item>) {
    use vectorcraft_doc::{Node, OpacityMask, Symbol};
    let mut base = session();
    let target = rect(&mut base, 0., 0., 10., 10.);
    let link = base.execute("connector.create", &json!({"start":[30,5],"end":{"object":target.0,"port":"right"}})).unwrap();
    let mut ids = vec![json!(target.0), link["id"].clone()];
    if nested {
        let source = json!({"kind":"segment","edge":{"node":target.0,"subpath":0,"segment":0}});
        ids.push(base.execute("dimension.create", &json!({"source":source})).unwrap()["id"].clone());
    }
    base.execute("select.set", &json!({"ids":ids})).unwrap();
    base.execute("object.group", &json!({})).unwrap();
    let query = |s: &mut Session, path: &str| s.execute("document.query", &json!({"path":path})).unwrap()["matches"][0]["value"].clone();
    let mut doc = (*base.doc().unwrap().doc).clone();
    // Present the same editable array inside a mask or symbol. Its outer
    // group plays the part of a layer, including moves between groups.
    let layer = if nested {
        let children = std::mem::take(Arc::make_mut(&mut doc.layers[0]).children_mut().unwrap());
        let outer = Arc::new(Node::group(doc.alloc_id(), children));
        let art = Node::group(doc.alloc_id(), vec![outer.clone()]);
        if mask {
            Arc::make_mut(&mut doc.layers[0]).extras_mut().mask = Some(Box::new(OpacityMask::new(art, true)));
        } else {
            doc.symbols.push(Symbol { name: "Diagram".into(), art: Arc::new(art), dynamic: false });
        }
        serde_json::to_value(&*outer).unwrap()
    } else {
        query(&mut base, "$.layers[0]")
    };
    let group = &layer["kind"]["children"][0];
    let pair = &group["kind"]["children"];
    let board = query(&mut base, "$.artboards[0]");
    let item = |v: &Value, children| Item { value: v.clone(), children, target: None, owner: true };
    // Slots 0 and 5 stand for the two arrays. The original layer holds
    // a group with a rectangle (3) and its connector (4).
    let mut original = vec![
        item(&Value::Null, vec![1]),
        item(&layer, vec![2]),
        item(group, vec![3, 4]),
        item(&pair[0], vec![]),
        Item { target: Some(3), ..item(&pair[1], vec![]) },
        item(&Value::Null, vec![6]),
        item(&board, vec![]),
    ];
    assert_eq!(pair[0]["id"], target.0);
    if nested {
        // A dimension is one item. Its generated lines and text travel with it.
        original[2].children.push(7);
        original.push(Item { target: Some(3), ..item(&pair[2], vec![]) });
    }
    (doc, original)
}

fn random_patch(original: &[Item], root_path: &str, seed: u64) -> (Vec<Item>, Vec<Value>) {
    let mut rng = Rng::new(seed);
    let mut pick = |n: usize| (rng.next_u64() % n as u64) as usize;
    let mut items = original.to_vec();
    let mut ops = vec![json!({"op":"test","path":"/artboards/0/id","value":original[6].value["id"]})];
    for _ in 0..3 + pick(8) {
        let boards = pick(6) == 0;
        let (root, path) = if boards { (5, "/artboards") } else { (0, root_path) };
        let mut all = vec![];
        members(&items, root, path, &mut all);
        let (id, from) = all[pick(all.len())].clone();
        let parent = items.iter().position(|v| v.children.contains(&id)).unwrap();
        let op = pick(11);
        if op < 4 {
            let field = format!("{from}/id");
            let was = items[id].value["id"].clone();
            if op == 0 && !was.is_null() {
                ops.push(json!({"op":"remove","path":field}));
                items[id].value.as_object_mut().unwrap().remove("id");
                items[id].owner = false;
            } else if op == 1 && !was.is_null() {
                ops.push(json!({"op":"replace","path":field,"value":was}));
            } else if !items.iter().any(|x| x.target == Some(id)) {
                // Reassigning a target's literal number would require
                // rewriting the endpoints too. Exercise ID writes on
                // other objects, and removals on all of them.
                let (other, at) = &all[pick(all.len())];
                let number = items[*other].value["id"].clone();
                if *other != id && !number.is_null() && number != was {
                    if op == 3 && !items.iter().any(|x| x.target == Some(*other)) {
                        ops.push(json!({"op":"move","from":format!("{at}/id"),"path":field}));
                        items[*other].value.as_object_mut().unwrap().remove("id");
                        items[*other].owner = false;
                    } else if op == 2 && was.is_null() {
                        ops.push(json!({"op":"add","path":field,"value":number}));
                    } else {
                        ops.push(json!({"op":"copy","from":format!("{at}/id"),"path":field}));
                    }
                    items[id].value["id"] = number;
                    items[id].owner = false;
                }
            }
        } else if op == 4 {
            let v = value(&items, id);
            ops.push(json!({"op":"replace","path":from,"value":v}));
        } else if op == 5 {
            if parent != root || items[root].children.len() > 1 {
                ops.push(json!({"op":"remove","path":from}));
                items[parent].children.retain(|&i| i != id);
            }
        } else {
            let (to, dest) = if parent == root {
                (root, path.to_owned())
            } else {
                let groups: Vec<_> = all
                    .iter()
                    .filter(|(j, p)| !p.starts_with(&from) && items[*j].target.is_none() && items[*j].value.pointer("/kind/children").is_some())
                    .collect();
                let (j, p) = groups[pick(groups.len())];
                (*j, format!("{p}/kind/children"))
            };
            let moved = op == 6;
            if moved {
                items[parent].children.retain(|&i| i != id);
            }
            let i = pick(items[to].children.len() + 1);
            let at = format!("{dest}/{i}");
            if moved && parent != to {
                // Resolve array offsets after removal.
                let mut after = vec![];
                members(&items, root, path, &mut after);
                let p = &after.iter().find(|(j, _)| *j == to).unwrap().1;
                let at = format!("{p}/kind/children/{i}");
                if at.starts_with(&format!("{from}/")) {
                    items[parent].children.insert(from.rsplit('/').next().unwrap().parse().unwrap(), id);
                    continue;
                }
                ops.push(json!({"op":"move","from":from,"path":at}));
            } else if moved {
                ops.push(json!({"op":"move","from":from,"path":at}));
            } else if op == 7 {
                let template = if boards {
                    6
                } else if parent == root {
                    1
                } else {
                    2 + pick(2)
                };
                let mut v = original[template].value.clone();
                if v.pointer("/kind/children").is_some() {
                    v["kind"]["children"] = json!([]);
                }
                v.as_object_mut().unwrap().remove("id");
                ops.push(json!({"op":"add","path":at,"value":v}));
                let new = items.len();
                items.push(Item { owner: false, value: v, children: vec![], target: None });
                items[to].children.insert(i, new);
                continue;
            } else {
                ops.push(json!({"op":"copy","from":from,"path":at}));
            }
            let new = if moved { id } else { duplicate(&mut items, id) };
            items[to].children.insert(i, new);
        }
    }
    (items, ops)
}

fn diagrams(root_path: &str, seeds: impl Iterator<Item = u64>) {
    let nested = root_path != "/layers";
    let mask = root_path.contains("/mask/");
    let (doc, original) = fixture(nested, mask);
    for seed in seeds {
        let (items, mut ops) = random_patch(&original, root_path, seed);
        if mask {
            ops.push(json!({"op":"copy","from":"/layers/0","path":"/layers/-"}));
        } else if nested {
            ops.push(json!({"op":"copy","from":"/symbols/0","path":"/symbols/-"}));
            ops.push(json!({"op":"replace","path":"/symbols/1/name","value":"Copy"}));
        }
        let mut s = Session::new();
        s.add_document(doc.clone(), None);
        let mut params = json!({"patch":ops});
        let result = s.execute("document.jsonPatch", &params);
        for op in params["patch"].as_array_mut().unwrap() {
            op.as_object_mut().unwrap().remove("value");
        }
        assert!(result.is_ok(), "seed {seed} {params} {result:?}");
        let d = &s.doc().unwrap().doc;
        let mut taken = std::collections::HashSet::new();
        d.visit_stored(|n, _| assert!(n.id.0 != 0 && taken.insert(n.id), "seed {seed} {params}"));
        for copy in 0..=usize::from(nested) {
            let roots = if mask {
                d.layers[copy].extras().mask.as_ref().unwrap().art.children().unwrap()
            } else if nested {
                d.symbols[copy].art.children().unwrap()
            } else {
                &d.layers
            };
            let mut actual = vec![None; items.len()];
            let mut ends = vec![];
            let mut pending = vec![(&items[0].children, roots)];
            while let Some((want, got)) = pending.pop() {
                assert_eq!(want.len(), got.len(), "seed {seed} {params}");
                for (&i, n) in want.iter().zip(got) {
                    if copy == 0 && items[i].owner {
                        assert_eq!(items[i].value["id"], n.id.0, "owner {i}, seed {seed} {params}");
                    }
                    actual[i] = Some(n.id);
                    if let Some(t) = items[i].target {
                        let end = if let Some(dim) = &n.extras().dimension {
                            dim.source.as_ref().and_then(|source| source.nodes().first().copied())
                        } else {
                            n.extras().connector.and_then(|c| c.end).map(|e| e.object)
                        };
                        ends.push((i, t, end));
                    } else if let Some(children) = n.children() {
                        pending.push((&items[i].children, children));
                    }
                }
            }
            for (i, t, end) in ends {
                if actual[t].is_some() {
                    assert_eq!(end, actual[t], "link {i} to {t}, copy {copy}, seed {seed} {params}");
                }
            }
        }
        let mut boards = std::collections::HashSet::new();
        assert_eq!(items[5].children.len(), d.artboards.len());
        for (&i, b) in items[5].children.iter().zip(&d.artboards) {
            assert!(b.id != 0 && boards.insert(b.id), "seed {seed} {params}");
            if items[i].owner {
                assert_eq!(items[i].value["id"], b.id, "board {i}, seed {seed} {params}");
            }
        }
    }
}
