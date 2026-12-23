//! 評価関数のどの項目に時間がかかるかを測る: 重みを1つずつ 0 にして(その項目の計算が飛ぶ)、同じ盤面の評価にかかる時間を比べる。
//! 使い方: eval_profile 重み.toml [区画(top|counter|c4w_open)]
use std::time::Instant;
use tetrisai_core::{Board, Rules};
use tetrisai_engine::{eval, Weights};

/// でたらめに積んだ盤面(中あけ・おじゃまの行・穴を混ぜる)
fn boards(n: usize) -> Vec<Board> {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut r = move |m: u64| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s % m
    };
    (0..n)
        .map(|_| {
            let mut b = Board::new();
            let base = 2 + r(12);
            let center = r(3) == 0;
            for x in 0..10 {
                let h = if center && (3..7).contains(&x) { r(3) } else { base + r(4) };
                b.cols[x] = (1u64 << h) - 1;
            }
            let garbage = r(6);
            let hole = r(10) as usize;
            for x in 0..10 {
                b.cols[x] = (b.cols[x] << garbage) | if x == hole { 0 } else { (1u64 << garbage) - 1 };
            }
            for _ in 0..r(3) {
                let (x, y) = (r(10) as usize, r(8));
                b.cols[x] &= !(1u64 << y);
            }
            b.clear_full_lines();
            b
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("重みを読めない");
    let mut table: toml::Table = toml::from_str(&text).expect("重みを読めない");
    let part = args.get(2).map(String::as_str).unwrap_or("top");
    if part != "top" {
        table = table[part].as_table().expect("区画が無い").clone();
    }
    let rules = Rules::ppt2();
    let bs = boards(4000);
    let time = |t: &toml::Table| -> f64 {
        let w: Weights = t.clone().try_into().expect("重みにならない");
        let ctx = eval::EvalContext { t_available: 1, ..Default::default() };
        let mut best = f64::MAX;
        for _ in 0..9 {
            let t0 = Instant::now();
            let mut sum = 0.0f32;
            for b in &bs {
                sum += eval::evaluate(&w, &rules, b, false, &ctx);
            }
            std::hint::black_box(sum);
            best = best.min(t0.elapsed().as_secs_f64());
        }
        best / bs.len() as f64 * 1e9
    };
    // 形の判定を1つずつ
    use tetrisai_engine::shape as sh;
    let sp = rules.spawn();
    let fns: Vec<(&str, Box<dyn Fn(&Board) -> usize>)> = vec![
        ("tsd_slots", Box::new(|b| sh::tsd_slots(b).len())),
        ("tst_slots", Box::new(|b| sh::tst_slots(b).len())),
        ("t_notches", Box::new(|b| sh::t_notches(b).1 as usize)),
        ("near_notches", Box::new(|b| sh::near_notches(b) as usize)),
        ("c_spin_roof", Box::new(move |b| sh::c_spin_roof(b, sp).is_some() as usize)),
        ("center_well_rows_connected", Box::new(|b| sh::center_well_rows_connected(b) as usize)),
        ("center_well_seed", Box::new(|b| sh::center_well_seed(b) as usize)),
        ("center_well_side_diff", Box::new(|b| sh::center_well_side_diff(b) as usize)),
        ("ren_rows", Box::new(|b| sh::ren_rows(b) as usize)),
        ("c4w_donate", Box::new(|b| sh::c4w_donate(b).is_some() as usize)),
        ("c4w_rows_with_donate", Box::new(|b| sh::c4w_rows_with_donate(b) as usize)),
        ("c4w_seed_mid", Box::new(|b| sh::c4w_seed_mid(b) as usize)),
        ("has_air_tsd", Box::new(sh::has_air_tsd)),
        ("garbage_hole_overstack", Box::new(|b| sh::garbage_hole_overstack(b) as usize)),
        ("garbage_rows", Box::new(|b| sh::garbage_rows(b) as usize)),
        ("max_height", Box::new(|b| b.max_height() as usize)),
        ("tetris_well_rows", Box::new(|b| sh::tetris_well_rows(b) as usize)),
        ("pc_threat", Box::new(|b| sh::pc_threat(b) as usize)),
    ];
    for (name, f) in &fns {
        let mut best = f64::MAX;
        for _ in 0..9 {
            let t0 = Instant::now();
            let mut sum = 0;
            for b in &bs {
                sum += f(std::hint::black_box(b));
            }
            std::hint::black_box(sum);
            best = best.min(t0.elapsed().as_secs_f64());
        }
        println!("{:7.1} {name}", best / bs.len() as f64 * 1e9);
    }
    let all = time(&table);
    println!("全部 {all:.0} ナノ秒/局面");
    let mut out: Vec<(f64, String)> = Vec::new();
    for (k, v) in table.clone() {
        let zero = match &v {
            toml::Value::Float(x) if *x != 0.0 => toml::Value::Float(0.0),
            toml::Value::Integer(x) if *x != 0 => toml::Value::Integer(0),
            toml::Value::Boolean(true) => toml::Value::Boolean(false),
            _ => continue,
        };
        let mut t = table.clone();
        t.insert(k.clone(), zero);
        out.push((all - time(&t), k));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (d, k) in out.iter().take(18) {
        println!("{d:7.0} {k}");
    }
}
