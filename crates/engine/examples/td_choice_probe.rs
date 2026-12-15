//! 開幕の1巡目(見えている6個 + 袋の残り1個)を見て TDテンプレを選ぶと、固定の順よりパフェまで届く割合が増えるかを数える(2026-12-15)。
//!
//! 組める(1巡目をソフトドロップなしで置ける)テンプレごとに、2巡目以降をランダムに作って TST→TSD→パフェ の割合を見積もり、
//! 一番高いものを選ぶ。成績は、見積もりに使っていない別のミノ順で数える(どちらもミノ順をすべて知っている前提の上限)。
//!
//! 使い方: cargo run --release -p tetrisai-engine --example td_choice_probe -- [1巡目の数] [見積もりの標本数] [並列の数]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tetrisai_core::{Board, Piece, Rules};
use tetrisai_engine::opening::{priority_templates, td_rate, td_score, td_templates, Template};

struct Rng(u64);
impl Rng {
    fn shuffled(&mut self) -> Vec<Piece> {
        let mut bag = Piece::ALL.to_vec();
        for i in (1..bag.len()).rev() {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            bag.swap(i, (self.0 % (i as u64 + 1)) as usize);
        }
        bag
    }
}

fn main() {
    let arg = |n: usize, d: usize| std::env::args().nth(n).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (firsts, samples, threads) = (arg(1, 100), arg(2, 24), arg(3, 4));
    let rules = Rules::ppt2();
    let templates: Vec<Arc<Template>> = priority_templates().iter().chain(td_templates()).cloned().collect();
    let order = ["くろみつ砲", "はちみつ砲", "迷走砲", "PC-Spin", "ベーカリーTD", "ホットケーキ積み", "皐月積み"];
    let next = AtomicUsize::new(0);
    // (固定の順の成績, 選んだ成績, 固定の名前, 選んだ名前, 見積もりの時間ms)
    let out = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let g = next.fetch_add(1, Ordering::SeqCst);
                if g >= firsts {
                    break;
                }
                let first = Rng(((g as u64) + 77).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1).shuffled();
                let ok: Vec<&Arc<Template>> =
                    templates.iter().filter(|t| t.buildable_hard_drop_known(&first[..6], None, &first[6..], &rules)).collect();
                let started = std::time::Instant::now();
                let est: Vec<[f32; 3]> = ok.iter().map(|t| td_rate(t, &Board::default(), &first[..6], None, &first[6..], &rules, samples as u32, 1)).collect();
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let real: Vec<[f32; 3]> = ok.iter().map(|t| td_rate(t, &Board::default(), &first[..6], None, &first[6..], &rules, 96, 999_983)).collect();
                let fixed = order.iter().find_map(|n| ok.iter().position(|t| t.name == *n));
                let score = td_score;
                let best = (0..ok.len()).max_by(|&a, &b| score(&est[a]).total_cmp(&score(&est[b])));
                let names: Vec<String> = ok.iter().zip(&real).map(|(t, r)| format!("{}={:.0}/{:.0}", t.name, 100.0 * r[1], 100.0 * r[2])).collect();
                let seq: String = first.iter().map(|p| format!("{p:?}")).collect();
                println!("{seq} 固定={} 選択={} {:.0}ms | {}", fixed.map_or("-", |i| &ok[i].name), best.map_or("-", |i| &ok[i].name), ms, names.join(" "));
                out.lock().unwrap().push((fixed.map_or([0.0; 3], |i| real[i]), best.map_or([0.0; 3], |i| real[i]), fixed.map(|i| ok[i].name.clone()), best.map(|i| ok[i].name.clone()), ms));
            });
        }
    });
    let out = out.into_inner().unwrap();
    let n = out.len() as f32;
    for (k, name) in [(1, "TSD まで"), (2, "パフェまで")] {
        let (a, b) = (out.iter().map(|o| o.0[k]).sum::<f32>() / n, out.iter().map(|o| o.1[k]).sum::<f32>() / n);
        println!("# {name}: 固定の順 {:.1}% → ツモで選ぶ {:.1}%", 100.0 * a, 100.0 * b);
    }
    for t in &templates {
        println!("# {}: 固定 {} 選択 {}", t.name, out.iter().filter(|o| o.2.as_ref() == Some(&t.name)).count(), out.iter().filter(|o| o.3.as_ref() == Some(&t.name)).count());
    }
    let mut ms: Vec<f64> = out.iter().map(|o| o.4).collect();
    ms.sort_by(f64::total_cmp);
    println!("# 見積もりの時間: 中央 {:.0}ms 最大 {:.0}ms", ms[ms.len() / 2], ms[ms.len() - 1]);
}
