//! 実機ログから組み立て直した局面(JSON Lines)を、パフェの後などの空の盤面から序盤の作戦(`OpeningTracker`)に順に通し、
//! 手ごとにテンプレが続いているか・撃った回数・ずらした段数・図の数を表示する(調べる道具。2026-11-23)。
//! 盤面は前の手を置いた後(せり上がりも含む)。相手の情報は無し。
//!
//! 使い方(TetrisAI フォルダで):
//!     cargo run --release -p tetrisai-engine --example log_opening_replay -- <局面の JSONL> <局> <最初の手目> <手数> [--opening の値] [重み]

use serde_json::Value;
use tetrisai_core::{Board, Piece, PlayerState, Rules};
use tetrisai_engine::{IncomingGarbage, Opening, OpeningMode, OpeningTracker, Root, Weights};

fn piece(v: &Value) -> Option<Piece> {
    v.as_str().and_then(|s| s.chars().next()).and_then(Piece::from_char)
}

fn board_of(v: &Value) -> Board {
    let rows: Vec<String> = v.as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
    let rows: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
    Board::from_rows(&rows)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, game, start, count) =
        (&args[1], args[2].parse::<u64>().unwrap(), args[3].parse::<u64>().unwrap(), args[4].parse::<usize>().unwrap());
    let mode = OpeningMode::parse(args.get(5).map_or("td", |s| s.as_str())).expect("--opening の値");
    let weights: Weights =
        toml::from_str(&std::fs::read_to_string(args.get(6).map_or("config/weights/b2b.toml", |s| s.as_str())).unwrap()).unwrap();
    let rules = Rules::ppt2();
    let recs: Vec<Value> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["game"].as_u64() == Some(game))
        .collect();
    let first = recs.iter().position(|r| r["n"].as_u64() == Some(start)).expect("その手が無い");
    let mut tracker = OpeningTracker::with_mode(1, mode)
        .with_after_pc(weights.after_pc_seed, weights.after_pc_no_rival)
        .with_attacked_well(weights.td_attacked_well, weights.td_attacked_clears)
        .with_after_pc_vs_c4w(weights.after_pc_vs_c4w_plain)
        .with_pc_check(weights.td_pc_check);
    for i in first..(first + count).min(recs.len()) {
        let r = &recs[i];
        // 置く前の盤面 = 前の手の後の盤面(最初の手は空の盤面)
        let board = if i == first { Board::default() } else { board_of(&recs[i - 1]["after"]) };
        let mut queue = vec![piece(&r["current"]).unwrap_or(Piece::I)];
        queue.extend(r["queue"].as_array().unwrap().iter().filter_map(piece));
        let pending = r["pending"].as_u64().unwrap_or(0) as u32;
        let root = Root {
            state: PlayerState::new(board),
            hold: piece(&r["hold"]),
            queue,
            incoming: if pending > 0 { vec![IncomingGarbage { lines: pending, delay: 0 }] } else { Vec::new() },
            ..Default::default()
        };
        let op = tracker.observe(&root, &rules);
        let state = match &op {
            Opening::Template(t) => format!("テンプレ {} 撃った{} ずらした{} 図{}", t.name, t.clears, t.rise, t.forms.len()),
            other => format!("{other:?}"),
        };
        println!("{}手目 置く前の高さ{} 予告{} → {}  (実際: {} 消した{})", r["n"], board.max_height(), pending, state, r["placed"], r["lines"]);
    }
}
