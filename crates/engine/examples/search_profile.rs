//! 探索のどこに時間がかかるかを測る: 1人打ちの途中の局面を集めて、探索・置き場所の生成・置いた後の盤面づくりの時間を別々に測る。
//! 使い方: search_profile 重み.toml [幅 64] [局面 40] [スレッド 1]
use std::time::Instant;
use tetrisai_core::{Piece, Rules};
use tetrisai_engine::{eval, search, set_search_threads, IncomingGarbage, Root, SearchOptions, Weights};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let num = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let weights: Weights = toml::from_str(&std::fs::read_to_string(&args[1]).expect("重みを読めない")).expect("重みの形式");
    let (width, count, threads) = (num(2, 64), num(3, 40), num(4, 1));
    if threads > 1 {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build_global().unwrap();
        set_search_threads(threads);
    }
    let rules = Rules::ppt2();
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move |n: usize| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s % n as u64) as usize
    };
    let mut bag: Vec<Piece> = Vec::new();
    let mut draw = |next: &mut dyn FnMut(usize) -> usize| {
        if bag.is_empty() {
            bag = Piece::ALL.to_vec();
        }
        let i = next(bag.len());
        bag.remove(i)
    };
    let mut root = Root::default();
    for _ in 0..5 {
        let p = draw(&mut next);
        root.push_piece(p);
    }
    let mut roots = Vec::new();
    let mut n = 0;
    while roots.len() < count {
        root.c4w_open = n % 40 > 20;
        let r = search(&root, &SearchOptions { width: 16, max_depth: 6, speculate: false }, &weights, &rules, &|| false).expect("手が無い");
        let mv = r.candidates[0].mv;
        let extra = root.hold.is_none() && root.queue[0] != mv.placement.location.piece;
        root.play(&mv.placement, &rules);
        for _ in 0..1 + extra as usize {
            let p = draw(&mut next);
            root.push_piece(p);
        }
        n += 1;
        if n % 12 == 0 {
            root.incoming = vec![IncomingGarbage { lines: 4, ..Default::default() }];
        }
        if n % 3 == 0 {
            roots.push(root.clone());
        }
        if root.state.board.max_height() > 16 {
            root.state.board = Default::default();
        }
    }
    let run = |name: &str, o: SearchOptions, w: &Weights| {
        let mut best = f64::MAX;
        let mut nodes = 0;
        for _ in 0..3 {
            let t = Instant::now();
            nodes = roots.iter().map(|r| search(r, &o, w, &rules, &|| false).map_or(0, |x| x.nodes)).sum::<u64>();
            best = best.min(t.elapsed().as_secs_f64());
        }
        println!("{name}: 1局面 {:.2} ミリ秒・{} 手・1手 {:.2} マイクロ秒", best * 1e3 / count as f64, nodes / count as u64, best * 1e6 / nodes as f64);
    };
    // 最後の NEXT がまだ見えていない局面なので、`next_table` があれば来うるミノごとの用意も読む
    let plain = Weights { speculate: false, speculate_deep: 0, next_table: 0, ..weights.clone() };
    let one = Weights { speculate: true, ..plain.clone() };
    let deep = Weights { speculate_deep: 8, speculate_keep: 2, ..one.clone() };
    let table = Weights { next_table: 32, ..one.clone() };
    let both = Weights { next_table: 32, ..deep.clone() };
    let o = SearchOptions { width, max_depth: 6, speculate: false };
    run("重みのファイルのまま", o, &weights);
    run("見えているミノだけ", o, &plain);
    run("予測1手", o, &one);
    run("予測2手(8局面)", o, &deep);
    run("予測1手 + ミノごとの用意", o, &table);
    run("予測2手 + ミノごとの用意", o, &both);
    // 部品ごと
    let boards: Vec<_> = roots.iter().map(|r| r.state).collect();
    let mut moves = Vec::new();
    let t = Instant::now();
    let mut k = 0usize;
    for _ in 0..200 {
        for b in &boards {
            for p in Piece::ALL {
                tetrisai_core::generate_into(&b.board, p, rules.spawn(), &mut moves);
                k += moves.len();
            }
        }
    }
    println!("置き場所の生成: 1手 {:.3} マイクロ秒(1局面1ミノ {:.2} マイクロ秒・{:.0} 手)", t.elapsed().as_secs_f64() * 1e6 / k as f64, t.elapsed().as_secs_f64() * 1e6 / (200 * boards.len() * 7) as f64, k as f64 / (200 * boards.len() * 7) as f64);
    let mut all = Vec::new();
    for b in &boards {
        for p in Piece::ALL {
            tetrisai_core::generate_into(&b.board, p, rules.spawn(), &mut moves);
            all.extend(moves.iter().map(|m| (*b, *m)));
        }
    }
    let t = Instant::now();
    let mut x = 0;
    let mut after = Vec::new();
    for (b, m) in &all {
        let mut s = *b;
        x += s.apply(&m.placement, &rules).lines;
        after.push(s);
    }
    std::hint::black_box(x);
    println!("置いた後の盤面づくり: 1手 {:.3} マイクロ秒", t.elapsed().as_secs_f64() * 1e6 / all.len() as f64);
    for (name, w) in [("ふつう", &weights), ("C4W を組む間", weights.c4w_open.as_deref().unwrap_or(&weights))] {
        let t = Instant::now();
        let mut sum = 0.0;
        for s in &after {
            sum += eval::evaluate(w, &rules, &s.board, s.back_to_back, &eval::EvalContext { t_available: 1, ..Default::default() });
        }
        std::hint::black_box(sum);
        println!("評価({name}): 1手 {:.3} マイクロ秒", t.elapsed().as_secs_f64() * 1e6 / all.len() as f64);
    }
}
