//! M0: Rust から ONNX Runtime(CUDA / TensorRT)で試しのネットワークを動かし、推論の速さを測る。
//!
//! 使い方: az_m0_bench <onnxruntime.dll> <model.onnx> [cuda|trt|trt16|cpu] [スレッド数]
//! 前提: CUDA・cuDNN の DLL が PATH にあること(run_bench.sh を参照)。

use std::time::{Duration, Instant};

use ort::ep;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

const H: usize = 24;
const W: usize = 10;
const VEC: usize = 96;
/// 1局面の合法手の数(HOLD 込みでおよそこのくらい)
const MOVES: usize = 64;
const KINDS: i64 = 64;

/// 決まった乱数(測定ごとに同じ入力にする)
struct Rng(u64);
impl Rng {
	fn next(&mut self) -> u64 {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		self.0
	}
	fn f(&mut self) -> f32 {
		(self.next() % 1000) as f32 / 1000.0
	}
}

fn make_session(env: &ort::environment::Environment, dll_model: &str, mode: &str, cache: &str) -> ort::Result<Session> {
	let b = Session::builder(env)?.with_optimization_level(GraphOptimizationLevel::Level3)?;
	let mut b = match mode {
		"cpu" => b.with_intra_threads(4)?,
		"cuda" => b.with_execution_providers([ep::CUDA::default().with_tf32(true).build().error_on_failure()])?,
		"trt" | "trt16" => b.with_execution_providers([
			ep::TensorRT::default()
				.with_fp16(mode == "trt16")
				.with_engine_cache(true)
				.with_engine_cache_path(cache)
				// 形が変わる入力の範囲(局面の数 1〜2048、手の数 64)
				.with_profile_min_shapes("board:1x4x24x10,vec:1x96,cells:1x64x4,kinds:1x64")
				.with_profile_opt_shapes("board:256x4x24x10,vec:256x96,cells:256x64x4,kinds:256x64")
				.with_profile_max_shapes("board:2048x4x24x10,vec:2048x96,cells:2048x64x4,kinds:2048x64")
				.build()
				.error_on_failure(),
		])?,
		_ => panic!("不明な方式 {mode}"),
	};
	b.commit_from_file(dll_model)
}

struct Inputs {
	board: Vec<f32>,
	vec: Vec<f32>,
	cells: Vec<i64>,
	kinds: Vec<i64>,
}

fn make_inputs(batch: usize, rng: &mut Rng) -> Inputs {
	Inputs {
		board: (0..batch * 4 * H * W).map(|_| if rng.f() < 0.4 { 1.0 } else { 0.0 }).collect(),
		vec: (0..batch * VEC).map(|_| rng.f()).collect(),
		cells: (0..batch * MOVES * 4).map(|_| (rng.next() % (H * W) as u64) as i64).collect(),
		kinds: (0..batch * MOVES).map(|_| (rng.next() % KINDS as u64) as i64).collect(),
	}
}

/// 1回の推論(入力のテンソル作りと出力の読み出しも含める。探索の中で実際にかかる時間)
fn infer(s: &mut Session, batch: usize, x: &Inputs) -> ort::Result<f32> {
	let board = Tensor::from_array(([batch, 4, H, W], x.board.clone()))?;
	let vec = Tensor::from_array(([batch, VEC], x.vec.clone()))?;
	let cells = Tensor::from_array(([batch, MOVES, 4], x.cells.clone()))?;
	let kinds = Tensor::from_array(([batch, MOVES], x.kinds.clone()))?;
	let out = s.run(ort::inputs!["board" => board, "vec" => vec, "cells" => cells, "kinds" => kinds])?;
	let (_, v) = out["value"].try_extract_tensor::<f32>()?;
	let (_, p) = out["policy"].try_extract_tensor::<f32>()?;
	Ok(v[0] + p[0])
}

fn pct(sorted: &[Duration], q: f64) -> f64 {
	sorted[((sorted.len() - 1) as f64 * q) as usize].as_secs_f64() * 1e3
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let args: Vec<String> = std::env::args().collect();
	let dll = &args[1];
	let model = &args[2];
	let mode = args.get(3).map(String::as_str).unwrap_or("cuda");
	let threads: usize = args.get(4).map(|s| s.parse().unwrap()).unwrap_or(1);
	let cache = std::env::temp_dir().join("az_m0_trt_cache");
	std::fs::create_dir_all(&cache).ok();
	let cache = cache.to_string_lossy().to_string();

	let env = ort::init_from(dll)?.build()?;

	println!("model={model} mode={mode} threads={threads}");
	let t = Instant::now();
	let mut sessions: Vec<Session> = (0..threads).map(|_| make_session(&env, model, mode, &cache)).collect::<ort::Result<_>>()?;
	println!("  準備 {:.1}s", t.elapsed().as_secs_f64());

	println!("  {:>6} {:>9} {:>9} {:>9} {:>12}", "局面数", "平均ms", "p50ms", "p99ms", "局面/秒");
	let batches: &[usize] = if threads == 1 { &[1, 8, 32, 64, 128, 256, 512, 1024, 2048] } else { &[32, 64, 128, 256, 512] };
	for &batch in batches {
		// スレッドごとに同じ大きさでまとめて推論し、全体で何局面/秒になるかを見る
		let results: Vec<(Vec<Duration>, usize)> = std::thread::scope(|sc| {
			let hs: Vec<_> = sessions
				.iter_mut()
				.enumerate()
				.map(|(i, s)| {
					sc.spawn(move || {
						let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1));
						let x = make_inputs(batch, &mut rng);
						for _ in 0..10 {
							infer(s, batch, &x).unwrap();
						}
						let mut lat = Vec::new();
						let start = Instant::now();
						while start.elapsed() < Duration::from_secs(2) || lat.len() < 20 {
							let t = Instant::now();
							std::hint::black_box(infer(s, batch, &x).unwrap());
							lat.push(t.elapsed());
						}
						(lat, batch)
					})
				})
				.collect();
			hs.into_iter().map(|h| h.join().unwrap()).collect()
		});
		let mut all: Vec<Duration> = results.iter().flat_map(|r| r.0.iter().copied()).collect();
		all.sort();
		let mean = all.iter().map(|d| d.as_secs_f64()).sum::<f64>() / all.len() as f64 * 1e3;
		// 全体の速さ = 各スレッドの(回数×局面数)/経過時間 の合計
		let rate: f64 = results
			.iter()
			.map(|(lat, b)| (lat.len() * b) as f64 / lat.iter().map(|d| d.as_secs_f64()).sum::<f64>())
			.sum();
		println!("  {:>6} {:>9.3} {:>9.3} {:>9.3} {:>12.0}", batch, mean, pct(&all, 0.5), pct(&all, 0.99), rate);
	}
	Ok(())
}
