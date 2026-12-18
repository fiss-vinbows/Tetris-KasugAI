//! AlphaZero 型の思考(docs/ALPHAZERO_DESIGN.md)。
//!
//! 今あるのは、局面をネットワークの入力に直す所(5.1・5.2)と、学習の記録(1局面 = 決まった長さのバイト列)。
//! 入力の形は tools/az/net.py と合わせる。変えたら `FORMAT_VERSION` を上げる。

pub mod infer;

use tetrisai_core::{generate_into, Board, Move, Piece, Placement, Rules, Spin};
use tetrisai_engine::{IncomingGarbage, Leaf, Opening, Root, SearchResult, Strategy};

/// 記録の形の版。tools/az/data.py の `FORMAT_VERSION` と同じにする
pub const FORMAT_VERSION: u32 = 1;
/// 盤面の高さ(可視20行 + 上のはみ出し4行)
pub const H: usize = 24;
pub const W: usize = 10;
/// 盤面の面の数(自分の埋まり・自分の穴・予告・相手の埋まり)
pub const PLANES: usize = 4;
/// 盤面以外の入力の数
pub const VEC: usize = 96;
/// 1局面で扱う手の数の上限(HOLD を含めて2種のミノの合法手。平均 約52個)
pub const MAX_MOVES: usize = 192;
/// 手の種類の数(ミノ7 × Tスピンの種類3 × HOLD を使うか2 = 42。余裕を見て 64)
pub const KINDS: usize = 64;

/// ネットワークに渡す1局面分の入力。
#[derive(Clone)]
pub struct Features {
    /// (PLANES, H, W) の 0/1
    pub board: Vec<u8>,
    /// (VEC,)
    pub vec: Vec<f32>,
    /// 手(`moves[i]` が i 番目の手)
    pub moves: Vec<Move>,
    /// (手の数, 4) 置く4マスの番地 y*W+x(盤面より上は H*W-1 に寄せる)
    pub cells: Vec<u8>,
    /// (手の数,) 手の種類
    pub kinds: Vec<u8>,
}

fn piece_index(p: Piece) -> usize {
    Piece::ALL.iter().position(|&q| q == p).unwrap()
}

fn spin_index(s: Spin) -> usize {
    match s {
        Spin::None => 0,
        Spin::Mini => 1,
        Spin::Full => 2,
    }
}

/// 手の種類の番号(ミノ・Tスピンの種類・HOLD を使うか)
pub fn move_kind(placement: &Placement, current: Option<Piece>) -> u8 {
    let held = current != Some(placement.location.piece);
    ((piece_index(placement.location.piece) * 3 + spin_index(placement.spin)) * 2 + held as usize) as u8
}

fn cell_index(x: i8, y: i8) -> u8 {
    if x < 0 || x >= W as i8 || y < 0 {
        return 0;
    }
    (y.min(H as i8 - 1) as usize * W + x as usize) as u8
}

fn occupied(board: &Board, x: usize, y: usize) -> bool {
    board.cols[x] >> y & 1 == 1
}

/// この局面で指せる手(HOLD を含めた2種のミノ)。探索の1手目の候補を先に、残りを後に並べる(重なりは除く)。
pub fn legal_moves(root: &Root, result: Option<&SearchResult>, rules: &Rules) -> Vec<Move> {
    let mut out: Vec<Move> = result.map(|r| r.candidates.iter().map(|c| c.mv).collect()).unwrap_or_default();
    let mut pieces = Vec::new();
    if let Some(&p) = root.queue.first() {
        pieces.push(p);
    }
    match root.hold {
        Some(h) => pieces.push(h),
        None => pieces.extend(root.queue.get(1).copied()),
    }
    pieces.dedup();
    let mut buf = Vec::new();
    for p in pieces {
        generate_into(&root.state.board, p, rules.spawn(), &mut buf);
        for m in &buf {
            if !out.iter().any(|o| o.placement == m.placement) {
                out.push(*m);
            }
        }
    }
    out.truncate(MAX_MOVES);
    out
}

