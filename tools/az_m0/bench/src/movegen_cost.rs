//! M0: 自己対戦の CPU 側の費用。1回の展開で要る「手の生成 + 置く + 消す」を、ランダムに積んだ盤面で測る。
//! (HOLD があるので、1局面につき2種類のミノで手を作る)

use std::time::Instant;

use tetrisai_core::board::Board;
use tetrisai_core::movegen::{generate_into, Spawn};
use tetrisai_core::piece::Piece;

fn main() {
	let mut s: u64 = 0x2545_F491_4F6C_DD1D;
	let mut rnd = move || {
		s ^= s << 13;
		s ^= s >> 7;
		s ^= s << 17;
		s
	};
	let mut out = Vec::new();
	let (mut calls, mut moves) = (0u64, 0u64);
	let mut board = Board::new();
	let start = Instant::now();
	while start.elapsed().as_secs_f64() < 3.0 {
		let a = Piece::ALL[(rnd() % 7) as usize];
		let b = Piece::ALL[(rnd() % 7) as usize];
		generate_into(&board, b, Spawn::default(), &mut out);
		moves += out.len() as u64;
		generate_into(&board, a, Spawn::default(), &mut out);
		moves += out.len() as u64;
		calls += 1;
		// 高くなりすぎたら空にする(だいたい中盤の高さで測る)
		if out.is_empty() || board.max_height() > 14 {
			board = Board::new();
			continue;
		}
		let m = out[(rnd() as usize) % out.len()];
		board.place(&m.placement.location);
		board.clear_full_lines();
	}
	let sec = start.elapsed().as_secs_f64();
	println!(
		"1スレッド: 1局面(2種のミノ)あたり {:.1}µs・合法手 平均 {:.1} 個・毎秒 {:.0} 局面",
		sec / calls as f64 * 1e6,
		moves as f64 / calls as f64,
		calls as f64 / sec
	);
}
