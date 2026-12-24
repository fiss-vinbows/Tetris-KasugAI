//! 1手ごとの記録(`ARENA_TRACE=all` の標準エラー)の盤面を、評価の項目ごとの値に直して書き出す道具(2026-12-25)。
//! 盤面の評価は重みについて1次式なので、重みを1つだけ 1 にして評価すれば、その項目の値になる。
//! 使い方: cargo run --release -p tetrisai-engine --example feature_dump -- <重みの TOML> <記録.err[+記録.err…]> <A|B> <出力.f32>
//! 出力は1手が1行の f32 の並び(列の名前は標準出力に出す)。

use std::collections::HashMap;
use std::io::Write;
use tetrisai_core::{Board, Piece, Rules};
use tetrisai_engine::eval::{evaluate, EvalContext, Garbage, Weights};
use tetrisai_engine::shape;

fn field<'a>(l: &'a str, key: &str) -> Option<&'a str> {
    let i = l.find(key)? + key.len();
    l[i..].trim_start().split(' ').next()
}

fn num(l: &str, key: &str) -> Option<f32> {
    field(l, key)?.trim_start_matches('+').parse().ok()
}

/// 「高さ 9→14」のような組の、後ろの数
fn after(l: &str, key: &str) -> Option<f32> {
    let i = l.find(key)? + key.len();
    let rest = &l[i..];
    let j = rest.find('→')? + '→'.len_utf8();
    rest[j..].trim_start().split(' ').next()?.parse().ok()
}

