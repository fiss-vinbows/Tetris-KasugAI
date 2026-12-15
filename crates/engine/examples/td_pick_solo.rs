//! 実機と同じ選び方(OpeningTracker)と探索で、1人で TDテンプレを組ませ、固定の順(td_pick 0)とツモで選ぶ場合を
//! 同じミノ順で比べる(2026-12-15)。相手はいない。最初のパフェか、テンプレが終わるまで。
//!
//! 使い方: cargo run --release -p tetrisai-engine --example td_pick_solo -- [局数] [重みの TOML] [標本数(,区切り)] [並列の数]
//! 環境変数 PICK_SEED: ミノ順の種の始まり

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tetrisai_core::{Piece, Rules, Spin};
use tetrisai_engine::opening::{td_rate, OpeningMode, OpeningTracker, Template};
use tetrisai_engine::{search, Opening, Root, SearchOptions, Weights};

fn bag_sequence(seed: u64, n: usize) -> Vec<Piece> {
    let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::new();
    while out.len() < n {
        let mut bag = Piece::ALL.to_vec();
        for i in (1..bag.len()).rev() {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            bag.swap(i, (rng % (i as u64 + 1)) as usize);
        }
        out.extend(bag);
    }
    out
}

/// 1局の結果(段階 0 なし・1 TST・2 TST→TSD・3 TST→TSD→パフェ)
#[derive(Default, Clone)]
struct Outcome {
    stage: usize,
    tst_pc: bool,
    soft: u32,
    attack: u32,
    /// 最初に選んだテンプレと、途中で移ったか
    first: String,
    last: String,
    max_ms: f64,
    /// 探索1回ごとの時間(ms)
    times: Vec<f64>,
}

/// 袋の残り(見えているミノの後に、今の袋に残っているミノ)
fn bag_left(seq: &[Piece], seen: usize) -> Vec<Piece> {
    let end = seen.div_ceil(7) * 7;
    let mut v = seq[seen..end].to_vec();
    v.sort_by_key(|p| *p as usize); // 来る順は分からないので並べ替えておく
    v
}

