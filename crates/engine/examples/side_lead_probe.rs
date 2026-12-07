//! 片側3列を高く積む形(`side_lead`)の重みを変えて、1人で打たせた時の形を数える道具(2026-11-15・ユーザー「左右どちらかを3列高く積んで
//! C4W に移行するか通常の火力構築かを選べるのが勝ちパターン」)。60手打たせ、8手ごとに2行のおじゃまを送る(CC2 の攻撃の代わり)。
//! 使い方: cargo run --release -p tetrisai-engine --example side_lead_probe -- <重みの TOML> [side_lead の値をカンマ区切り]
use tetrisai_core::{Piece, PlayerState, Rules};
use tetrisai_engine::{search, shape, IncomingGarbage, Root, SearchOptions, Weights};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or("config/weights/b2b.toml".into());
    let values: Vec<f32> = args.get(2).map_or(vec![0.0, 1.0, 2.0], |s| s.split(',').map(|v| v.parse().unwrap()).collect());
    let base: Weights = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let rules = Rules::ppt2();
    for v in values {
        let w = Weights { side_lead: v, ..base.clone() };
        let (mut lead2, mut moves, mut c4w, mut ren4, mut tsd, mut tetris, mut attack, mut dead) = (0, 0, 0, 0, 0, 0, 0u32, 0);
        let n = 24u64;
        for game in 1..=n {
            let mut rng = game.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut rnd = move || { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; rng };
            let mut bag: Vec<Piece> = Vec::new();
            let mut next = |r: &mut dyn FnMut() -> u64| { if bag.is_empty() { bag = Piece::ALL.to_vec(); } bag.remove((r() % bag.len() as u64) as usize) };
            let mut root = Root { state: PlayerState::new(Default::default()), queue: (0..6).map(|_| next(&mut rnd)).collect(), ..Default::default() };
            let mut was_c4w = false;
            for step in 0..60 {
                if step % 8 == 7 { root.incoming.push(IncomingGarbage { lines: 2, delay: 0 }); }
                let Some(r) = search(&root, &SearchOptions { width: 128, max_depth: 6, speculate: false }, &w, &rules, &|| false) else { dead += 1; break };
                let Some(c) = r.candidates.first() else { dead += 1; break };
                let mut st = root.state;
                let res = st.apply(&c.mv.placement, &rules);
                attack += res.attack;
                if res.spin == tetrisai_core::Spin::Full && res.lines >= 2 { tsd += 1; }
                if res.spin == tetrisai_core::Spin::None && res.lines == 4 { tetris += 1; }
                if st.consecutive_clears == 4 { ren4 += 1; }
                root.play(&c.mv.placement, &rules);
                // 消さない手で予告がせり上がる
                if res.lines == 0 && !root.incoming.is_empty() {
                    let lines: u32 = root.incoming.drain(..).map(|g| g.lines).sum();
                    let hole = (rnd() % 10) as usize;
                    if root.state.board.add_garbage(lines, hole) { dead += 1; break; }
                } else if res.lines > 0 && !root.incoming.is_empty() {
                    let mut left = res.attack;
                    root.incoming.retain_mut(|g| { let k = g.lines.min(left); g.lines -= k; left -= k; g.lines > 0 });
                }
                if root.state.board.max_height() >= 20 { dead += 1; break; }
                let b = &root.state.board;
                moves += 1;
                if shape::side_lead(b) >= 2 { lead2 += 1; }
                let now_c4w = shape::ren_rows(b) >= 3;
                if now_c4w && !was_c4w { c4w += 1; }
                was_c4w = now_c4w;
                root.push_piece(next(&mut rnd));
            }
        }
        println!("side_lead={v:>4}: 片側2段以上の手 {:.1}% / C4W に移った {c4w}回 / 4REN 以上 {ren4}回 / TSD以上 {tsd} / テトリス {tetris} / 攻撃 {:.1}/局 / 負け {dead}/{n}",
            lead2 as f32 * 100.0 / moves as f32, attack as f32 / n as f32);
    }
}