/// 自分で作った穴とおじゃまの穴を分けるなど、今の評価に無い項目
fn split(b: &Board) -> [f32; 16] {
    let g = shape::garbage_rows(b);
    let top = b.max_height();
    let hs: Vec<u32> = (0..10).map(|x| b.column_height(x)).collect();
    let (mut own, mut own_cov, mut garb) = (0, 0, 0);
    for x in 0..10 {
        for y in 0..hs[x] {
            if b.cols[x] >> y & 1 == 0 {
                if y < g {
                    garb += 1;
                } else {
                    own += 1;
                    own_cov += (hs[x] - y - 1).min(6);
                }
            }
        }
    }
    // おじゃまの穴の列が、上下の行で変わる回数
    let hole = |y: u32| (0..10).find(|&x| b.cols[x] >> y & 1 == 0);
    let cheese = (1..g).filter(|&y| hole(y) != hole(y - 1)).count();
    // 一番低い列を井戸とみなし、その列だけを残して埋まっている段数
    let well = (0..10).min_by_key(|&x| hs[x]).unwrap();
    let full = b.cols.iter().enumerate().filter(|&(k, _)| k != well).fold(!0u64, |a, (_, &c)| a & c);
    let depth = (full >> hs[well]).trailing_ones();
    let d = depth.min(4) as f32;
    let side = well.min(9 - well);
    // 井戸のほかで、両隣より3段以上低い列の深さの合計
    let second: u32 = (0..10)
        .filter(|&x| x != well)
        .map(|x| {
            let l = if x == 0 { 99 } else { hs[x - 1] };
            let r = if x == 9 { 99 } else { hs[x + 1] };
            l.min(r).saturating_sub(hs[x]).saturating_sub(2)
        })
        .sum();
    // あと1マスで消える行(おじゃまを除く)
    let ready = (g..top).filter(|&y| (0..10).filter(|&x| b.cols[x] >> y & 1 == 0).count() == 1).count();
    let trans: u32 = b.cols.iter().map(|&c| (c ^ (c << 1 | 1)).count_ones()).sum();
    // 一番上のおじゃまの穴の上に被さっているマスの数
    let cover = if g == 0 { 0 } else { hole(g - 1).map_or(0, |x| (b.cols[x] >> g).count_ones()) };
    let on = |k: usize| if side == k { d } else { 0.0 };
    [
        own as f32,
        own_cov as f32,
        garb as f32,
        cheese as f32,
        on(0),
        on(1),
        on(2),
        on(3) + on(4),
        (depth >= 4) as u32 as f32,
        depth.saturating_sub(4) as f32,
        second as f32,
        ready as f32,
        hs[well] as f32,
        *hs[3..7].iter().max().unwrap() as f32,
        trans as f32,
        cover as f32,
    ]
}

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let rules = Rules::ppt2();
    // 小数の重みを全部 0 にした物を土台にする(切り替えの設定と段数はそのまま)
    let mut t: toml::Table = std::fs::read_to_string(&arg[0]).unwrap().parse().unwrap();
    t.retain(|_, v| !v.is_table());
    for (k, v) in t.iter_mut() {
        match v {
            toml::Value::Float(f) => *f = 0.0,
            toml::Value::Array(a) if k != "codename" => a.iter_mut().for_each(|x| *x = toml::Value::Float(0.0)),
            _ => {}
        }
    }
    let base: Weights = toml::Value::Table(t.clone()).try_into().unwrap();
    // C-spin の屋根の下を穴に数えない動きは、点がごく小さくても 0 でなければ働く
    let base = Weights { c_spin_roof: 1e-6, c4w_safety: false, ..base };
    type Set = fn(&mut Weights);
    let items: Vec<(&str, Set)> = vec![
        ("cell_coveredness", |w| w.cell_coveredness = 1.0),
        ("holes", |w| w.holes = 1.0),
        ("row_transitions", |w| w.row_transitions = 1.0),
        ("height", |w| w.height = 1.0),
        ("height_upper_half", |w| w.height_upper_half = 1.0),
        ("height_upper_quarter", |w| w.height_upper_quarter = 1.0),
        ("overflow", |w| w.overflow = 1.0),
        ("tetris_well_depth", |w| w.tetris_well_depth = 1.0),
        ("high_well_extra", |w| w.high_well_extra = 1.0),
        ("well_edge", |w| w.well_edge = 1.0),
        ("well_second", |w| w.well_second = 1.0),
        ("tslot0", |w| w.tslot[0] = 1.0),
        ("tslot1", |w| w.tslot[1] = 1.0),
        ("tslot2", |w| w.tslot[2] = 1.0),
        ("tslot3", |w| w.tslot[3] = 1.0),
        ("has_back_to_back", |w| w.has_back_to_back = 1.0),
        ("bumpiness", |w| w.bumpiness = 1.0),
        ("bumpiness_sq", |w| w.bumpiness_sq = 1.0),
        ("tst_slot", |w| w.tst_slot = 1.0),
        ("c_spin_roof", |w| w.c_spin_roof = 1.0),
        ("t_notch", |w| w.t_notch = 1.0),
        ("t_dagger", |w| w.t_dagger = 1.0),
        ("tsd_stock", |w| w.tsd_stock = 1.0),
        ("tsd_slot_any", |w| w.tsd_slot_any = 1.0),
        ("tetris_tsd_flex", |w| w.tetris_tsd_flex = 1.0),
        ("garbage_hole_cover", |w| w.garbage_hole_cover = 1.0),
        ("pc_chance", |w| w.pc_chance = 1.0),
        ("pending_garbage", |w| w.pending_garbage = 1.0),
    ];
    let sets: Vec<Weights> = items
        .iter()
        .map(|(_, f)| {
            let mut w = base.clone();
            f(&mut w);
            w
        })
        .collect();
    let meta = ["game", "n", "time", "attack", "cleared", "ren", "wells", "pending", "up", "pc", "spin", "tetris", "h", "cells"];
    let extra = ["x_cells", "x_garbage", "x_near", "x_air_tsd", "x_overstack", "y_own_holes", "y_own_cov", "y_garb_holes", "y_cheese", "y_well0", "y_well1", "y_well2", "y_well34", "y_ready4", "y_deep", "y_second", "y_ready_rows", "y_min_h", "y_center_h", "y_col_trans", "y_first_cover", "q_T", "q_I", "h_T", "h_I", "h_O", "h_S", "h_Z", "h_L", "h_J", "known"];
    let names: Vec<&str> = meta.into_iter().chain(items.iter().map(|x| x.0)).chain(extra).collect();
    println!("{}", names.join(" "));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&arg[3]).unwrap());
    let mut b2b: HashMap<String, bool> = HashMap::new();
    let mut ids: HashMap<String, f32> = HashMap::new();
    let mut rows = 0u64;
    for (fi, path) in arg[1].split('+').enumerate() {
        for l in std::fs::read_to_string(path).unwrap().lines().filter(|l| l.starts_with('#')) {
            let mut it = l[1..].split(' ');
            let (Some(seed), Some(side)) = (it.next(), it.next()) else { continue };
            if side != arg[2] {
                continue;
            }
            let key = format!("{fi} {seed}");
            let (Some(cleared), Some(time), Some(attack)) = (num(l, " 消"), num(l, "時刻"), num(l, "攻撃計")) else { continue };
            let spin = field(l, "種").unwrap_or("None");
            let b = b2b.entry(key.clone()).or_insert(false);
            if cleared > 0.0 {
                *b = cleared >= 4.0 || spin != "None";
            }
            let text = field(l, "盤面").unwrap_or("");
            let lines: Vec<&str> = text.split('/').filter(|r| r.len() == 10).collect();
            let board = Board::from_rows(&lines);
            let pending = after(l, "予告").unwrap_or(0.0);
            let (hold, queue): (Option<Piece>, Vec<Piece>) = match field(l, " 列") {
                Some(q) => (q.chars().next().and_then(Piece::from_char), q.chars().skip(1).filter_map(Piece::from_char).collect()),
                None => (None, vec![]),
            };
            let count = |p: Piece| queue.iter().filter(|&&q| q == p).count() as f32;
            let t_known = (hold == Some(Piece::T)) as usize + count(Piece::T) as usize;
            let ctx = EvalContext {
                t_available: t_known.clamp(1, 2),
                garbage: Garbage { extra_height: pending as u32, pending: pending as u32 },
                no_c4w: true,
                ..Default::default()
            };
            let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
            let next = ids.len() as f32;
            let id = *ids.entry(key).or_insert_with(|| {
                println!("# {next} {path} {seed}");
                next
            });
            let mut r: Vec<f32> = vec![
                id,
                num(l, "手").unwrap_or(0.0),
                time,
                attack,
                cleared,
                num(l, " REN").unwrap_or(0.0),
                num(l, "中あけ").unwrap_or(0.0),
                pending,
                num(l, "せり上がり").unwrap_or(0.0),
                num(l, "パフェ").unwrap_or(0.0),
                match spin {
                    "Full" => 2.0,
                    "Mini" => 1.0,
                    _ => 0.0,
                },
                (cleared >= 4.0) as u32 as f32,
                board.max_height() as f32,
                cells as f32,
            ];
            for w in &sets {
                r.push(evaluate(w, &rules, &board, *b, &ctx));
            }
            r.extend([
                cells as f32 / 10.0,
                shape::garbage_rows(&board) as f32,
                shape::near_notches(&board) as f32,
                shape::has_air_tsd(&board) as f32,
                shape::garbage_hole_overstack(&board) as f32,
            ]);
            r.extend(split(&board));
            r.extend([
                count(Piece::T),
                count(Piece::I),
            ]);
            for p in [Piece::T, Piece::I, Piece::O, Piece::S, Piece::Z, Piece::L, Piece::J] {
                r.push((hold == Some(p)) as u32 as f32);
            }
            r.push(!queue.is_empty() as u32 as f32);
            for v in r {
                out.write_all(&v.to_le_bytes()).unwrap();
            }
            rows += 1;
        }
    }
    println!("# 行数 {rows} 列数 {}", names.len());
}
