//! C4W の使い方を数える道具(2026-11-07)。
//!
//! 【ユーザー「C4W から REN を切らさずに発火してほしいが、積みなおしたり真ん中にたくさん置いて TSD に変えてしまう」】
//! 中あけの行が MIN_ROWS 行以上ある間を1回の「C4W」とみなし、貯めた行数のうち何行を REN で使えたか、
//! 消さずに中央へ置いた手が何回あったかを数える。
//!
//! 使い方: c4w_audit --weights <A の TOML> [--opponent <B の TOML>] [--opening <指定>] [--games N] [--width N] [--threads N] [--samples N]
//!
//! 【2026-12-25】対局は、対戦シミュレーターと同じ `play_game_observed` で打たせる。前は自前の進め方で、両者に同じミノ列を配り、
//! 手の時間を数えず、中盤の C4W などの重みの設定も渡していなかった。それより前の数字とは比べられない。
//! 同じ種・同じ設定なら、対戦シミュレーターの `--timed --late-next-ms 5 --block-margin 1` と同じ対局になる。
//! 集計は両側の手を合わせて数える(`--opponent` を付けた時も)。
//!
//!   --opening <指定>           A の開幕(bot の `--opening` と同じ値。style= は使えない。既定 default)
//!   --opponent-opening <指定>  B の開幕(既定は A と同じ)
//!   --games N / --seed N       対局数(既定 200)/ 最初の種(既定 1000)
//!   --max-pieces N             両者合わせた手数の上限。超えたら引き分け(既定 2000)
//!   --width N / --threads N    探索の幅(既定 128)/ 同時に進める対局数(既定は論理コア数の半分)
//!   --block-margin N           実機の「壁に止められる」を再現する行数(既定 1)
//!   --sees-next                最後の NEXT を、読む前から見せる(既定は実機の順番)
//!   --min-rows N               中あけが何行から C4W とみなすか(既定 4)
//!   --wreck-center N           消さずに中央へ何回置いたら「崩した」とみなすか(既定 3)
//!   --samples N                崩した例などを N 個まで盤面つきで出す(既定 0)
//!   --forget / --no-delay      渡し直した時に REN と B2B を忘れる / 予告の時間差を知らない(2026-11 の実機の古い動きを調べる用)

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tetrisai_arena::agent::EngineAgent;
use tetrisai_arena::battle::Player;
use tetrisai_arena::game::{play_game_observed, GameConfig, InfoAt};
use tetrisai_core::{Board, Piece, Placement, Rules, Spin};
use tetrisai_engine::{shape, OpeningMode, Strategy, Weights};

#[derive(Default, Clone)]
struct Episode {
    peak: u32,
    best_chain: u32,
    chain: u32,
    fires: u32,
    center_no_clear: u32,
    side_no_clear: u32,
    breaks: u32,
    tspins: u32,
    lost: bool,
    trace: Vec<String>,
}

#[derive(Default)]
struct Totals {
    games: u64,
    pieces: u64,
    a_wins: u64,
    b_wins: u64,
    episodes: u64,
    peak: u64,
    best_chain: u64,
    fires: u64,
    center: u64,
    side: u64,
    breaks: u64,
    tspins: u64,
    lost: u64,
    good: u64,
    wrecked: u64,
    chain_hist: [u64; 8],
    /// 消さずに中央4列だけへ高い位置(8段目以上)に置いた手(実機のログでも同じ物差しで数えられる)
    high_center: u64,
    blocked: u64,
    cut_with_choice: u64,
    cut_table: [[u64; 10]; 10],
    cut_samples: Vec<String>,
    cut_forced: u64,
    /// [通常, C4Wで対抗, 早撃ち, 迎え撃ち]
    moves_by_strategy: [u64; 4],
    rush_with_well: u64,
    samples: Vec<(u32, String)>,
}

