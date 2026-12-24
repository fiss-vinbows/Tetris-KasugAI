//! AlphaZero 型の学習(M1 の蒸留)の記録を作る: 今の探索(Rydia など)どうしを対戦させ、1手ごとに
//! 「局面・合法手・探索の点・選んだ手」と、局が終わってから分かる「先 30手の攻撃・受けたおじゃま・負けたか・勝敗」を残す。
//!
//! 使い方:
//!   az_record --weights <重み.toml> [--b-weights <重み.toml>] --out <出力.bin>
//!             [--games 100] [--seed 1] [--threads N] [--width 64] [--max-pieces 300] [--opening td]
//! 対局の設定は学習室と同じ(時間あり・壁 1行・手数の上限で判定)。
//! 出力は1局面 `tetrisai_az::RECORD_BYTES` バイトの並び。横に <出力>.json(形の版・局面の数)を書く。

use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use tetrisai_arena::agent::EngineAgent;
use tetrisai_arena::game::{play_game_observed, GameConfig};
use tetrisai_az::{Pending, FORMAT_VERSION, RECORD_BYTES};
use tetrisai_core::Rules;
use tetrisai_engine::{OpeningMode, OpeningTracker, Weights};

/// 価値の目標を数える先の手数(設計書 5.3)
const HORIZON: usize = 30;

fn load_weights(path: &str) -> Weights {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("重みのファイルを読めない: {path}: {e}"));
    toml::from_str(&text).unwrap_or_else(|e| panic!("重みのファイルの形式が違う: {path}: {e}"))
}

fn make_agent(weights: &Weights, rules: &Rules, width: usize, mode: OpeningMode, seed: u64) -> EngineAgent {
    let mut agent = EngineAgent::new(weights.clone(), rules.clone(), width, "rec");
    agent.opening = Some(
        OpeningTracker::with_mode(seed, mode)
            .with_after_pc(weights.after_pc_seed, weights.after_pc_no_rival)
            .with_attacked_well(weights.td_attacked_well, weights.td_attacked_clears)
            .with_after_pc_vs_c4w(weights.after_pc_vs_c4w_plain)
            .with_pc_check(weights.td_pc_check)
            .with_td_pick(weights.td_pick)
            .with_free_pc(weights.td_free_pc),
    );
    agent.history = Some(Vec::new());
    agent
}

struct GameRecord {
    bytes: Vec<u8>,
    positions: usize,
    pieces: u32,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let num = |name: &str, default: u64| get(name).map(|s| s.parse().expect("数値を指定する")).unwrap_or(default);

    let wa = Arc::new(load_weights(&get("--weights").expect("--weights を指定する")));
    let wb = Arc::new(get("--b-weights").map_or_else(|| (*wa).clone(), |p| load_weights(&p)));
    let out_path = get("--out").expect("--out を指定する");
    let games = num("--games", 100);
    let first_seed = num("--seed", 1);
    let width = num("--width", 64) as usize;
    let mode = OpeningMode::parse(&get("--opening").unwrap_or("td".into())).expect("--opening の値が分からない");
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) as u64;
    let threads = num("--threads", (cores / 2).max(1)).min(games).max(1);
    let config = Arc::new(GameConfig {
        rules: Rules::ppt2(),
        think: Duration::ZERO,
        late_next: Duration::ZERO,
        rise_think: Duration::ZERO,
        decide_in_clear: [false; 2],
        clear_think: Duration::ZERO,
        max_pieces: num("--max-pieces", 300) as u32,
        adjudicate: true,
        block_margin: 1,
        timed: true,
        time_pct: [100, 100],
        // 実機の全自動と同じ時点の、相手の攻撃と盤面を見せる(2026-12-24)
        info: [tetrisai_arena::game::InfoAt::LastLock; 2],
        midhold: [0, 0],
    });

    let next = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel::<GameRecord>();
    let mut handles = Vec::new();
    for t in 0..threads {
        let (next, tx, config, wa, wb) = (next.clone(), tx.clone(), config.clone(), wa.clone(), wb.clone());
        handles.push(std::thread::spawn(move || loop {
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= games {
                break;
            }
            let seed = first_seed + i;
            // 序盤の作戦の乱数は対局ごとに変える(同じ種なら同じ記録になる)
            let mut a = make_agent(&wa, &config.rules, width, mode, seed * 1000 + t * 2 + 1);
            let mut b = make_agent(&wb, &config.rules, width, mode, seed * 1000 + t * 2 + 2);
            // 置いた後の (攻撃の合計, 受けたおじゃまの合計)
            let mut after: [Vec<(u32, u32)>; 2] = [Vec::new(), Vec::new()];
            let result = match play_game_observed([&mut a, &mut b], seed, &config, &mut |side, p| {
                after[side].push((p.stats.attack, p.stats.received))
            }) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("対局 {seed} に失敗: {e}");
                    continue;
                }
            };
            let mut rec = GameRecord { bytes: Vec::new(), positions: 0, pieces: result.stats[0].pieces + result.stats[1].pieces };
            for (side, agent) in [a, b].into_iter().enumerate() {
                let history = agent.history.unwrap_or_default();
                let cum = &after[side];
                let n = cum.len();
                let score = match result.winner {
                    Some(w) if w == side => 1.0,
                    Some(_) => 0.0,
                    None => 0.5,
                };
                let lost = result.losses[side].is_some();
                // 候補のある探索だけが置いた手に対応する
                let positions = history.iter().filter(|(_, r)| !r.candidates.is_empty());
                for (k, (root, search)) in positions.enumerate().take(n) {
                    let Some(p) = Pending::from_search(root, search, &config.rules, k as u16) else { continue };
                    let before = if k == 0 { (0, 0) } else { cum[k - 1] };
                    let end = cum[(k + HORIZON).min(n) - 1];
                    let attack = (end.0 - before.0) as f32;
                    let received = (end.1 - before.1) as f32;
                    let topout = (lost && n - k <= HORIZON) as u8 as f32;
                    p.write(attack, received, topout, score, &mut rec.bytes);
                    rec.positions += 1;
                }
            }
            if tx.send(rec).is_err() {
                break;
            }
        }));
    }
    drop(tx);

    let started = Instant::now();
    let mut file = File::create(&out_path).expect("出力を作れない");
    let (mut done, mut positions, mut pieces) = (0u64, 0usize, 0u64);
    for rec in rx {
        file.write_all(&rec.bytes).expect("書けない");
        done += 1;
        positions += rec.positions;
        pieces += rec.pieces as u64;
        if done % 20 == 0 || done == games {
            let sec = started.elapsed().as_secs_f64();
            eprintln!("{done}/{games} 局 {positions} 局面 ({:.0} 局面/秒、平均 {:.0} 手/局)", positions as f64 / sec, pieces as f64 / done as f64 / 2.0);
        }
    }
    for h in handles {
        h.join().ok();
    }
    let meta = serde_json::json!({
        "format_version": FORMAT_VERSION,
        "record_bytes": RECORD_BYTES,
        "positions": positions,
        "games": done,
        "first_seed": first_seed,
        "width": width,
        "horizon": HORIZON,
        "weights": get("--weights"),
        "b_weights": get("--b-weights"),
    });
    std::fs::write(format!("{out_path}.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
    println!("{positions} 局面を {out_path} に書いた({:.1}秒)", started.elapsed().as_secs_f64());
}
