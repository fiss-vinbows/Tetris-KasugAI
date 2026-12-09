//! テトリスの井戸の列の位置(`well_edge`・`well_second`)の重みを変えて、1人で打たせた時の井戸の列と消し方を数える道具
//! (2026-12-08・ユーザー「テトリス消しと TSD を両立するのにふさわしい場所は端から3列目〜5列目」)。
//! 60手打たせ、8手ごとに2行のおじゃまを送る(CC2 の攻撃の代わり。side_lead_probe と同じ)。
//! 使い方: cargo run --release -p tetrisai-engine --example well_col_probe -- <重みの TOML> [端,2列目 の組をセミコロン区切り。例 0,0;-1,-0.5]
use tetrisai_core::{Piece, PlayerState, Rules};
use tetrisai_engine::{search, shape, IncomingGarbage, Root, SearchOptions, Weights};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or("config/weights/b2b.toml".into());
    let values: Vec<(f32, f32)> = args.get(2).map_or("0,0;-1,-0.5;-2,-1".into(), |s: &String| s.clone()).split(';')
        .map(|p| { let mut it = p.split(',').map(|v| v.trim().parse::<f32>().unwrap()); (it.next().unwrap(), it.next().unwrap()) }).collect();
    let base: Weights = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let rules = Rules::ppt2();
    for v in values {
        let w = Weights { well_edge: v.0, well_second: v.1, ..base.clone() };
        let (mut moves, mut c4w, mut ren4, mut tsd, mut tetris, mut attack, mut dead) = (0, 0, 0, 0, 0, 0u32, 0);
        // 井戸(深さ2以上)の列の距離(端から 0〜4)ごとの手数
        let mut wells = [0u32; 5];
        let mut no_well = 0u32;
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
                match well(b) { Some(x) => wells[x.min(9 - x)] += 1, None => no_well += 1 }
                let now_c4w = shape::ren_rows(b) >= 3;
                if now_c4w && !was_c4w { c4w += 1; }
                was_c4w = now_c4w;
                root.push_piece(next(&mut rnd));
            }
        }
        let pct = |k: u32| k as f32 * 100.0 / moves as f32;
        println!("端={:>4} 2列目={:>4}: 井戸 端 {:.1}% / 2列目 {:.1}% / 3列目 {:.1}% / 4列目 {:.1}% / 5列目 {:.1}% / 井戸なし {:.1}% | C4W {c4w}回 / 4REN+ {ren4} / TSD以上 {tsd} / テトリス {tetris} / 攻撃 {:.1}/局 / 負け {dead}/{n}",
            v.0, v.1, pct(wells[0]), pct(wells[1]), pct(wells[2]), pct(wells[3]), pct(wells[4]), pct(no_well), attack as f32 / n as f32);
    }
}

/// 一番低い列が、ほかの列が埋まった行で2段以上の井戸になっていれば、その列
fn well(b: &tetrisai_core::Board) -> Option<usize> {
    let (x, h) = (0..10).map(|x| (x, b.column_height(x))).min_by_key(|&(_, h)| h)?;
    let full = b.cols.iter().enumerate().filter(|&(i, _)| i != x).fold(!0u64, |acc, (_, &c)| acc & c);
    ((full >> h).trailing_ones() >= 2).then_some(x)
}