fn draw(b: &Board) -> String {
    let top = b.max_height().min(24);
    (0..top)
        .rev()
        .map(|y| (0..10i8).map(|x| if b.occupied((x, y as i8)) { '#' } else { '.' }).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn finish(ep: &Episode, t: &mut Totals, keep: usize, wreck_center: u32) {
    t.episodes += 1;
    t.peak += ep.peak as u64;
    t.best_chain += ep.best_chain as u64;
    t.fires += ep.fires as u64;
    t.center += ep.center_no_clear as u64;
    t.side += ep.side_no_clear as u64;
    t.breaks += ep.breaks as u64;
    t.tspins += ep.tspins as u64;
    t.lost += ep.lost as u64;
    // 貯めた行の 7割以上を1つの REN で使えたら「発火できた」
    t.good += (ep.best_chain * 10 >= ep.peak * 7) as u64;
    // 消さずに中央へ3回以上置いて、REN を貯めた行の半分も使っていない = 崩した
    let wrecked = ep.center_no_clear >= wreck_center && ep.best_chain * 2 < ep.peak;
    t.wrecked += wrecked as u64;
    t.chain_hist[(ep.best_chain as usize / 2).min(7)] += 1;
    if wrecked && t.samples.len() < keep {
        t.samples.push((ep.peak, ep.trace.join("\n")));
    }
}

/// 1手分の様子
struct Move {
    /// 置く前と、置いた後(すぐ上がったおじゃまも入る)の盤面
    before: Board,
    after: Board,
    /// 選んだ手(壁に止められた時も、狙った所で数える)
    placed: Placement,
    /// 使えたミノ(操作ミノと HOLD)
    usable: Vec<Piece>,
    strategy: Strategy,
    /// 置く前に続いていた REN
    combo_before: u32,
    /// 消した行数
    lines: u32,
    /// 置いた後に残っている予告
    incoming: u32,
}

/// 片側の1局分の手を数える。
fn tally(moves: &[Move], lost: bool, rules: &Rules, keep: usize, min_rows: u32, wreck_center: u32, local: &mut Totals) {
    let mut ep: Option<Episode> = None;
    for m in moves {
        let (p, lines, combo_before) = (&m.placed, m.lines, m.combo_before);
        let rows_before = shape::center_well_rows(&m.before);
        local.moves_by_strategy[m.strategy as usize] += 1;
        if m.strategy == Strategy::Rush && rows_before >= 3 {
            local.rush_with_well += 1;
        }
        local.pieces += 1;
        if lines == 0 && combo_before > 0 && rows_before >= 2 {
            let spawn = rules.spawn();
            let can_clear = m.usable.iter().any(|&piece| {
                tetrisai_core::generate(&m.before, piece, spawn).iter().any(|c| {
                    let mut b = m.before;
                    b.place(&c.placement.location);
                    b.full_lines() != 0
                })
            });
            local.cut_with_choice += can_clear as u64;
            if can_clear {
                let i = (rows_before.min(9) as usize, combo_before.min(9) as usize);
                local.cut_table[i.0][i.1] += 1;
                if local.cut_samples.len() < 2 && rows_before >= 3 {
                    local.cut_samples.push(format!(
                        "REN{} 中あけ{}行 使えたミノ{:?} 予告{} 選んだ {:?} {:?} x{} y{} {:?}
{}
→
{}",
                        combo_before, rows_before, m.usable, m.incoming, p.location.piece, p.location.rotation, p.location.x, p.location.y, p.spin, draw(&m.before), draw(&m.after)
                    ));
                }
            }
            local.cut_forced += !can_clear as u64;
        }
        let cells = p.location.cells();
        if lines == 0 && cells.iter().all(|&(x, y)| (3..=6).contains(&x) && y >= 8) {
            local.high_center += 1;
        }
        if ep.is_none() && rows_before >= min_rows {
            ep = Some(Episode::default());
        }
        let rows_after = shape::center_well_rows(&m.after);
        let mut done = false;
        if let Some(ep) = ep.as_mut() {
            ep.peak = ep.peak.max(rows_before);
            let center = p.location.cells().iter().any(|&(x, _)| (3..=6).contains(&x));
            if lines > 0 {
                ep.fires += 1;
                ep.chain += 1;
                ep.best_chain = ep.best_chain.max(ep.chain);
            } else {
                if ep.chain > 0 && rows_before >= 2 {
                    ep.breaks += 1;
                }
                ep.chain = 0;
                if center {
                    ep.center_no_clear += 1;
                } else {
                    ep.side_no_clear += 1;
                }
            }
            if p.spin != Spin::None && lines > 0 {
                ep.tspins += 1;
            }
            if keep > 0 {
                ep.trace.push(format!(
                    "--- {:?} {:?} x{} y{} 消{} 中あけ{}行\n{}",
                    p.location.piece,
                    p.location.rotation,
                    p.location.x,
                    p.location.y,
                    lines,
                    rows_before,
                    draw(&m.after)
                ));
            }
            done = rows_after == 0 && ep.chain == 0;
        }
        if done {
            let done = ep.take().unwrap();
            finish(&done, local, keep, wreck_center);
        }
    }
    if let Some(mut ep) = ep {
        ep.lost = lost;
        finish(&ep, local, keep, wreck_center);
    }
}

/// 置いた後の様子(`play_game_observed` から受け取る)
struct After {
    board: Board,
    pieces: u32,
    lines: u32,
    combo: u32,
    incoming: u32,
}

impl After {
    fn of(p: &Player) -> Self {
        After { board: p.state.board, pieces: p.stats.pieces, lines: p.stats.lines, combo: p.state.consecutive_clears, incoming: p.incoming_lines() }
    }
}

/// bot が残した局面と、置いた後の様子を、1手ずつ組にする。
fn moves_of(agent: EngineAgent, after: &[After]) -> Vec<Move> {
    let mut moves = Vec::with_capacity(after.len());
    let (mut pieces, mut lines, mut combo) = (0, 0, 0);
    // 候補のある探索だけが、置いた手に対応する
    let turns = agent.history.unwrap_or_default().into_iter().filter(|(_, r)| !r.candidates.is_empty());
    for ((root, result), a) in turns.zip(after) {
        if a.pieces == pieces {
            break; // 置けずに負けた手
        }
        let mut usable = vec![root.queue[0]];
        usable.extend(root.hold.or(root.queue.get(1).copied()));
        moves.push(Move {
            before: root.state.board,
            after: a.board,
            placed: result.candidates[0].mv.placement,
            usable,
            strategy: root.strategy,
            combo_before: combo,
            lines: a.lines - lines,
            incoming: a.incoming,
        });
        (pieces, lines, combo) = (a.pieces, a.lines, a.combo);
    }
    moves
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let num = |name: &str, d: u64| get(name).map(|s| s.parse::<u64>().unwrap()).unwrap_or(d);
    let load = |p: String| -> Weights { toml::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap() };
    let wa = load(get("--weights").expect("--weights"));
    let wb = get("--opponent").map(load).unwrap_or_else(|| wa.clone());
    let games = num("--games", 200);
    let width = num("--width", 128) as usize;
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) as u64;
    let threads = num("--threads", (cores / 2).max(1)).min(games).max(1);
    let keep = num("--samples", 0) as usize;
    let first = num("--seed", 1000);
    let min_rows = num("--min-rows", 4) as u32;
    let wreck_center = num("--wreck-center", 3) as u32;
    let forget = args.iter().any(|a| a == "--forget");
    let no_delay = args.iter().any(|a| a == "--no-delay");
    let late_next = !args.iter().any(|a| a == "--sees-next");
    assert!(!args.iter().any(|a| a == "--restart-pct"), "--restart-pct は 2026-12-25 に無くした");
    let opening = |name: &str| get(name).map(|v| OpeningMode::parse(&v).unwrap_or_else(|| panic!("{name} の値が分からない: {v}")));
    let mode_a = opening("--opening").unwrap_or(OpeningMode::parse("default").unwrap());
    let modes = [mode_a, opening("--opponent-opening").unwrap_or(mode_a)];
    let config = Arc::new(GameConfig {
        rules: Rules::ppt2(),
        think: Duration::ZERO,
        late_next: Duration::ZERO, // 同じプロセスの中の探索には効かない(`EngineAgent::late_next` で再現する)
        rise_think: Duration::ZERO,
        decide_in_clear: [false; 2],
        clear_think: Duration::ZERO,
        max_pieces: num("--max-pieces", 2000) as u32,
        adjudicate: false,
        block_margin: num("--block-margin", 1) as u32,
        timed: true,
        time_pct: [100, 100],
        info: [InfoAt::LastLock; 2],
        midhold: [0, 0],
    });

    let next = Arc::new(AtomicU64::new(0));
    let totals = Arc::new(Mutex::new(Totals::default()));
    let mut handles = Vec::new();
    for _ in 0..threads {
        let (next, totals, weights, config) = (next.clone(), totals.clone(), [wa.clone(), wb.clone()], config.clone());
        handles.push(std::thread::spawn(move || loop {
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= games {
                break;
            }
            let seed = first + i;
            // 序盤の作戦の乱数は、対戦シミュレーターと同じ決め方
            let [mut a, mut b] = [0, 1].map(|s: usize| {
                let mut agent = EngineAgent::new(weights[s].clone(), config.rules.clone(), width, ["A", "B"][s])
                    .with_opening(modes[s], seed * 1000 + 1 + s as u64);
                agent.late_next = late_next;
                agent.forget_on_start = forget;
                agent.incoming_without_delay = no_delay;
                agent.history = Some(Vec::new());
                agent
            });
            let mut after: [Vec<After>; 2] = [Vec::new(), Vec::new()];
            let result = play_game_observed([&mut a, &mut b], seed, &config, &mut |side, p| after[side].push(After::of(p)))
                .expect("同じプロセス内の対局は失敗しない");
            let mut local = Totals::default();
            for (s, agent) in [a, b].into_iter().enumerate() {
                tally(&moves_of(agent, &after[s]), result.losses[s].is_some(), &config.rules, keep, min_rows, wreck_center, &mut local);
            }
            let mut t = totals.lock().unwrap();
            t.games += 1;
            t.pieces += local.pieces;
            t.cut_with_choice += local.cut_with_choice;
            for x in 0..10 {
                for y in 0..10 {
                    t.cut_table[x][y] += local.cut_table[x][y];
                }
            }
            t.cut_samples.extend(local.cut_samples.iter().cloned());
            t.cut_forced += local.cut_forced;
            for k in 0..4 {
                t.moves_by_strategy[k] += local.moves_by_strategy[k];
            }
            t.rush_with_well += local.rush_with_well;
            t.blocked += (result.stats[0].blocked + result.stats[1].blocked) as u64;
            t.a_wins += (result.winner == Some(0)) as u64;
            t.b_wins += (result.winner == Some(1)) as u64;
            t.episodes += local.episodes;
            t.peak += local.peak;
            t.best_chain += local.best_chain;
            t.fires += local.fires;
            t.center += local.center;
            t.side += local.side;
            t.breaks += local.breaks;
            t.tspins += local.tspins;
            t.lost += local.lost;
            t.good += local.good;
            t.wrecked += local.wrecked;
            t.high_center += local.high_center;
            for k in 0..8 {
                t.chain_hist[k] += local.chain_hist[k];
            }
            let room = keep.saturating_sub(t.samples.len());
            t.samples.extend(local.samples.into_iter().take(room));
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let t = totals.lock().unwrap();
    let e = t.episodes.max(1) as f64;
    println!(
        "対局 {} 手 {} A勝 {} B勝 {} / C4W {}回({:.1}回/100手)",
        t.games,
        t.pieces,
        t.a_wins,
        t.b_wins,
        t.episodes,
        t.episodes as f64 * 100.0 / t.pieces.max(1) as f64
    );
    println!(
        "平均: 貯めた {:.1}行 / 一番長い REN {:.1} / 消した手 {:.1} / 消さず中央 {:.1} / 消さず左右 {:.1} / REN切れ {:.2} / Tスピン {:.2}",
        t.peak as f64 / e,
        t.best_chain as f64 / e,
        t.fires as f64 / e,
        t.center as f64 / e,
        t.side as f64 / e,
        t.breaks as f64 / e,
        t.tspins as f64 / e
    );
    println!(
        "発火できた(7割以上) {:.1}% / 崩した(中央に3回以上・半分未満) {:.1}% / C4W の途中で負け {:.1}%",
        t.good as f64 * 100.0 / e,
        t.wrecked as f64 * 100.0 / e,
        t.lost as f64 * 100.0 / e
    );
    println!(
        "消さず高い中央 {:.2}回/100手 / 壁に止められた {:.2}回/100手 / 1局の手数(1人) {:.1}",
        t.high_center as f64 * 100.0 / t.pieces.max(1) as f64,
        t.blocked as f64 * 100.0 / t.pieces.max(1) as f64,
        t.pieces as f64 / 2.0 / t.games.max(1) as f64
    );
    println!("作戦の手数 通常/対抗/早撃ち/迎え撃ち {:?} / 自分に中あけ3行以上あるのに早撃ち {}", t.moves_by_strategy, t.rush_with_well);
    println!("REN の途中で切った手(中あけ2行以上): 消せたのに切った {} / 消せなかった {}", t.cut_with_choice, t.cut_forced);
    println!("消せたのに切った手の表(行=中あけの行数 2〜9、列=REN 0〜9): ");
    for x in 2..10 {
        println!("  {x}行 {:?}", t.cut_table[x]);
    }
    if keep > 0 {
        for c in t.cut_samples.iter().take(keep) {
            println!("##### {c}");
        }
    }
    println!("一番長い REN の分布(2刻み): {:?}", t.chain_hist);
    for (peak, s) in &t.samples {
        println!("===== 崩した例 貯めた {peak}行\n{s}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetrisai_core::generate;

    /// 中央4列(3〜6)をあけた `rows` 行の盤面
    fn well(rows: usize) -> Board {
        Board::from_rows(&vec!["###....###"; rows])
    }

    fn mv(before: Board, after: Board, combo_before: u32, lines: u32) -> Move {
        // 中央の一番低い所に I を寝かせて置く手
        let rules = Rules::ppt2();
        let placed = generate(&before, Piece::I, rules.spawn())
            .iter()
            .map(|m| m.placement)
            .find(|p| p.location.cells().iter().all(|&(x, y)| (3..=6).contains(&x) && y == 0))
            .expect("中央の底に I を置ける");
        Move { before, after, placed, usable: vec![Piece::I], strategy: Strategy::Counter, combo_before, lines, incoming: 0 }
    }

    #[test]
    fn 貯めた行を撃ち切れば発火できたと数える() {
        let moves: Vec<Move> = (0..5).map(|i| mv(well(5 - i), well(4 - i), i as u32, 1)).collect();
        let mut t = Totals::default();
        tally(&moves, false, &Rules::ppt2(), 0, 4, 3, &mut t);
        assert_eq!((t.pieces, t.episodes, t.peak, t.best_chain, t.good, t.breaks, t.lost), (5, 1, 5, 5, 1, 0, 0));
        assert_eq!(t.moves_by_strategy, [0, 0, 0, 5], "迎え撃ちも数える");
    }

    #[test]
    fn 消せるのに切った手と途中の負けを数える() {
        let moves = [mv(well(5), well(4), 0, 1), mv(well(4), well(4), 1, 0)];
        let mut t = Totals::default();
        tally(&moves, true, &Rules::ppt2(), 0, 4, 3, &mut t);
        assert_eq!((t.cut_with_choice, t.cut_forced, t.breaks), (1, 0, 1));
        assert_eq!((t.episodes, t.good, t.lost), (1, 0, 1));
    }
}
