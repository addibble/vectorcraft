//! A print job with overlapping sets of sources. Keep the files and
//! placements fixed once polling starts so every fetch has a stable price.
use super::*;
use crate::link_sources as links;
use vectorcraft_color::recolor::Rng;

const PATHS: [&str; 3] = ["jobs/one", "jobs/two", "jobs/three"];
const SIDES: [u32; 3] = [256, 363, 512];

#[test]
fn seeded_print_jobs_settle_with_the_pixels_they_report() {
    let _held = hold();
    let old = links::budget();
    let encodings = [SIDES.map(|w| png(w, w.div_ceil(4), SUPPLIED)), SIDES.map(|w| noisy(w, w.div_ceil(4), w))];
    let mut base = session();
    let ids = [0, 1, 2, 3, 4].map(|i| placeholder_link(&mut base, &format!("job-{i}"), PATHS[0]));
    for seed in 0..128 {
        let mut rng = Rng::new(seed);
        let mut pick = |n: usize| (rng.next_u64() % n as u64) as usize;
        let mut s = Session::new();
        let mut pictures = vec![];
        for _ in 0..=pick(2) {
            let mut d = (*base.doc().unwrap().doc).clone();
            pictures.clear();
            for (i, id) in ids.iter().enumerate() {
                let NodeKind::Image(im) = &mut d.node_mut(*id).unwrap().kind else { panic!("expected a linked image") };
                let path = pick(PATHS.len());
                let mut paths = vec![path];
                let mut link = vectorcraft_doc::LinkInfo::new(PATHS[path]);
                if pick(2) == 0 {
                    let other = (path + 1 + pick(2)) % PATHS.len();
                    link.relative = Some(PATHS[other].into());
                    paths.push(other);
                }
                let size = pick(SIDES.len());
                im.link = Some(link);
                im.width = 512;
                im.height = 128;
                im.xf = Affine::translate((0., i as f64)) * Affine::scale([0.1, 0.15, 0.25][size]);
                pictures.push((im.key.clone(), paths, size));
            }
            s.add_document(d, None);
        }
        // Each seed starts a new URL assignment even if it uses the same paths.
        let modes = PATHS.map(|path| {
            let mode = pick(10);
            let suffix = if mode < 2 { "" } else { "/{side}" };
            add_source(&mut s, path, &format!("{path}/{seed}{suffix}"));
            mode
        });
        // Discard drawing notes left waiting for a new URL in the previous job.
        let _ = links::requests(&Session::new());
        let files = PATHS.map(|_| &encodings[usize::from(pick(4) == 0)]);
        let big = files.iter().map(|f| f[2].len()).max().unwrap();
        let budget = [big / 4, big, big + files[0][0].len(), big * 2, big * 3, pick(big * 3)][pick(6)];
        links::set_budget(budget);
        let mut failed = [false; PATHS.len()];
        let mut seen = [vec![], vec![], vec![]];
        if pick(2) == 0 {
            let p = pick(3);
            let size = pick(3);
            let _ = links::supply(&mut s, PATHS[p], files[p][size].clone());
            seen[p].push((0, size));
        }
        if pick(3) == 0 {
            links::set_budget(0);
            links::set_budget(budget);
        }
        let doc = s.doc().unwrap().doc.clone();
        let draw = pick(2) == 0;
        let mut trace = vec![];
        // A draw or a first poll can discover each (path, size) once. Between
        // discoveries, a priced retry can fill each slot at each size once.
        let choices = PATHS.len() * SIDES.len();
        for pass in 0..=(choices + 1).pow(2) {
            let state = links::load_all(&doc);
            let held = PATHS.map(|p| links::kept(p).map_or(0, |(_, b)| b.len()));
            assert!(held.iter().sum::<usize>() <= budget && links::bytes() <= budget, "seed {seed}");
            let mut loaded = 0;
            let mut over = 0;
            for (key, paths, size) in &pictures {
                let shown = doc.picture(key).unwrap();
                if paths.iter().any(|&p| files[p][*size..].iter().any(|b| *b == *shown.bytes)) {
                    loaded += 1;
                } else if state.loading == 0 && paths.iter().any(|&p| !failed[p]) {
                    over += 1;
                    for &p in paths.iter().filter(|&&p| !failed[p]) {
                        let others: usize = (0..3).filter(|&q| q != p && pictures.iter().any(|(_, ps, _)| ps.contains(&q))).map(|q| held[q]).sum();
                        // Only retained files on the active document's paths
                        // compete. A replacement frees its own slot.
                        let answer = match modes[p] {
                            0 | 1 => 2,
                            2 => size.saturating_sub(1),
                            _ => *size,
                        };
                        let priced = seen[p].iter().any(|&(lo, hi)| lo <= *size && *size <= hi);
                        assert!(
                            priced || others + files[p][answer].len() > budget,
                            "untried {p} at {size}, seed {seed}, {pictures:?}, {modes:?}, {budget}, {held:?}, {trace:?}, {state:?}"
                        );
                    }
                }
            }
            assert_eq!(state.loaded, loaded, "seed {seed}, {trace:?}");
            assert_eq!(state.loaded + state.loading + state.failed, pictures.len());
            if draw {
                vectorcraft_render::Renderer::new().render_region(&doc, craft_geom::Rect::new(5., 5., 6., 6.), 12., true);
            }
            let mut batch = links::requests(&s);
            if batch.is_empty() {
                assert_eq!((state.loading, state.over_budget), (0, over), "seed {seed}, {trace:?}");
                break;
            }
            assert!(pass < (choices + 1).pow(2), "seed {seed}, {trace:?}");
            if pick(2) == 0 {
                batch.reverse();
            }
            for r in batch {
                let p = PATHS.iter().position(|&name| name == r.path).unwrap();
                let size = SIDES.iter().position(|&w| w == r.width).unwrap();
                trace.push((p, size));
                assert!(!failed[p], "retry after failure, seed {seed}, {trace:?}");
                assert!(links::kept(&r.path).is_none_or(|((w, _), _)| w + 1 < r.width), "seed {seed}, {trace:?}");
                let answer = match modes[p] {
                    0 | 1 => 2,
                    2 => size.saturating_sub(1),
                    3 => {
                        assert!(links::fetch_failed(&r));
                        failed[p] = true;
                        continue;
                    }
                    4 => {
                        assert!(links::supply_fetched(&mut s, &r, vec![0]).is_err());
                        failed[p] = true;
                        continue;
                    }
                    _ => size,
                };
                seen[p].push((if modes[p] < 2 { 0 } else { size }, answer.max(size)));
                let fits = files[p][answer].len() <= budget;
                failed[p] = fits && answer < size;
                let reply = links::supply_fetched(&mut s, &r, files[p][answer].clone());
                assert_eq!(reply.is_ok(), fits && answer >= size, "seed {seed}, {trace:?}, {reply:?}");
                assert!(links::bytes() <= budget, "seed {seed}, {trace:?}");
            }
        }
    }
    links::set_budget(old);
}
