//! 実機の「高い盤面で井戸が深い」場面から1人で続きを打たせ、重みの違いで生き残る割合と火力を比べる(2026-12-15)。
//! 見えている6個の後のミノはランダム、おじゃまは決まった間隔で届く(相殺できる)。相手は動かない。
//!
//! 使い方: deep_well_probe <場面のファイル> <重みの TOML> <設定,設定..> [場面ごとの回数] [並列の数]
//! 場面: 名前 自分の盤面 相手の盤面 HOLD ミノ6個 …(1行1場面)。設定: 高さ:段数:深い1段の点:B2Bを切る時の点(0 で元のまま)。
//! または w高さ:点 で、打てるテトリスの先延ばしの減点(tetris_wait_height・tetris_wait)だけを変える
//! または r点:高さ:点で、途中で切れる REN の減点(ren_short・ren_short_height)と C4W 中の TST の溝の減点(c4w_tst)だけを変える
//! または p点:高さ で、相手のパフェへの警戒(pc_guard・pc_guard_height)だけを変える
//! または x名前=値&名前[添字]=値… で、最上位(ふだん)の重みを自由に変える(例 xren_short=-4&normal_clears[1]=-6)
//! または t点(最後に r を付ければ C-spin の骨組みも)で、TST の T を発火だけに使う減点(tst_t_only・tst_t_roof)だけを変える
//! 環境変数 DEEP_PC=手:行数 なら、その手で相手がパフェを打ち(行数 0 なら空振り)、その後の相手の盤面は空になる
//! 先頭に f を付けた設定(f0 など)は、飛んでいる途中のおじゃま(DEEP_FLIGHT 手。既定 0)を見せる。付けなければ届くまで見せない
//! 環境変数 DEEP_GARBAGE=間隔:行数(既定 7:4)・DEEP_HANDS=手数(既定 30)・DEEP_FIRST=1 なら場面ごとの1手目だけ出す

use std::sync::{atomic::{AtomicUsize, Ordering}, Mutex};

use tetrisai_core::{Board, Piece, PlayerState, Rules};
use tetrisai_engine::{search, IncomingGarbage, Opponent, Root, SearchOptions, Weights};

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// 1回の結果: 生き残ったか・送った行数(相殺を含む)・テトリスの数・最後の高さ・B2B を切った数・
/// 2〜6回で切れた REN の数・7回以上続いた REN の数・T スピン2列以上の数・かかった時間(ms。1手 250 + 消去の演出 600)
/// できた TST の溝・そのうち直前の7手以内に T を発火以外に置いたもの・溝がある時に T を発火以外に置いた手・撃った TST
/// 続けて: Tスピンでない1列消しのうち前後に消去の無いもの(単発の1消し)・I の3列消し(2026-12-22)
type Out = (bool, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32);

