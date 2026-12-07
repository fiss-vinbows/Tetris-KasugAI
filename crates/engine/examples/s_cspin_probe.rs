//! 練習画面の局面(S を置く。人なら右に置いて TST→TSD の C-Spin を狙う)で、KasugAI の候補の順位と読み筋、
//! 人の置き方の順位と読み筋を比べる(調べるための道具。2026-12-07)。
//! 使い方(TetrisAI フォルダで): cargo run --release -p tetrisai-engine --example s_cspin_probe -- [重みの TOML] [幅] [c_spin_roof]
use tetrisai_core::{Board, Piece, PlayerState, Rules, Spin};
use tetrisai_engine::{search, Root, SearchOptions, Weights};

fn plan_text(root: &Root, plan: &[tetrisai_core::Move], rules: &Rules) -> String {
    let mut s = root.state;
    plan.iter()
        .map(|m| {
            let res = s.apply(&m.placement, rules);
            let mut t = format!("{:?}{:?}", m.placement.location.piece, m.placement.location.sorted_cells());
            if res.spin == Spin::Full {
                t += "スピン";
            } else if res.spin != Spin::None {
                t += "ミニ";
            }
            if res.lines > 0 {
                t += &format!("{}消", res.lines);
            }
            t
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or_else(|| "config/weights/b2b.toml".to_string());
    let width: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(64);
    let mut w: Weights = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    // 3つ目: C-spin の骨組み(屋根)の重み
    if let Some(v) = args.get(3).and_then(|s| s.parse().ok()) {
        w.c_spin_roof = v;
    }
    let rules = Rules::ppt2();
    // 画像から読んだ盤面(上から)
    let rows = ["####......", "####....##", "####.#####", "#####.####", "######.###", "#######.##"];
    let queue = vec![Piece::S, Piece::Z, Piece::I, Piece::O, Piece::T, Piece::J];
    let root = Root { state: PlayerState::new(Board::from_rows(&rows)), hold: None, queue, ..Default::default() };
    let r = search(&root, &SearchOptions { width, max_depth: 6, speculate: false }, &w, &rules, &|| false).unwrap();
    println!("重み {path} c_spin_roof {} 幅 {width}", w.c_spin_roof); println!(" 読んだ手数 {} 局面 {}", r.depth, r.nodes);
    println!("最善の読み筋: {}", plan_text(&root, &r.plan, &rules));
    for (i, c) in r.candidates.iter().enumerate() {
        let cells = c.mv.placement.location.sorted_cells();
        let mut s = root.state;
        let res = s.apply(&c.mv.placement, &rules);
        let human = c.mv.placement.location.piece == Piece::S && cells.iter().any(|&(x, y)| x == 8 && y == 5);
        if i < 10 || human {
            println!(
                "  {:>3}位 {:>8.2} {:?} {:?} 消{}{}",
                i + 1,
                c.score,
                c.mv.placement.location.piece,
                cells,
                res.lines,
                if human { "  ← 人の置き方" } else { "" }
            );
        }
    }
    // 最善の読み筋を置いた後の盤面と、その先(T と仮の NEXT)の読み筋
    let mut after = root.state;
    let mut used = Vec::new();
    for m in &r.plan {
        after.apply(&m.placement, &rules);
        used.push(m.placement.location.piece);
    }
    println!("読み筋の後の盤面(C-spin の骨組みの残り {:?}):", tetrisai_engine::shape::c_spin_roof(&after.board, rules.spawn()).map(|c| c.missing));
    for row in after.board.to_rows().iter() {
        println!("   {row}");
    }
    let mut left: Vec<Piece> = root.queue.clone();
    for p in &used {
        if let Some(i) = left.iter().position(|q| q == p) {
            left.remove(i);
        }
    }
    let mut queue2 = left.clone();
    queue2.extend([Piece::L, Piece::T, Piece::O, Piece::I, Piece::S]);
    let root2 = Root { state: after, hold: None, queue: queue2.clone(), ..Default::default() };
    let r3 = search(&root2, &SearchOptions { width, max_depth: 6, speculate: false }, &w, &rules, &|| false).unwrap();
    println!("その先(ミノ {:?}): {}", queue2, plan_text(&root2, &r3.plan, &rules));
    // 人の置き方を置いた後の読み筋(残りのミノで探索)
    if let Some(c) = r.candidates.iter().find(|c| {
        c.mv.placement.location.piece == Piece::S
            && c.mv.placement.location.sorted_cells().iter().any(|&(x, y)| x == 8 && y == 5)
    }) {
        let mut state = root.state;
        state.apply(&c.mv.placement, &rules);
        let next = Root { state, hold: None, queue: root.queue[1..].to_vec(), ..Default::default() };
        let r2 = search(&next, &SearchOptions { width, max_depth: 5, speculate: false }, &w, &rules, &|| false).unwrap();
        println!("人の置き方の後の読み筋: {}", plan_text(&next, &r2.plan, &rules));
    }
}