/// 探索の葉(読み終えた局面)を、価値の頭に渡す局面に直す(手は要らない)。
/// 分からない所は近似する: 進んだ手数は `leaf.next`、せり上がった分は盤面に足さず予告の先頭(猶予0)に入れる、
/// ゲージは 0、相手への予告に届く攻撃を足す、袋の残りは根のまま。
pub fn leaf_root(root: &Root, leaf: &Leaf) -> Root {
    let steps = leaf.next as u32;
    let mut incoming = Vec::new();
    if leaf.risen > 0 {
        incoming.push(IncomingGarbage { lines: leaf.risen, delay: 0 });
    }
    let mut skip = leaf.consumed;
    for g in &root.incoming {
        let left = g.lines.saturating_sub(skip);
        skip = skip.saturating_sub(g.lines);
        if left > 0 {
            incoming.push(IncomingGarbage { lines: left, delay: g.delay.saturating_sub(steps) });
        }
    }
    Root {
        state: leaf.state,
        hold: leaf.hold,
        queue: root.queue.get(leaf.next..).map(<[Piece]>::to_vec).unwrap_or_default(),
        incoming,
        bag: root.bag.clone(),
        gauge: 0,
        opponent: root.opponent.map(|mut o| {
            o.incoming += leaf.outgoing;
            o
        }),
        opening: root.opening.clone(),
        strategy: root.strategy,
        opening_well: root.opening_well,
        no_c4w: root.no_c4w,
        c4w_open: root.c4w_open,
        root_prior: Vec::new(),
    }
}

/// 局面と手を入力に直す。
pub fn encode(root: &Root, moves: Vec<Move>) -> Features {
    let mut board = vec![0u8; PLANES * H * W];
    let own = &root.state.board;
    for x in 0..W {
        let top = (64 - own.cols[x].leading_zeros()) as usize;
        for y in 0..H {
            let i = y * W + x;
            if occupied(own, x, y) {
                board[i] = 1;
            } else if y < top {
                board[H * W + i] = 1; // 穴(上が埋まっている空きマス)
            }
        }
    }
    let incoming: u32 = root.incoming.iter().map(|g| g.lines).sum();
    for y in 0..(incoming as usize).min(H) {
        for x in 0..W {
            board[2 * H * W + y * W + x] = 1; // せり上がりうる行
        }
    }
    if let Some(o) = &root.opponent {
        for x in 0..W {
            for y in 0..H {
                if occupied(&o.board, x, y) {
                    board[3 * H * W + y * W + x] = 1;
                }
            }
        }
    }

    let mut v = vec![0f32; VEC];
    if let Some(&p) = root.queue.first() {
        v[piece_index(p)] = 1.0;
    }
    v[7 + root.hold.map_or(7, piece_index)] = 1.0;
    for (k, &p) in root.queue.iter().skip(1).take(5).enumerate() {
        v[15 + k * 7 + piece_index(p)] = 1.0;
    }
    for &p in &root.bag {
        v[50 + piece_index(p)] = 1.0;
    }
    v[57] = root.state.back_to_back as u8 as f32;
    v[58] = root.state.consecutive_clears as f32 / 10.0;
    v[59] = root.gauge as f32 / 10.0;
    v[60] = incoming as f32 / 10.0;
    for (k, g) in root.incoming.iter().take(4).enumerate() {
        v[61 + k * 2] = g.lines as f32 / 10.0;
        v[62 + k * 2] = g.delay as f32 / 10.0;
    }
    if let Some(o) = &root.opponent {
        v[69] = 1.0;
        v[70] = o.incoming as f32 / 10.0;
        v[71] = o.gauge as f32 / 10.0;
        v[72] = o.back_to_back as u8 as f32;
        v[73] = o.board.max_height() as f32 / 20.0;
    }
    v[74 + match root.strategy {
        Strategy::Normal => 0,
        Strategy::C4WRival => 1,
        Strategy::Rush => 2,
        Strategy::Counter => 3,
    }] = 1.0;
    v[78] = !matches!(root.opening, Opening::None) as u8 as f32;
    v[79] = matches!(root.opening, Opening::Template(_)) as u8 as f32;
    v[80] = root.opening_well as u8 as f32;
    v[81] = root.no_c4w as u8 as f32;
    v[82] = own.max_height() as f32 / 20.0;

    let current = root.queue.first().copied();
    let mut cells = Vec::with_capacity(moves.len() * 4);
    let mut kinds = Vec::with_capacity(moves.len());
    for m in &moves {
        for (x, y) in m.placement.location.cells() {
            cells.push(cell_index(x, y));
        }
        kinds.push(move_kind(&m.placement, current));
    }
    Features { board, vec: v, moves, cells, kinds }
}

