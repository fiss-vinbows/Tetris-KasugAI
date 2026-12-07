//! 実機ログから組み立て直した局面(JSON Lines。1行に盤面・操作ミノ・HOLD・NEXT・予告・B2B)を探索にかけ、1手目の候補と
//! 点数・読み筋を表示する(調べるための道具。2026-11-23)。相手の情報と序盤の作戦は無しで読む。
//!
//! 使い方(TetrisAI フォルダで):
//!     cargo run --release -p tetrisai-engine --example log_position_probe -- <局面の JSONL> <局> <手目> [重みの TOML] [幅]

use serde_json::Value;
use tetrisai_core::{Board, Piece, PlayerState, Rules};
use tetrisai_engine::{search, IncomingGarbage, Root, SearchOptions, Weights};

fn piece(v: &Value) -> Option<Piece> {
    v.as_str().and_then(|s| s.chars().next()).and_then(Piece::from_char)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, game, n) = (&args[1], args[2].parse::<u64>().unwrap(), args[3].parse::<u64>().unwrap());
    let weights_path = args.get(4).cloned().unwrap_or_else(|| "config/weights/b2b.toml".to_string());
    let width: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(64);
    let weights: Weights = toml::from_str(&std::fs::read_to_string(&weights_path).unwrap()).unwrap();
    let rules = Rules::ppt2();
    let rec: Value = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["game"].as_u64() == Some(game) && r["n"].as_u64() == Some(n))
        .expect("その局面が無い");
    let rows: Vec<String> = rec["board"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
    let rows: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
    let board = Board::from_rows(&rows);
    let mut queue = vec![piece(&rec["current"]).expect("操作ミノが無い")];
    queue.extend(rec["queue"].as_array().unwrap().iter().filter_map(piece));
    let mut state = PlayerState::new(board);
    state.back_to_back = rec["b2b"].as_bool().unwrap_or(false);
    let pending = rec["pending"].as_u64().unwrap_or(0) as u32;
    let root = Root {
        state,
        hold: piece(&rec["hold"]),
        queue: queue.clone(),
        incoming: if pending > 0 { vec![IncomingGarbage { lines: pending, delay: 0 }] } else { Vec::new() },
        ..Default::default()
    };
    println!("局{game} {n}手目 操作{:?} HOLD{:?} 次{:?} 予告{pending} B2B{} 実際に置いたミノ {} 消した {}", queue[0], root.hold, &queue[1..], state.back_to_back, rec["placed"], rec["lines"]);
    for r in &rows {
        println!("   {r}");
    }
    let r = search(&root, &SearchOptions { width, max_depth: 6, speculate: false }, &weights, &rules, &|| false).expect("手が無い");
    println!("幅{width}の候補(上位12):");
    for c in r.candidates.iter().take(12) {
        let mut s = root.state;
        let res = s.apply(&c.mv.placement, &rules);
        println!(
            "  {:>8.2} {:?} {:?} spin{:?} 消した{}",
            c.score,
            c.mv.placement.location.piece,
            c.mv.placement.location.sorted_cells(),
            c.mv.placement.spin,
            res.lines
        );
    }
    println!("読み筋:");
    let mut s = root.state;
    for m in &r.plan {
        let res = s.apply(&m.placement, &rules);
        println!("  {:?} {:?} spin{:?} 消した{} 高さ{}", m.placement.location.piece, m.placement.location.sorted_cells(), m.placement.spin, res.lines, s.board.max_height());
    }
    for row in s.board.to_rows() {
        println!("   {row}");
    }
}