fn play(seq: &[Piece], weights: &Weights, rules: &Rules, samples: u32, forced: Option<&Arc<Template>>) -> Outcome {
    let mut root = Root::default();
    for &p in &seq[..6] {
        root.push_piece(p);
    }
    let mut seen = 6;
    root.bag = bag_left(seq, seen);
    let mut tracker = OpeningTracker::with_mode(1, OpeningMode::Td).with_pc_check(weights.td_pc_check).with_td_pick(samples).with_free_pc(weights.td_free_pc);
    if let Some(t) = forced {
        tracker = tracker.starting_with(t);
    }
    let mut out = Outcome::default();
    for _ in 0..32 {
        let started = std::time::Instant::now();
        root.opening = tracker.observe(&root, rules);
        out.max_ms = out.max_ms.max(started.elapsed().as_secs_f64() * 1000.0);
        let Opening::Template(_) = root.opening else { break };
        let name = tracker.template_name().unwrap_or("").to_string();
        if out.first.is_empty() {
            out.first = name.clone();
        }
        out.last = name;
        let options = SearchOptions { width: std::env::var("PICK_WIDTH").ok().and_then(|v| v.parse().ok()).unwrap_or(128), max_depth: 6, speculate: false };
        let started = std::time::Instant::now();
        let found = search(&root, &options, weights, rules, &|| false);
        out.max_ms = out.max_ms.max(started.elapsed().as_secs_f64() * 1000.0);
        out.times.push(started.elapsed().as_secs_f64() * 1000.0);
        let Some(c) = found.as_ref().and_then(|r| r.candidates.first()) else { break };
        out.soft += (c.mv.soft_drop_sections > 0 && c.mv.placement.location.piece != Piece::T) as u32;
        let mut st = root.state;
        let r = st.apply(&c.mv.placement, rules);
        out.attack += r.attack;
        if std::env::var("PICK_TRACE").is_ok() {
            let t = match &root.opening { Opening::Template(t) => t.clone(), _ => unreachable!() };
            println!("{:?} 消した{} {:?} 火力{} 図どおり{} 撃った{} {}", c.mv.placement.location.piece, r.lines, r.spin, r.attack, t.accepts(&root.state.board, &c.mv.placement.location), t.clears, st.board.to_rows().join("/"));
        }
        if r.lines > 0 {
            let spin = r.spin == Spin::Full && r.lines >= 2;
            match out.stage {
                0 if spin && r.lines == 3 => out.stage = 1,
                1 if r.perfect_clear && !spin => out.tst_pc = true,
                1 if spin => out.stage = 2,
                2 if r.perfect_clear => out.stage = 3,
                _ => {}
            }
        }
        if r.perfect_clear {
            break;
        }
        root.play(&c.mv.placement, rules);
        // NEXT 5個まで見えるように足す
        while root.queue.len() < 6 {
            root.push_piece(seq[seen]);
            seen += 1;
        }
        root.bag = bag_left(seq, seen);
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let games: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(100);
    let weights: Weights = toml::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
    let picks: Vec<u32> = args.get(3).map_or(vec![0, 16], |s| s.split(',').map(|v| v.parse().unwrap()).collect());
    let threads: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(4);
    let base: u64 = std::env::var("PICK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(5000);
    let rules = Rules::ppt2();
    let next = AtomicU64::new(0);
    let all = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let g = next.fetch_add(1, Ordering::SeqCst);
                if g >= games {
                    break;
                }
                let mut seq = bag_sequence(base + g, 70);
                // PICK_SEQ=ミノ順: 実機のミノ順で始める(袋の切れ目まで使い、その先は種から)
                if let Ok(q) = std::env::var("PICK_SEQ") {
                    let q: Vec<Piece> = q.chars().filter_map(Piece::from_char).collect();
                    let n = q.len() / 7 * 7;
                    seq.splice(..n, q[..n].iter().copied());
                }
                // PICK_EACH: 組めるテンプレすべてで組ませ、見積もりと結果を1行ずつ出す(ミノ順,テンプレ,TST,TSD,パフェの見込み,段階,TST→パフェ,火力)
                if std::env::var("PICK_EACH").is_ok() {
                    let mut root = Root { queue: seq[..6].to_vec(), ..Root::default() };
                    root.bag = bag_left(&seq, 6);
                    for t in OpeningTracker::pickable(&root, &rules) {
                        let e = td_rate(&t, &root.state.board, &root.queue, None, &root.bag, &rules, 64, 7);
                        let o = play(&seq, &weights, &rules, 0, Some(&t));
                        let name: String = seq[..7].iter().map(|p| format!("{p:?}")).collect();
                        println!("{g},{name},{},{:.3},{:.3},{:.3},{},{},{}", t.name, e[0], e[1], e[2], o.stage, o.tst_pc as u8, o.attack);
                    }
                    continue;
                }
                // PICK_MERGE=くろみつ砲+迷走砲,...: 組めるテンプレのうち書いたものの図を重ねて始め、置くたびに絞る。固定の順(先頭の列)と比べる
                if let Ok(spec) = std::env::var("PICK_MERGE") {
                    let mut root = Root { queue: seq[..6].to_vec(), ..Root::default() };
                    root.bag = bag_left(&seq, 6);
                    let ok = OpeningTracker::pickable(&root, &rules);
                    let mut row = vec![play(&seq, &weights, &rules, 0, None)];
                    for names in spec.split(',') {
                        let some: Vec<_> = ok.iter().filter(|t| names.split('+').any(|n| n == t.name)).collect();
                        row.push(match some.split_first() {
                            Some((first, rest)) if !rest.is_empty() => {
                                let mut t = first.as_ref().clone();
                                t.forms = some.iter().flat_map(|t| t.forms.iter().cloned()).collect();
                                play(&seq, &weights, &rules, 0, Some(&Arc::new(t)))
                            }
                            // 重ねるものが無ければ固定の順のまま
                            _ => row[0].clone(),
                        });
                    }
                    all.lock().unwrap().push(row);
                    continue;
                }
                // PICK_PLAN=0,16,..: 手の選び方(td_plan)を変えて比べる
                if let Ok(spec) = std::env::var("PICK_PLAN") {
                    let row = spec
                        .split(',')
                        .map(|v| {
                            let mut w = weights.clone();
                            // 末尾に f を付けると td_free_pc も入れる
                            w.td_plan = v.trim_end_matches('f').parse().unwrap();
                            w.td_free_pc = v.ends_with('f');
                            play(&seq, &w, &rules, 0, None)
                        })
                        .collect();
                    all.lock().unwrap().push(row);
                    continue;
                }
                let row: Vec<Outcome> = picks.iter().map(|&p| play(&seq, &weights, &rules, p, None)).collect();
                all.lock().unwrap().push(row);
            });
        }
    });
    let all = all.into_inner().unwrap();
    let picks: Vec<u32> = all.first().map_or(Vec::new(), |r: &Vec<Outcome>| if r.len() == picks.len() { picks.clone() } else { (0..r.len() as u32).collect() });
    if all.is_empty() {
        return;
    }
    let n = all.len() as f64;
    for (k, p) in picks.iter().enumerate() {
        let rate = |f: &dyn Fn(&Outcome) -> bool| 100.0 * all.iter().filter(|r| f(&r[k])).count() as f64 / n;
        println!(
            "標本{p}: TST {:.1}%  TST→TSD {:.1}%  →パフェ {:.1}%  TST→パフェ {:.1}%  火力 {:.2}行/局  Tの他のSD {:.2}回/局  途中で移った {:.1}%  考えた時間の最大 {:.0}ms",
            rate(&|o| o.stage >= 1), rate(&|o| o.stage >= 2), rate(&|o| o.stage >= 3), rate(&|o| o.tst_pc),
            all.iter().map(|r| r[k].attack as f64).sum::<f64>() / n,
            all.iter().map(|r| r[k].soft as f64).sum::<f64>() / n,
            rate(&|o| o.first != o.last),
            all.iter().map(|r| r[k].max_ms).fold(0.0, f64::max),
        );
        let mut t: Vec<f64> = all.iter().flat_map(|r| r[k].times.iter().copied()).collect();
        t.sort_by(f64::total_cmp);
        let at = |q: f64| t[((t.len() - 1) as f64 * q) as usize];
        println!("   探索の時間: 中央 {:.0}ms  90% {:.0}ms  99% {:.0}ms  最大 {:.0}ms", at(0.5), at(0.9), at(0.99), at(1.0));
        let mut names: std::collections::BTreeMap<&str, (u32, u32)> = Default::default();
        for r in &all {
            names.entry(&r[k].first).or_default().0 += 1;
            names.entry(&r[k].last).or_default().1 += 1;
        }
        println!("   最初/最後: {}", names.iter().map(|(n, c)| format!("{}{}/{}", if n.is_empty() { "なし" } else { n }, c.0, c.1)).collect::<Vec<_>>().join(" "));
        // 固定の順との火力の差(同じミノ順)と、その誤差
        let d: Vec<f64> = all.iter().map(|r| r[k].attack as f64 - r[0].attack as f64).collect();
        let m = d.iter().sum::<f64>() / n;
        let se = (d.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n / n).sqrt();
        println!("   火力の差 {m:+.2} ± {se:.2}");
    }
}
