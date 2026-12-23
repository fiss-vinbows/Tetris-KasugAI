//! 1人打ち(任意でおじゃまを一定の間隔で足す)で、T の使い道とただの消去の数を数える(2026-12-24)。
//! 使い方: cargo run --release -p tetrisai-engine --example solo_habit -- 重み.toml [手数 400] [局数 6] [おじゃま: 何手ごとに 0] [何行 4] [c4w]
//! 最後に c4w を付けると C4W も組む(付けなければ組まない)。最後の NEXT は見えないまま打つ(実機と同じ)
use tetrisai_core::{Piece, Rules, Spin};
use tetrisai_engine::{search, Root, SearchOptions, Weights};

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let num = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let weights: Weights = toml::from_str(&std::fs::read_to_string(&args[1]).expect("重みを読めない")).expect("重みの形式");
    let (pieces, games, every, rows) = (num(2, 400), num(3, 6), num(4, 0), num(5, 4) as u32);
    let c4w = args.last().is_some_and(|s| s == "c4w");
    let rules = Rules::ppt2();
    let (mut n, mut attack, mut t, mut fired, mut tetris, mut b2b, mut height, mut dead) = (0, 0, 0, 0, 0, 0, 0, 0);
    let mut starts = [0; 3];
    for g in 0..games {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(g as u64 + 1) | 1);
        let mut bag: Vec<Piece> = Vec::new();
        let mut draw = |rng: &mut Rng| {
            if bag.is_empty() {
                bag = Piece::ALL.to_vec();
            }
            let i = rng.next(bag.len());
            bag.remove(i)
        };
        let mut root = Root { no_c4w: !c4w, ..Default::default() };
        for _ in 0..5 {
            let p = draw(&mut rng);
            root.push_piece(p);
        }
        let mut hole = 0;
        for i in 0..pieces {
            let options = SearchOptions { width: 64, max_depth: 6, speculate: true };
            let Some(r) = search(&root, &options, &weights, &rules, &|| false) else {
                dead += 1;
                break;
            };
            let mv = r.candidates[0].mv;
            let used_empty_hold = root.hold.is_none() && root.queue[0] != mv.placement.location.piece;
            let result = {
                let mut s = root.state;
                s.apply(&mv.placement, &rules)
            };
            root.play(&mv.placement, &rules);
            for _ in 0..1 + used_empty_hold as usize {
                let p = draw(&mut rng);
                root.push_piece(p);
            }
            n += 1;
            attack += result.attack;
            height += root.state.board.max_height();
            b2b += result.back_to_back as u32;
            tetris += (result.lines == 4) as u32;
            if mv.placement.location.piece == Piece::T {
                t += 1;
                fired += (result.spin == Spin::Full && result.lines >= 2) as u32;
            }
            if result.ren == 0 && result.spin == Spin::None && !result.perfect_clear && (1..=3).contains(&result.lines) {
                starts[result.lines as usize - 1] += 1;
            }
            if every > 0 && (i + 1) % every == 0 {
                if rng.next(10) < 7 {
                    hole = rng.next(10);
                }
                root.state.board.add_garbage(rows, hole);
            }
        }
    }
    let p = |v: u32| 100.0 * v as f64 / n as f64;
    println!(
        "{}: {n}手 火力 {:.0} T→TSD {:.0}% テトリス {:.1} B2B {:.1} 始まりのただの1段 {:.2} 2段 {:.2} 3段 {:.2} 高さの平均 {:.1} 途中で負け {dead}/{games}(100手あたり)",
        args[1],
        p(attack),
        100.0 * fired as f64 / t as f64,
        p(tetris),
        p(b2b),
        p(starts[0]),
        p(starts[1]),
        p(starts[2]),
        height as f64 / n as f64
    );
}