/// 学習の記録の1局面(決まった長さ `RECORD_BYTES`)。
/// 並び: board u8[PLANES*H*W] / vec f32[VEC] / 手の数 u16 / cells u8[MAX_MOVES*4] / kinds u8[MAX_MOVES]
///       / 探索の点 f32[MAX_MOVES](候補でない手は -inf) / 選んだ手 u16
///       / 先 30手の攻撃 f32 / 先 30手の受けたおじゃま f32 / 30手以内に負けたか f32 / 局の結果 f32(勝ち1・引き分け0.5・負け0)
///       / 手番 u16(何手目か)
pub const RECORD_BYTES: usize = PLANES * H * W + VEC * 4 + 2 + MAX_MOVES * 4 + MAX_MOVES + MAX_MOVES * 4 + 2 + 4 * 4 + 2;

/// 局が終わるまで値の決まらない所を除いた記録
pub struct Pending {
    pub features: Features,
    /// 手ごとの探索の点(候補でない手は -inf)
    pub scores: Vec<f32>,
    pub chosen: u16,
    pub ply: u16,
}

impl Pending {
    /// 探索の結果から作る。候補が無ければ None
    pub fn from_search(root: &Root, result: &SearchResult, rules: &Rules, ply: u16) -> Option<Pending> {
        let best = result.candidates.first()?.mv.placement;
        let moves = legal_moves(root, Some(result), rules);
        let scores = moves
            .iter()
            .map(|m| result.candidates.iter().find(|c| c.mv.placement == m.placement).map_or(f32::NEG_INFINITY, |c| c.score))
            .collect();
        let chosen = moves.iter().position(|m| m.placement == best)? as u16;
        Some(Pending { features: encode(root, moves), scores, chosen, ply })
    }

    /// 局の結果を足してバイト列にする
    pub fn write(&self, attack: f32, received: f32, topout: f32, result: f32, out: &mut Vec<u8>) {
        let start = out.len();
        let f = &self.features;
        out.extend_from_slice(&f.board);
        for x in &f.vec {
            out.extend_from_slice(&x.to_le_bytes());
        }
        let n = f.moves.len();
        out.extend_from_slice(&(n as u16).to_le_bytes());
        let mut cells = vec![0u8; MAX_MOVES * 4];
        cells[..n * 4].copy_from_slice(&f.cells);
        out.extend_from_slice(&cells);
        let mut kinds = vec![0u8; MAX_MOVES];
        kinds[..n].copy_from_slice(&f.kinds);
        out.extend_from_slice(&kinds);
        for i in 0..MAX_MOVES {
            let s = self.scores.get(i).copied().unwrap_or(f32::NEG_INFINITY);
            out.extend_from_slice(&s.to_le_bytes());
        }
        out.extend_from_slice(&self.chosen.to_le_bytes());
        for x in [attack, received, topout, result] {
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.extend_from_slice(&self.ply.to_le_bytes());
        debug_assert_eq!(out.len() - start, RECORD_BYTES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetrisai_engine::{search, SearchOptions, Weights};

    #[test]
    fn record_has_fixed_length_and_best_move_first() {
        let rules = Rules::ppt2();
        let root = Root { queue: vec![Piece::T, Piece::I, Piece::O, Piece::L, Piece::J, Piece::S], ..Default::default() };
        let r = search(&root, &SearchOptions { width: 16, max_depth: 6, speculate: false }, &Weights::default(), &rules, &|| false).unwrap();
        let p = Pending::from_search(&root, &r, &rules, 0).unwrap();
        assert_eq!(p.chosen, 0);
        // 候補でない合法手も入っている(HOLD を使う I の手など)
        assert!(p.features.moves.len() > r.candidates.len().min(MAX_MOVES) || r.candidates.len() >= MAX_MOVES);
        assert!(p.features.kinds.iter().any(|&k| k % 2 == 1), "HOLD を使う手が無い");
        let mut out = Vec::new();
        p.write(1.0, 2.0, 0.0, 1.0, &mut out);
        assert_eq!(out.len(), RECORD_BYTES);
    }
}