#[allow(clippy::too_many_arguments)]
fn run(line: &str, w: &Weights, rules: &Rules, seed: u64, hands: usize, garbage: (usize, u32), first: bool, flight: u32, seen: bool) -> Out {
    let v: Vec<&str> = line.split_whitespace().collect();
    let board = |s: &str| Board::from_rows(&s.split('/').collect::<Vec<_>>());
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut state = PlayerState::new(board(v[1]));
    state.back_to_back = seed % 2 == 0;
    let opp = board(v[2]);
    let mut root = Root { state, hold: v[3].chars().next().and_then(Piece::from_char), ..Root::default() };
    root.queue = v[4].chars().filter_map(Piece::from_char).collect();
    root.opponent = Some(Opponent { board: opp, incoming: 0, gauge: 0, back_to_back: false });
    let pc = std::env::var("DEEP_PC").ok().map(|s| {
        let (a, b) = s.split_once(':').unwrap();
        (a.parse::<usize>().unwrap(), b.parse::<u32>().unwrap())
    });
    let mut bag: Vec<Piece> = Vec::new();
    let mut out: Out = (true, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    // 前の手が Tスピンでない1列消しで、その前に消去が無かった(この手で消さなければ単発の1消し)
    let mut lone_single = false;
    let mut last_t = usize::MAX;
    let mut chain = 0;
    let mut pending = 0u32;
    // 飛んでいる途中のおじゃま (行数, 届くまでの手数)
    let mut flying: Vec<(u32, u32)> = Vec::new();
    for n in 0..hands {
        if n % garbage.0 == garbage.0 - 2 {
            flying.push((garbage.1, flight));
        }
        if let Some((at, lines)) = pc {
            if n == at {
                if lines > 0 {
                    flying.push((lines, flight));
                }
                root.opponent = Some(Opponent { board: Board::new(), incoming: 0, gauge: 0, back_to_back: false });
            }
        }
        pending += flying.iter().filter(|f| f.1 == 0).map(|f| f.0).sum::<u32>();
        flying.retain(|f| f.1 > 0);
        root.incoming = if pending > 0 { vec![IncomingGarbage { lines: pending, delay: 0 }] } else { Vec::new() };
        if seen {
            root.incoming.extend(flying.iter().map(|&(lines, delay)| IncomingGarbage { lines, delay }));
        }
        let options = SearchOptions { width: 128, max_depth: 6, speculate: false };
        let found = search(&root, &options, w, rules, &|| false);
        let Some(c) = found.as_ref().and_then(|r| r.candidates.first()) else {
            out.0 = false;
            break;
        };
        if first {
            let mut st = root.state;
            let r = st.apply(&c.mv.placement, rules);
            println!("  {:?} 消した{} {}", c.mv.placement.location.piece, r.lines, st.board.to_rows().join("/"));
            return out;
        }
        let mut st = root.state;
        let r = st.apply(&c.mv.placement, rules);
        out.1 += r.attack;
        out.2 += (r.lines == 4) as u32;
        out.4 += r.back_to_back_broken as u32;
        out.7 += (r.lines >= 2 && r.spin == tetrisai_core::Spin::Full) as u32;
        out.8 += 250 + if r.lines > 0 { 600 } else { 0 };
        let slots = |b: &Board| tetrisai_engine::shape::tst_slots(b).len();
        let (had, now) = (slots(&root.state.board), slots(&st.board));
        let fired = r.lines >= 2 && r.spin == tetrisai_core::Spin::Full;
        if c.mv.placement.location.piece == Piece::T && !fired && !r.perfect_clear {
            last_t = n;
            out.11 += (had > 0) as u32;
        }
        out.12 += (fired && r.lines == 3) as u32;
        if now > had && !fired {
            out.9 += 1;
            out.10 += (last_t != usize::MAX && n - last_t <= 6) as u32;
        }
        out.14 += (r.lines == 3 && c.mv.placement.location.piece == Piece::I) as u32;
        if r.lines == 0 && lone_single {
            out.13 += 1;
        }
        lone_single = chain == 0 && r.lines == 1 && r.spin == tetrisai_core::Spin::None;
        if r.lines > 0 {
            chain += 1;
        } else {
            out.5 += (2..=6).contains(&chain) as u32;
            out.6 += (chain >= 7) as u32;
            chain = 0;
        }
        root.play(&c.mv.placement, rules);
        // 届いている予告、飛んでいる途中の順に相殺する
        let mut left = r.attack.saturating_sub(pending);
        pending = pending.saturating_sub(r.attack);
        for f in &mut flying {
            let used = left.min(f.0);
            f.0 -= used;
            left -= used;
            f.1 -= 1;
        }
        flying.retain(|f| f.0 > 0);
        // 攻撃の無い手では、残りの予告が全部せり上がる(穴は1列)
        if pending > 0 && r.attack == 0 {
            let hole = rng.next(10);
            for (x, col) in root.state.board.cols.iter_mut().enumerate() {
                *col = *col << pending | if x == hole { 0 } else { (1 << pending) - 1 };
            }
            pending = 0;
        }
        if root.state.board.max_height() > 22 {
            out.0 = false;
            break;
        }
        while root.queue.len() < 6 {
            if bag.is_empty() {
                bag = Piece::ALL.to_vec();
            }
            root.push_piece(bag.swap_remove(rng.next(bag.len())));
        }
    }
    out.3 = root.state.board.max_height();
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let scenes: Vec<String> = std::fs::read_to_string(&args[1]).unwrap().lines().map(str::to_string).collect();
    let base: Weights = toml::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
    let specs: Vec<&str> = args[3].split(',').collect();
    let weights: Vec<Weights> = specs
        .iter()
        .map(|s| {
            let s = s.strip_prefix('f').unwrap_or(s);
            if let Some(rest) = s.strip_prefix('w') {
                let (h, p) = rest.split_once(':').unwrap();
                return Weights { tetris_wait_height: h.parse().unwrap(), tetris_wait: p.parse().unwrap(), ..base.clone() };
            }
            if let Some(rest) = s.strip_prefix('t') {
                let p = rest.trim_end_matches('r');
                return Weights { tst_t_only: p.parse().unwrap(), tst_t_roof: rest.ends_with('r'), ..base.clone() };
            }
            if let Some(rest) = s.strip_prefix('p') {
                let (p, h) = rest.split_once(':').unwrap();
                return Weights { pc_guard: p.parse().unwrap(), pc_guard_height: h.parse().unwrap(), ..base.clone() };
            }
            if let Some(rest) = s.strip_prefix('x') {
                let mut v = toml::Value::try_from(&base).unwrap();
                for kv in rest.split('&').filter(|kv| !kv.is_empty()) {
                    let (k, x) = kv.split_once('=').unwrap();
                    let x: f64 = x.parse().unwrap();
                    let slot = match k.split_once('[') {
                        Some((name, i)) => &mut v[name][i.trim_end_matches(']').parse::<usize>().unwrap()],
                        None => &mut v[k],
                    };
                    *slot = if slot.is_integer() { toml::Value::Integer(x as i64) } else { toml::Value::Float(x) };
                }
                return v.try_into().unwrap();
            }
            if let Some(rest) = s.strip_prefix('r') {
                let v: Vec<f32> = rest.split(':').map(|x| x.parse().unwrap()).collect();
                return Weights { ren_short: v[0], ren_short_height: v[1] as u32, c4w_tst: v[2], ..base.clone() };
            }
            let v: Vec<f32> = s.split(':').map(|x| x.parse().unwrap()).collect();
            let mut w = base.clone();
            if v[0] > 0.0 {
                (w.high_well_height, w.high_well_rows, w.high_well_extra, w.high_skim) = (v[0] as u32, v[1] as u32, v[2], v[3]);
            }
            w
        })
        .collect();
    let times: u64 = args.get(4).map_or(2, |s| s.parse().unwrap());
    let threads: usize = args.get(5).map_or(4, |s| s.parse().unwrap());
    let hands = std::env::var("DEEP_HANDS").map_or(30, |s| s.parse().unwrap());
    let g = std::env::var("DEEP_GARBAGE").unwrap_or("7:4".into());
    let (a, b) = g.split_once(':').unwrap();
    let garbage = (a.parse().unwrap(), b.parse().unwrap());
    let flight: u32 = std::env::var("DEEP_FLIGHT").map_or(0, |s| s.parse().unwrap());
    let rules = Rules::ppt2();
    if std::env::var("DEEP_FIRST").is_ok() {
        for line in &scenes {
            println!("{line}");
            for w in &weights {
                run(line, w, &rules, 2, 1, garbage, true, 0, false);
            }
        }
        return;
    }
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= scenes.len() * times as usize {
                    break;
                }
                let row: Vec<Out> =
                    weights.iter().zip(&specs).map(|(w, s)| run(&scenes[i / times as usize], w, &rules, i as u64 + 11, hands, garbage, false, flight, s.starts_with('f'))).collect();
                all.lock().unwrap().push(row);
            });
        }
    });
    let all = all.into_inner().unwrap();
    let n = all.len() as f64;
    let stat = |f: &dyn Fn(&Vec<Out>) -> f64| {
        let m = all.iter().map(f).sum::<f64>() / n;
        (m, (all.iter().map(|r| (f(r) - m).powi(2)).sum::<f64>() / n / n).sqrt())
    };
    for (k, spec) in specs.iter().enumerate() {
        let dead = stat(&|r| !r[k].0 as u8 as f64);
        let dd = stat(&|r| !r[k].0 as u8 as f64 - !r[0].0 as u8 as f64);
        let rate = |o: &Out| 1000.0 * o.1 as f64 / o.8.max(1) as f64;
        let dr = stat(&|r| rate(&r[k]) - rate(&r[0]));
        let da = stat(&|r| r[k].1 as f64 - r[0].1 as f64);
        println!(
            "{spec:<12} 負け {:5.1}% (差 {:+.1}±{:.1}) 火力 {:5.1} (差 {:+.2}±{:.2}) テトリス {:.2} B2Bを切った {:.2} 最後の高さ {:.1} 短いREN {:.2} 長いREN {:.2} TSD以上 {:.2} 毎秒の火力 {:.3} (差 {:+.3}±{:.3})",
            100.0 * dead.0, 100.0 * dd.0, 100.0 * dd.1, stat(&|r| r[k].1 as f64).0, da.0, da.1,
            stat(&|r| r[k].2 as f64).0, stat(&|r| r[k].4 as f64).0, stat(&|r| r[k].3 as f64).0,
            stat(&|r| r[k].5 as f64).0, stat(&|r| r[k].6 as f64).0, stat(&|r| r[k].7 as f64).0,
            stat(&|r| rate(&r[k])).0, dr.0, dr.1
        );
        println!(
            "             TST の溝 {:.3} うち T を使った {:.3} 溝がある時の T の無駄 {:.3} 撃った TST {:.3} 単発の1消し {:.2} I の3消し {:.2}",
            stat(&|r| r[k].9 as f64).0, stat(&|r| r[k].10 as f64).0, stat(&|r| r[k].11 as f64).0, stat(&|r| r[k].12 as f64).0,
            stat(&|r| r[k].13 as f64).0, stat(&|r| r[k].14 as f64).0
        );
    }
}
