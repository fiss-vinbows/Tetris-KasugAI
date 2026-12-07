//! 実機ログから組み立て直した局面(JSON Lines)で、トの字(TST の溝)と十字の穴(インペリアルクロス)があり T を使えた局面を数え、
//! 実際の手と、その局面で T を置ける Tスピンの手(置き方を全部並べた中の、2行以上消える Tスピン)を表示する(調べる道具。2026-11-23)。
//!
//! 使い方(TetrisAI フォルダで):
//!     cargo run --release -p tetrisai-engine --example log_slot_probe -- <局面の JSONL>

use serde_json::Value;
use tetrisai_core::movegen::generate;
use tetrisai_core::{Board, Piece, PlayerState, Rules, Spin};
use tetrisai_engine::shape;

fn piece(v: &Value) -> Option<Piece> {
    v.as_str().and_then(|s| s.chars().next()).and_then(Piece::from_char)
}

/// 十字の穴: 3行(y・y+1・y+2)が、十字の5マス(x,y)・(x-1..=x+1,y+1)・(x,y+2)だけ空いていて、ほかは埋まっている。
fn crosses(board: &Board) -> Vec<(usize, u32)> {
    let filled = |x: usize, y: u32| board.cols[x] >> y & 1 == 1;
    let mut out = Vec::new();
    for y in 0..board.max_height().saturating_sub(2) {
        for x in 1usize..9 {
            let holes = [(x, y), (x - 1, y + 1), (x, y + 1), (x + 1, y + 1), (x, y + 2)];
            // 十字の5マスが空き、まわり(四隅と左右の端)が埋まっている形(行のほかの所は問わない)
            let walls = [(x - 1, y), (x + 1, y), (x - 1, y + 2), (x + 1, y + 2)];
            let ends = [x.checked_sub(2).map(|cx| (cx, y + 1)), (x + 2 < 10).then_some((x + 2, y + 1))];
            let ok = holes.iter().all(|&(cx, cy)| !filled(cx, cy))
                && walls.iter().all(|&(cx, cy)| filled(cx, cy))
                && ends.iter().flatten().all(|&(cx, cy)| filled(cx, cy));
            if ok {
                out.push((x, y));
            }
        }
    }
    out
}

fn main() {
    let path = std::env::args().nth(1).expect("局面の JSONL");
    let rules = Rules::ppt2();
    let (mut tst, mut tst_used, mut cross, mut cross_used, mut tst_gen, mut cross_gen) = (0, 0, 0, 0, 0, 0);
    for line in std::fs::read_to_string(&path).unwrap().lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        if !r["valid"].as_bool().unwrap_or(false) {
            continue;
        }
        let rows: Vec<String> = r["board"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let rows: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let board = Board::from_rows(&rows);
        let t_ok = piece(&r["current"]) == Some(Piece::T) || piece(&r["hold"]) == Some(Piece::T);
        if !t_ok {
            continue;
        }
        let spin = r["spin"].as_bool().unwrap_or(false);
        let lines = r["lines"].as_i64().unwrap_or(0);
        // T で撃てる Tスピン(2行以上)の手が置き方の中にあるか
        let best_spin = generate(&board, Piece::T, rules.spawn())
            .iter()
            .filter(|m| m.placement.spin == Spin::Full)
            .map(|m| {
                let mut s = PlayerState::new(board);
                s.apply(&m.placement, &rules).lines
            })
            .max()
            .unwrap_or(0);
        let label = format!("局{} {}手目 置いた{} Tスピン{} 消した{} / Tで撃てる最大{}行", r["game"], r["n"], r["placed"], spin, lines, best_spin);
        if !shape::tst_slots(&board).is_empty() {
            tst += 1;
            tst_used += (spin && lines == 3) as u32;
            tst_gen += (best_spin >= 3) as u32;
            if !(spin && lines == 3) {
                println!("[トの字] {label}");
                for row in &rows {
                    println!("    {row}");
                }
            }
        }
        if !crosses(&board).is_empty() {
            cross += 1;
            cross_used += (spin && lines >= 2) as u32;
            cross_gen += (best_spin >= 2) as u32;
            if !(spin && lines >= 2) {
                println!("[十字] {label}");
                for row in &rows {
                    println!("    {row}");
                }
            }
        }
    }
    println!("トの字があり T を使えた局面 {tst}(TST を撃った {tst_used}・T の置き方に3行消える Tスピンがあった {tst_gen})");
    println!("十字の穴があり T を使えた局面 {cross}(Tスピンで2行以上消した {cross_used}・T の置き方に2行以上の Tスピンがあった {cross_gen})");
}
