//! 盤面の形の認識(M5): T溝(空中のものを含む)、中あけの行、中盤のパフェの見込み、TST の溝と C-spin。
//!
//! どれも行ごとの「空きマスの並び」(10ビット)だけで判定するので速い(評価関数の中で毎回呼べる)。

use std::cell::RefCell;
use std::collections::HashMap;

use tetrisai_core::board::WIDTH;
use tetrisai_core::{generate, Board, Piece, PieceLocation, Rotation, Spawn, Spin};

const ROW_FULL: u16 = (1 << WIDTH) - 1;
/// 中あけ4列(左から4〜7列目、x=3〜6)
const CENTER: u16 = 0b0001111000;
/// 中あけの左右(x=0〜2 と x=7〜9)
const SIDES: u16 = ROW_FULL & !CENTER;

/// y 行目の埋まりマス(x ビット目が立っていれば埋まり)。
#[inline]
fn row(board: &Board, y: u32) -> u16 {
    let mut r = 0u16;
    for (x, &c) in board.cols.iter().enumerate() {
        r |= ((c >> y & 1) as u16) << x;
    }
    r
}

/// 中あけの行(左右の3列ずつが埋まり、中央4列がすべて空いている行)のビット列。
#[inline]
fn center_mask(board: &Board) -> u64 {
    let c = &board.cols;
    c[0] & c[1] & c[2] & c[7] & c[8] & c[9] & !(c[3] | c[4] | c[5] | c[6])
}

/// 一番下の中あけの行。
#[inline]
fn lowest_center_row(board: &Board) -> Option<u32> {
    let m = center_mask(board);
    (m != 0).then(|| m.trailing_zeros())
}

/// 空きがちょうど1マス・2マス・3マスの行のビット列(10列の空きを、行ごとに2ビットの桁で同時に足す)。
#[inline]
fn empty_counts(board: &Board) -> (u64, u64, u64) {
    let (mut one, mut two, mut over) = (0u64, 0u64, 0u64);
    for &c in &board.cols {
        let e = !c;
        let carry = one & e;
        one ^= e;
        over |= two & carry;
        two ^= carry;
    }
    (one & !two & !over, two & !one & !over, one & two & !over)
}

/// TSD の溝(南向きの T を入れると2行消える形)の、T の中心 (x, y) の一覧。
///
/// 条件: y 行目の空きがちょうど x−1〜x+1 の3マス、y−1 行目の空きがちょうど x の1マス、
/// T の肩の上 (x−1, y+1) か (x+1, y+1) の少なくとも一方が埋まっている(屋根があるので回転で入れてTスピンになる)。
/// 盤面のどこにあってもよいので、中あけの上に渡したミノの上の溝(空中TSD)も見つかる。
/// 入れ方(屋根の下へ回転で届くか)までは確かめない。
pub fn tsd_slots(board: &Board) -> Vec<(i8, i8)> {
    let (one, _, three) = empty_counts(board);
    let mut slots = Vec::new();
    if three & (one << 1) == 0 {
        return slots;
    }
    let c = &board.cols;
    for x in 1..WIDTH - 1 {
        let mut m = three & ((one & !c[x]) << 1) & !(c[x - 1] | c[x] | c[x + 1]) & ((c[x - 1] | c[x + 1]) >> 1);
        while m != 0 {
            slots.push((x as i8, m.trailing_zeros() as i8));
            m &= m - 1;
        }
    }
    slots.sort_unstable_by_key(|s| s.1);
    slots
}

/// 一番上にある T字のくぼみ(1マスの穴の上に、その両隣も空いた3マスの空きがある形)の、T の中心と、屋根の有無。
///
/// `tsd_slots` と違い、屋根がまだ無い形も見つける。ほかのマスはどちらの行も埋まっていて、穴の列の上が開いていること、
/// 両肩の上が両方ふさがってはいないこと(T が入れない)を条件にする。
fn top_notch(board: &Board) -> Option<(i8, i8, bool)> {
    let (one, _, three) = empty_counts(board);
    if three & (one << 1) == 0 {
        return None;
    }
    let c = &board.cols;
    let mut best: Option<(i8, i8)> = None;
    for x in 1..WIDTH - 1 {
        let open = !0u64 << (64 - c[x].leading_zeros());
        let m = three & ((one & !c[x]) << 1) & !(c[x - 1] | c[x] | c[x + 1]) & !((c[x - 1] & c[x + 1]) >> 1) & open;
        if m != 0 {
            let y = 63 - m.leading_zeros() as i8;
            if best.is_none_or(|b| b.1 < y) {
                best = Some((x as i8, y));
            }
        }
    }
    best.map(|(x, y)| (x, y, board.occupied((x - 1, y + 1)) || board.occupied((x + 1, y + 1))))
}

/// T字のくぼみの数え上げ。(今あるくぼみに屋根がまだ無いか, 続けて TSD を撃てるくぼみの重なりの数(3つまで))。
///
/// 重なりは、上のくぼみに T を入れて2行消した後の盤面で、次のくぼみを探して数える。屋根は後からかけられるものとして数える。
/// 【2026-12-15・ユーザー(画像)】ダブルダガーは、下から `####.#####`・`###...####`・`####.#####`・`###...####` と重ね、
/// 片方の肩に屋根をかけた形。1つ目の TSD の後に屋根が落ちてきて、2つ目の溝の屋根になる
pub fn t_notches(board: &Board) -> (bool, u32) {
    let Some(first) = top_notch(board) else { return (false, 0) };
    let mut b = *board;
    let mut n = 0;
    while let Some((x, y, _)) = top_notch(&b) {
        n += 1;
        b.place(&PieceLocation { piece: Piece::T, rotation: Rotation::South, x, y });
        b.remove_lines(b.full_lines());
        if n == 3 {
            break;
        }
    }
    (!first.2, n)
}

/// おじゃまのほかで、空きが1マスだけの行数。
pub fn ready_rows(board: &Board) -> u32 {
    let one = empty_counts(board).0;
    (one >> one.trailing_ones()).count_ones()
}

/// あと少しで TSD になる溝の数。下の行の空きが1マス(x)だけで、その上の行の x−1〜x+1 が空き、上の行のほかの空きが2マスまでの形。
/// `t_notches` の形(ほかの空きが無い)も数える。穴の列と余分な空きの列の上が開いていて、両肩の上が両方ふさがってはいないことを
/// 条件にする。屋根はまだ無くてもよい。
pub fn near_notches(board: &Board) -> u32 {
    let c = &board.cols;
    // 行ごとの空きの数を、4桁の2進数のビット列で一度に数える
    let (mut s1, mut s2, mut s4, mut s8) = (0u64, 0u64, 0u64, 0u64);
    for &v in c {
        let (e, a, b) = (!v, s1 & !v, s2 & s1 & !v);
        s8 |= s4 & b;
        s1 ^= e;
        s2 ^= a;
        s4 ^= b;
    }
    let one = s1 & !(s2 | s4 | s8);
    let few = !s8 & ((s1 & s2 & !s4) | (s4 & !s2)); // 空きが3〜5マスの行
    let rows = few & (one << 1);
    if rows == 0 {
        return 0;
    }
    let below = |x: usize| (1u64 << (64 - c[x].leading_zeros())) - 1; // その列の一番上のマス以下
    let mut n = 0;
    for x in 1..WIDTH - 1 {
        let m = rows & (!c[x] << 1) & !(c[x - 1] | c[x] | c[x + 1]) & !below(x) & !((c[x - 1] & c[x + 1]) >> 1);
        if m != 0 {
            // T の3マスのほかの空きは、上が開いていること
            let covered = (0..WIDTH).filter(|i| i.abs_diff(x) > 1).fold(0u64, |a, i| a | (!c[i] & below(i)));
            n += (m & !covered).count_ones();
        }
    }
    n
}

/// TST の溝(縦向きの T を入れると3行消える形)の、T の置き場所の一覧。
///
/// 出っ張りが右の T(東向き、中心 (x, y))なら: y−1 行目と y+1 行目の空きがちょうど x の1マス、
/// y 行目の空きがちょうど x と x+1 の2マス。左右反転(西向き、出っ張りが左)も同じ。
/// T の軸の上 (x, y+2) が空いていること(入口)も条件にする。上下の行が x 以外埋まっているので、
/// 斜め4マスがすべて埋まり、回転で入れれば必ず Tスピン(TST)になる。入れ方(回転で届くか)までは確かめない。
/// CC2 譲りの `tslot` は横向きの T しか見ないので、TST の溝は見つけられない。
pub fn tst_slots(board: &Board) -> Vec<PieceLocation> {
    let (one, two, _) = empty_counts(board);
    let mut slots = Vec::new();
    if (one << 1) & (one >> 1) & two == 0 {
        return slots;
    }
    let c = &board.cols;
    for x in 0..WIDTH {
        let o = one & !c[x];
        let m = (o << 1) & (o >> 1) & two & !c[x] & !(c[x] >> 2);
        if m == 0 {
            continue;
        }
        let mut add = |mut m: u64, rotation: Rotation| {
            while m != 0 {
                slots.push(PieceLocation::new(Piece::T, rotation, x as i8, m.trailing_zeros() as i8));
                m &= m - 1;
            }
        };
        if x + 1 < WIDTH {
            add(m & !c[x + 1], Rotation::East);
        }
        if x > 0 {
            add(m & !c[x - 1], Rotation::West);
        }
    }
    slots.sort_unstable_by_key(|s| s.y);
    slots
}

/// C-spin の数: TST の溝に T を入れて3行消した後の盤面に、TSD の溝があるもの(TST → TSD につながる形)。
///
/// 型紙と照らし合わせるのではなく「TST を撃った後に TSD が続くか」で判定するので、左右反転や細かい形の違いも拾える。
pub fn c_spins(board: &Board) -> usize {
    tst_slots(board)
        .iter()
        .filter(|loc| {
            let mut after = *board;
            after.place(loc);
            after.clear_full_lines() == 3 && !tsd_slots(&after).is_empty()
        })
        .count()
}

/// C-spin の骨組み(屋根まで置いてあり、あとは上から埋めるだけで C-spin になる形)。`c_spin_roof` が返す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CSpinRoof {
    /// まだ埋まっていない、埋めるべきマスの数(0 なら C-spin が完成している)
    pub missing: u32,
    /// T を入れるために空けておくマス (x, y)(TSD の底・TST の T の4マス・入口の3マス)
    pub open: [(i8, i8); 8],
}

/// 骨組みの残りのマスを埋めるのに使ってよいミノの数(これより多く要る骨組みは数えない)
const C_SPIN_FILL_PIECES: u32 = 3;

/// 屋根を置いた C-spin の骨組みを探し、残りのマスが一番少ないものを返す。
///
/// 【2026-12-07・ユーザー「TST→TSD の C-Spin まで読めるようにして。屋根の部分だけを作ってしまえばあとは埋めるだけなので
/// それは人間でもできます。屋根を作る読みだけを入れた方がいいかもしれません」】C-spin の完成形(`c_spins`)は
/// 5〜6手先までの探索では組み上がらず、屋根を置くと溝が穴として減点されるので、屋根を置く手が選ばれなかった。
///
/// 形(出っ張りが右、dx=+1 の時。左右反転も見る。y は TST の T の中心の行):
/// - 空けておくマス: TSD の底 (x+1, y−2)・TST の T (x, y−1)(x, y)(x+1, y)(x, y+1)・入口 (x, y+2)(x+1, y+2)(x+2, y+2)
/// - 屋根: (x, y+3) か (x+2, y+3) が埋まっている(TST の後に入口の行が落ちて TSD の溝になった時の T の肩の上)
/// - y−2〜y+2 の5行のそれ以外のマスは、埋まっているか、`C_SPIN_FILL_PIECES` 個までのミノで実際に埋められる
///   (真上から落とす置き方だけで、空けておくマスを使わずに。出っ張りの上のマスのように、上が空いていても埋められない所がある)
///
/// 埋めた後の盤面で、TST と その後の TSD の両方に T を回して入れられることも確かめる。
/// 評価の中で何度も同じ盤面を調べるので、結果をスレッドごとに覚えておく。
pub fn c_spin_roof(board: &Board, spawn: Spawn) -> Option<CSpinRoof> {
    // 屋根の下は必ず被さり(真上が埋まった空きマス)なので、被さりから候補を探す。候補が無ければ覚えずに返す
    // (ほとんどの盤面はここで終わる。全部の盤面を覚えると、評価が約2倍に遅くなった)
    let candidates = c_spin_candidates(board);
    if candidates.is_empty() {
        return None;
    }
    thread_local! {
        static MEMO: RefCell<HashMap<Board, Option<CSpinRoof>>> = RefCell::new(HashMap::new());
    }
    if let Some(r) = MEMO.with(|m| m.borrow().get(board).copied()) {
        return r;
    }
    let r = find_c_spin_roof(board, spawn, &candidates);
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= 1 << 15 {
            m.clear();
        }
        m.insert(*board, r);
    });
    r
}

/// 骨組みの候補 (x, y, dx, 空けておくマス)。屋根 (x, y+3) か (x+2dx, y+3) の下の被さりから作り、空けておくマスが空いているものだけ。
fn c_spin_candidates(board: &Board) -> Vec<(i8, i8, i8, [(i8, i8); 8])> {
    let filled = |x: i8, y: i8| x < 0 || x >= WIDTH as i8 || y < 0 || board.occupied((x, y));
    let mut out = Vec::new();
    for (c, &col) in board.cols.iter().enumerate() {
        // 真上が埋まった空きマス(y+2 の行)
        let mut overhang = !col & (col >> 1);
        while overhang != 0 {
            let entry = overhang.trailing_zeros() as i8;
            overhang &= overhang - 1;
            let y = entry - 2;
            if y < 2 {
                continue;
            }
            let c = c as i8;
            for (x, dx) in [(c, 1i8), (c, -1), (c - 2, 1), (c + 2, -1)] {
                if !(0..WIDTH as i8).contains(&x) || !(0..WIDTH as i8).contains(&(x + 2 * dx)) {
                    continue;
                }
                let open = [
                    (x + dx, y - 2),
                    (x, y - 1),
                    (x, y),
                    (x + dx, y),
                    (x, y + 1),
                    (x, y + 2),
                    (x + dx, y + 2),
                    (x + 2 * dx, y + 2),
                ];
                if open.iter().any(|&(cx, cy)| filled(cx, cy)) || out.iter().any(|o: &(i8, i8, i8, _)| (o.0, o.1, o.2) == (x, y, dx)) {
                    continue;
                }
                out.push((x, y, dx, open));
            }
        }
    }
    out
}

fn find_c_spin_roof(board: &Board, spawn: Spawn, candidates: &[(i8, i8, i8, [(i8, i8); 8])]) -> Option<CSpinRoof> {
    let filled = |x: i8, y: i8| x < 0 || x >= WIDTH as i8 || y < 0 || board.occupied((x, y));
    let mut best: Option<CSpinRoof> = None;
    for &(x, y, dx, open) in candidates {
        // 残りのマス(上に被さっているものがあれば埋められない)
        let mut targets = Vec::new();
        let mut ok = true;
        'rows: for cy in y - 2..=y + 2 {
            for cx in 0..WIDTH as i8 {
                if open.contains(&(cx, cy)) || filled(cx, cy) {
                    continue;
                }
                if board.column_height(cx as usize) as i8 > cy + 1 {
                    ok = false;
                    break 'rows;
                }
                targets.push((cx, cy));
            }
        }
        let missing = targets.len() as u32;
        if !ok || missing > 4 * C_SPIN_FILL_PIECES || best.is_some_and(|b| b.missing <= missing) {
            continue;
        }
        // 入口の3列の、5行より上は使わない(T の通り道)
        let lane = (x.min(x + 2 * dx), x.max(x + 2 * dx));
        let Some(done) = fill_cells(board, &targets, y + 2, lane, C_SPIN_FILL_PIECES) else { continue };
        // 埋めた後に TST → TSD が入るか
        let rotation = if dx == 1 { Rotation::East } else { Rotation::West };
        let tst = PieceLocation::new(Piece::T, rotation, x, y);
        if !spin_reachable(&done, &tst, spawn) {
            continue;
        }
        let mut after = done;
        after.place(&tst);
        if after.clear_full_lines() != 3 {
            continue;
        }
        let tsd = PieceLocation::new(Piece::T, Rotation::South, x + dx, y - 1);
        if !spin_reachable(&after, &tsd, spawn) {
            continue;
        }
        best = Some(CSpinRoof { missing, open });
    }
    best
}

/// targets のマスを、pieces 個までのミノで埋め切った盤面。埋められなければ None。
/// ミノは targets のマスと、top の行より上(lane の列を除く)にだけ置ける。一番下(同じ高さなら左)のマスを覆う置き方から試す。
/// 置き方は手の生成(`generate`)を使わず、そのマスを覆う向き・位置を直接作り、真上から落として止まる所(4マスとも上に
/// 何も無く、それ以上落ちない)だけにする。手の生成を使うと、評価が約2倍に遅くなった。差し込み(横から滑り込ませる置き方)は数えない。
fn fill_cells(board: &Board, targets: &[(i8, i8)], top: i8, lane: (i8, i8), pieces: u32) -> Option<Board> {
    let Some(&first) = targets.iter().min_by_key(|&&(x, y)| (y, x)) else { return Some(*board) };
    if pieces == 0 || targets.len() as u32 > 4 * pieces {
        return None;
    }
    let allowed = |(cx, cy): (i8, i8)| targets.contains(&(cx, cy)) || (cy > top && !(lane.0..=lane.1).contains(&cx));
    for piece in [Piece::I, Piece::O, Piece::T, Piece::L, Piece::J, Piece::S, Piece::Z] {
        for rotation in Rotation::ALL {
            let shape = PieceLocation::new(piece, rotation, 0, 0).cells();
            for &(ax, ay) in &shape {
                let loc = PieceLocation::new(piece, rotation, first.0 - ax, first.1 - ay);
                let cells = loc.cells();
                if !cells.iter().all(|&(cx, cy)| (0..WIDTH as i8).contains(&cx) && cy >= 0 && allowed((cx, cy))) {
                    continue;
                }
                if !board.fits(&loc) || board.drop_distance(&loc) != 0 {
                    continue;
                }
                // 真上から落とせる(4マスとも、上に埋まったマスが無い)
                if !cells.iter().all(|&(cx, cy)| board.column_height(cx as usize) as i8 <= cy) {
                    continue;
                }
                let mut next = *board;
                next.place(&loc);
                let rest: Vec<(i8, i8)> = targets.iter().copied().filter(|c| !cells.contains(c)).collect();
                if let Some(done) = fill_cells(&next, &rest, top, lane, pieces - 1) {
                    return Some(done);
                }
            }
        }
    }
    None
}

/// インペリアルクロス(十字の穴)の数。下から y・y+1・y+2 の3行に、十字の5マス (x,y)・(x-1..=x+1,y+1)・(x,y+2) だけが
/// 空いた穴があり、T を下向きに入れれば2行消える(y 行は x だけ、y+1 行は十字の3マスだけが空いている)もの。
/// 十字の上の行 (x,y+3) が空いていて、上から回して入れられること。
/// 【2026-12-02・ユーザー「インペリアルクロスなどを試すことで新たな発見があるかもしれない」】テトリス堂の図
/// (通常ルート 2巡目→3巡目 > インペリアルクロス)と、11/23 の調べもの(log_slot_probe の十字)と同じ形。
pub fn imperial_crosses(board: &Board) -> usize {
    imperial_cross_slots(board).len()
}

/// インペリアルクロスの十字に入れる T(下向き、中心は十字の横の行)の置き場所の一覧。
pub fn imperial_cross_slots(board: &Board) -> Vec<PieceLocation> {
    let filled = |x: i32, y: i32| x < 0 || x >= 10 || y < 0 || (board.cols[x as usize] >> y) & 1 == 1;
    // y 行が、xs の列だけ空いて、ほかは埋まっている
    let only_empty = |y: i32, xs: &[i32]| (0..10).all(|cx| filled(cx, y) != xs.contains(&cx));
    let top = board.max_height() as i32;
    let mut slots = Vec::new();
    for y in 0..top - 2 {
        for x in 1..9 {
            if only_empty(y, &[x])
                && only_empty(y + 1, &[x - 1, x, x + 1])
                && !filled(x, y + 2)
                && filled(x - 1, y + 2)
                && filled(x + 1, y + 2)
                && !filled(x, y + 3)
            {
                slots.push(PieceLocation::new(Piece::T, Rotation::South, x as i8, y as i8 + 1));
            }
        }
    }
    slots
}

/// 溝に T を回して入れられるか(手の生成で、その置き場所に Tスピンとして届くか)。
/// 評価の中で何度も同じ盤面を調べるので、結果をスレッドごとに覚えておく(多くなったら捨てる)。
fn spin_reachable(board: &Board, loc: &PieceLocation, spawn: Spawn) -> bool {
    thread_local! {
        static MEMO: RefCell<HashMap<(Board, PieceLocation), bool>> = RefCell::new(HashMap::new());
    }
    MEMO.with(|memo| {
        if let Some(&r) = memo.borrow().get(&(*board, *loc)) {
            return r;
        }
        let mut want = loc.cells();
        want.sort_unstable();
        let r = generate(board, Piece::T, spawn).iter().any(|m| {
            let mut cells = m.placement.location.cells();
            cells.sort_unstable();
            cells == want && m.placement.spin == Spin::Full
        });
        let mut memo = memo.borrow_mut();
        if memo.len() >= 1 << 15 {
            memo.clear();
        }
        memo.insert((*board, *loc), r);
        r
    })
}

/// TST の溝と十字の穴のうち、T を回して入れられるものに T を置いた(行は消さない)盤面。溝が無ければ元の盤面。
/// 溝の出っ張りや十字の横は屋根の下の空きなので、そのままだと穴として減点され、溝を作る手が損になる
/// (Rydia で TST の溝は 穴 −2.5・被さり −0.9×段 に対して tst_slot +0.6)。T で埋まる所なので、穴はこの盤面で数える(`slot_relief`)。
/// 【2026-12-03・ユーザー「組みにいく仕組みから」】TST の点を TSD の2倍にしても中盤に TST を組みにいかなかった原因。
pub fn fill_spin_slots(board: &Board, spawn: Spawn) -> Board {
    let mut filled = *board;
    for loc in tst_slots(board).into_iter().chain(imperial_cross_slots(board)) {
        if spin_reachable(board, &loc, spawn) {
            filled.place(&loc);
        }
    }
    filled
}

/// 中あけの行(左右の3列ずつが埋まり、中央4列がすべて空いている行)の数。REN に使える行の目安。
pub fn center_well_rows(board: &Board) -> u32 {
    center_mask(board).count_ones()
}

/// テトリス用の井戸の深さ: ある列だけが空いた行(9マス埋まった行)が、その列の一番上のマスの上から続く行数の、列ごとの最大。
/// 4以上なら I を縦に入れてテトリスを撃てる(相殺外しの判断で、相手がおじゃまを掘って返せるかを見る。2026-12-13)。
pub fn tetris_well_rows(board: &Board) -> u32 {
    let height = board.max_height();
    (0..WIDTH)
        .map(|x| {
            let bottom = 64 - board.cols[x].leading_zeros();
            let well = ROW_FULL & !(1u16 << x);
            (bottom..height).take_while(|&y| row(board, y) == well).count() as u32
        })
        .max()
        .unwrap_or(0)
}

/// 盤面の一番下から続く、9マス埋まった行(おじゃまの形の行)の数。せり上がったおじゃまの段数の目安。
pub fn garbage_rows(board: &Board) -> u32 {
    empty_counts(board).0.trailing_ones()
}

/// 中あけの、一番下の中あけの行から上へ途切れずに続く行の数(壁が埋まりきっていない行で止める)。REN でつながる行の数。
///
/// 【2026-11-14・ユーザー「C4Wを積む際に穴をあけて積み上げたため途中でRENがつながらなくなることがある」】`center_well_rows` は
/// 穴のある壁の行より上の中あけの行も数えるので、穴をふさいで上に積むと点が増え、REN がその行で切れていた。
pub fn center_well_rows_connected(board: &Board) -> u32 {
    let m = center_mask(board);
    if m == 0 { 0 } else { (m >> m.trailing_zeros()).trailing_ones() }
}

/// 中あけの種(タネ)のマス数: 中央4列が空いた一番下の行より下にある、中央4列のマスの数。
///
/// 【2026-11-01・ユーザー】中あけ REN は中央4列の底に3マスの種(種3)を置いてから積む。種があると、中あけに
/// ミノを入れるたびに1行ずつ消えて REN が続く。種が無い(種0)と最初の1手で消えず、REN が始まらない。
/// 種は1行に収まらなくてもよい(例: L を寝かせて置くと、下の行に2マス・その上に1マス)。
/// 左右がまだ埋まっていなくても数える(対局の始めに、左右へまたがるミノで種を作るため。例: I を横にして
/// 右の列にかけると中央に3マス)。左右が埋まってからでは、中央のマス数の4で割った余りが変わらないので作れない。
pub fn center_well_seed(board: &Board) -> u32 {
    // 中あけがあれば、そのすぐ下だけを見る(下にせり上がったおじゃまを種に数えない。2026-11-05)
    let m = center_mask(board);
    if m != 0 {
        return seed_below(board, m.trailing_zeros()).0;
    }
    // 中央4列がすべて空いた一番下の行より下の、中央4列のマス
    let center = &board.cols[3..=6];
    let below = (1u64 << (!center.iter().fold(0, |a, &c| a | c)).trailing_zeros()) - 1;
    center.iter().map(|&c| (c & below).count_ones()).sum()
}

/// `start` 行のすぐ下の、左右が埋まり中央が埋まりきっていない行(2行まで)の (中央のマス数, 行数)。
fn seed_below(board: &Board, start: u32) -> (u32, u32) {
    let (mut seed, mut rows) = (0, 0);
    let mut y = start;
    while y > 0 && rows < 2 {
        y -= 1;
        let r = row(board, y);
        let center = r & CENTER;
        if r & SIDES != SIDES || center == CENTER || center == 0 {
            break;
        }
        seed += center.count_ones();
        rows += 1;
    }
    (seed, rows)
}

/// 中あけ REN で続けて消せる行数の見込み。
///
/// 【2026-11-01・ユーザー】中あけ専用の作戦にせず、状況を見て中あけ REN が最善かを判断する。そのために、
/// 中あけに貯めた REN の火力を、TSD やテトリスと同じ物差し(攻撃の行数)で評価する(eval の `ren_potential`)。
///
/// 中央4列にマスがある一番下の行から上へ、左右6列が埋まった行を数える。下の2行までは種(中央の残りのマス、
/// 合わせて6マスまで)があってよく、その上は中央4列がすべて空いた行だけを数える(テトリスの井戸のような、
/// 中央が埋まりかけた行は中あけではない)。中央4列がすべて空いた行が無ければ 0。
///
/// 左右が埋まった中あけでは、中央のマス数を4で割った余りが変わらない(ミノは4マス入り、消える行も中央の
/// 4マスを消す)。余り3(種3)なら、ミノを入れるたびに1行ずつ消えて全部の行で REN が続く。ほかの余りでは
/// 途中で REN が切れやすいので、余り1・2は4分の3、余り0(種0)は半分に見積もる(大まかな目安)。
pub fn ren_rows(board: &Board) -> u32 {
    // 【2026-11-05・ユーザー「せり上がると C4W を消化せず通常形に戻す」】中央に穴のあるおじゃまがせり上がると、それを種と数えて
    // 3行目で打ち切り、行数が0になっていた。中央4列がすべて空いた一番下の行から数え、種はそのすぐ下の2行までを見る
    let m = center_mask(board);
    if m == 0 {
        return 0;
    }
    let start = m.trailing_zeros();
    let empty_rows = (m >> start).trailing_ones();
    let (seed, seed_rows) = seed_below(board, start);
    let rows = seed_rows + empty_rows;
    match seed % 4 {
        3 => rows,
        0 => rows / 2,
        _ => rows * 3 / 4,
    }
}

/// 中あけの種の下で、REN を続けて掘れる行の数(情報パネルの REN の予測に足す)。
///
/// 【2026-11-15・ユーザー「情報パネルのC4WのREN予測については掘りRENの領域も予測RENに含めてください」】種の行の下を上から見て、
/// 空きマスが中央4列だけにある行(中あけの上からミノが届く)を数える。空きマスが左右の壁の列にある行(壁にふさがれて届かない)か、
/// 埋まりきった行で止める。中あけの行が無ければ 0。
pub fn c4w_dig_rows(board: &Board) -> u32 {
    let Some(start) = lowest_center_row(board) else { return 0 };
    let (_, seed_rows) = seed_below(board, start);
    (0..start - seed_rows)
        .rev()
        .map(|y| !row(board, y) & ROW_FULL)
        .take_while(|&empty| empty != 0 && empty & !CENTER == 0)
        .count() as u32
}

/// 中あけの一番下の行より上で、左右の壁(0〜2・7〜9列)の、上にマスがある空きマスの数。
///
/// 【2026-11-15・ユーザー「C4Wを積み込む際に穴をあけて積み込むのはやめてください」】壁に欠けがあると、その行で REN が切れる
/// (`center_well_rows_connected` はその行より上を数えない)。穴の減点(`holes`)だけでは、欠けた壁の上に積むのを止められなかった
/// (debug_log_20261115_171324 の1P 局3 の91手目: 中あけの途中に `#......###`)。
pub fn c4w_wall_holes(board: &Board) -> u32 {
    let height = board.max_height();
    let Some(start) = (0..height).find(|&y| row(board, y) == SIDES) else { return 0 };
    [0usize, 1, 2, 7, 8, 9]
        .iter()
        .map(|&x| (start..board.column_height(x)).filter(|&y| row(board, y) & (1 << x) == 0).count() as u32)
        .sum()
}

/// おじゃま(`garbage_rows`)より上の、左右の壁の列(0〜2・7〜9列)の、上にマスがある空きマスの数。
///
/// 【2026-12-20・ユーザー「右端に穴が空いたC4Wを組むのはやめてください。繋がらなくなります」】`c4w_wall_holes` は中あけの行が
/// できてから数えるので、片側だけ積んでいる間に作った穴を見ていなかった。
pub fn side_holes(board: &Board) -> u32 {
    let base = garbage_rows(board);
    [0usize, 1, 2, 7, 8, 9]
        .iter()
        .map(|&x| {
            let h = board.column_height(x);
            h.saturating_sub(base) - (board.cols[x] >> base).count_ones()
        })
        .sum()
}

/// 左右どちらかの3列(0〜2列・7〜9列)を、ほかの7列より高く積んだ段数(左右の大きい方)。3列の一番低い列と、ほかの7列の
/// 一番高い列の差。
///
/// 【2026-11-15・ユーザー「CC2相手に開幕C4W以外において勝率を上げる学習をしたい。比較的うまくいった変化は左右どちらかを3列高く積んで
/// 自分と相手の盤面に応じてC4Wに移行するか通常の火力構築かを選べるのが勝ちパターンな気がします」】片側の3列が高ければ、もう片側の
/// 3列を積めば C4W に移れ、残りの7列ではふつうに TSD やテトリスを組める。
pub fn side_lead(board: &Board) -> u32 {
    let h: Vec<u32> = (0..WIDTH).map(|x| board.column_height(x)).collect();
    let left = h[0..3].iter().min().unwrap().saturating_sub(*h[3..].iter().max().unwrap());
    let right = h[7..].iter().min().unwrap().saturating_sub(*h[..7].iter().max().unwrap());
    left.max(right)
}

/// 中あけの下のおじゃまの穴の列を、同じ側のほかの列と中あけの行より高く積んだ段数。
///
/// 【2026-11-08・ユーザー「C4W を積み込んでいる時におじゃまがせり上がったら、穴がある列を高く積まないで。運が良ければ
/// せり上がった部分から REN がつながる」】REN で中あけの行を消し切ると、それより上に積んだブロックが落ちてきて穴をふさぐ。
/// 中あけの行より下で一番上のおじゃま(9マス埋まった行)の穴が左右の列(x=0〜2・7〜9)にある時だけ数える
/// (中央4列の穴は中あけの上から届くので数えない)。中あけの行が無ければ 0。
///
/// 【2026-11-15・ユーザー「C4Wを組む時、せり上がりの穴がある列をなるべく高く組まないように」】一番上のおじゃまの穴が
/// 中央4列にあると 0 を返し、その下のおじゃまの左右の穴(中央の穴の行を消すと次に開ける穴)を見ていなかった。
/// 穴が中央4列にあるおじゃまの行は飛ばし、その下で最初に穴が左右の列にある行の穴を数える。
pub fn garbage_hole_overstack(board: &Board) -> u32 {
    let m = center_mask(board);
    if m == 0 {
        return 0;
    }
    let start = m.trailing_zeros();
    let top = start + (m >> start).trailing_ones();
    // 中あけより下の、空きが左右の列の1マスだけの行のうち一番上
    let c = &board.cols;
    let holes = empty_counts(board).0 & ((1u64 << start) - 1) & !(c[0] & c[1] & c[2] & c[7] & c[8] & c[9]);
    if holes == 0 {
        return 0;
    }
    let y = 63 - holes.leading_zeros();
    let hole = [0, 1, 2, 7, 8, 9].into_iter().find(|&x| c[x] >> y & 1 == 0).unwrap();
    let neighbors: [usize; 2] = match hole {
        0 => [1, 2],
        1 => [0, 2],
        2 => [0, 1],
        7 => [8, 9],
        8 => [7, 9],
        _ => [7, 8],
    };
    let base = neighbors.iter().map(|&x| board.column_height(x)).max().unwrap().max(top);
    board.column_height(hole).saturating_sub(base)
}

/// `garbage_rows` のうち、上から掘って REN にできない行の数。一番上のおじゃまの行から下へ、穴が中央4列(3〜6列)にあり、
/// 一番上の行の穴の上が空いている間は、中あけから掘り進められる行(掘り REN)として数えない。
///
/// 【2026-11-23・ユーザー「C4Wを目指していて危険と判断したときに中断して通常形に戻すのは良いです。ただ、十分に余裕があるのに
/// 限界まで積み込まない傾向が見られた」】実機(debug_log_20261123_172050、7局)で C4W を撃った19回中15回が「おじゃま + 予告が
/// 7段以上」で評価が切れていた。撃つ時のおじゃまの穴はすべて中央4列で、中あけの下で掘り REN になる行だった。
pub fn garbage_rows_walled(board: &Board) -> u32 {
    let rows = garbage_rows(board);
    if rows == 0 {
        return 0;
    }
    let hole = |y: u32| (!row(board, y) & ROW_FULL).trailing_zeros() as usize;
    let top = rows - 1;
    // 一番上の行の穴の上にブロックがあれば、上から届かない
    if board.cols[hole(top)] >> (top + 1) != 0 {
        return rows;
    }
    let diggable = (0..rows).rev().take_while(|&y| (3..=6).contains(&hole(y))).count() as u32;
    rows - diggable
}

/// 中あけ(`###....###` の行)がある時に、一番近いおじゃまの穴(盤面の一番下から続く9マスの行のうち、一番上の行の穴)が
/// 左右の壁の列(0〜2・7〜9)にあれば、その列で、その行より上にあるブロックの数。中あけ・おじゃまが無いか、穴が中央4列
/// (中あけの上から掘れる)なら 0。
///
/// 【2026-11-22・ユーザー「せり上がりの穴のうち最も近いところの段の列を高く積んでいつまでも掘ることができないでいる状態が
/// かなり散見されました」】実機(PT-EngineDock、b2b、24局)で、一番上のおじゃまの穴が10手以上ふさがったままの15回のうち9回は、
/// 穴が左右の壁の列にあるのに C4W の壁(`###....###`)を積んで埋めていた。`garbage_hole_overstack` は穴の列が同じ側の
/// ほかの列より高い時だけ数えるので、壁の3列を同じ高さに積むと 0 だった。
/// 中あけが無い時は数えない: どの盤面でも数えると、TSD を撃った後の形を嫌って TSD の溝を T の縦置きで掘ってしまった
/// (search.rs のテスト「b2bの重みはb2bが切れていてもtsdの溝を掘りrenで崩さない」が幅64で落ちた)。
pub fn garbage_hole_cover(board: &Board) -> u32 {
    let rows = garbage_rows(board);
    if rows == 0 || center_well_rows(board) == 0 {
        return 0;
    }
    let y = rows - 1;
    let x = (!row(board, y) & ROW_FULL).trailing_zeros() as usize;
    if (3..=6).contains(&x) {
        return 0;
    }
    (y + 1..board.column_height(x)).filter(|&yy| board.cols[x] >> yy & 1 == 1).count() as u32
}

/// 中あけの左右の高さの差(左3列の一番高いところと、右3列の一番高いところの差)。
pub fn center_well_side_diff(board: &Board) -> u32 {
    let left = (0..3).map(|x| board.column_height(x)).max().unwrap();
    let right = (7..WIDTH).map(|x| board.column_height(x)).max().unwrap();
    left.abs_diff(right)
}

/// C4W の中の TSD ドネイト: 真ん中2列(x=4・5)を軸にする TSD の溝があり、T で2行消した後も中あけが残り、種が3マスになる形。
/// あれば、TSD を撃った後の盤面を返す。
///
/// 【2026-12-14・ユーザー「C4Wを組む上での理想形は真ん中の2列のどちらかが空いている種3です。この形ならSまたはZミノを置くと
/// Tスピンのドネイトが作れます。相手の攻撃に相殺を当てることでC4W積み込みを継続できる可能性が上がります」】
/// 例(下から): `#####.####`(種3、6列目が空き)の上に Z を縦に置くと、T を6列目へ入れる TSD の溝ができ、消した後に
/// 残る Z の3マスがそのまま次の種3になる。
/// もう一つの形: 一番下が `######.###`(中あけの左端の列は埋まり、ほかの3列のうち1つが穴)、その上が `###.#.####` の時に
/// J を4列目へ縦に入れると、6列目を軸にした TSD の溝ができる(2026-12-14・ユーザーの画像。L なら左右反転)。
pub fn c4w_donate(board: &Board) -> Option<Board> {
    for (x, y) in tsd_slots(board) {
        if !(4..=5).contains(&x) {
            continue;
        }
        let mut after = *board;
        after.place(&PieceLocation::new(Piece::T, Rotation::South, x, y));
        if after.clear_full_lines() != 2 {
            continue;
        }
        // 種が4の倍数だと REN の1手目で消えない。3 が理想だが、J・L で作る形(下の例)は撃った後の種が5マスになる
        let seed = center_well_seed(&after);
        if center_well_rows_connected(&after) > 0 && seed % 4 != 0 {
            return Some(after);
        }
    }
    None
}

/// 中あけの行数(`center_well_rows_connected`)。C4W の中の TSD ドネイト(`c4w_donate`)があれば、撃った後の盤面で数える
/// (ドネイトのミノで中あけの行が減ったように見えても、TSD を撃てば戻る)。
pub fn c4w_rows_with_donate(board: &Board) -> u32 {
    c4w_donate(board).map_or_else(|| center_well_rows_connected(board), |after| center_well_rows_connected(&after))
}

/// 種3の空きが真ん中2列(x=4・5)にある形か(S・Z を縦に置けば C4W の中の TSD ドネイトが作れる。`c4w_donate`)。
pub fn c4w_seed_mid(board: &Board) -> bool {
    let Some(start) = lowest_center_row(board) else { return false };
    if start == 0 || seed_below(board, start) != (3, 1) {
        return false;
    }
    let empty = !row(board, start - 1) & CENTER;
    empty == 1 << 4 || empty == 1 << 5
}

/// 一番下の中あけの行より上に、TSD の溝があるか(空中TSD)。
pub fn has_air_tsd(board: &Board) -> usize {
    let Some(lowest_well) = lowest_center_row(board) else { return 0 };
    tsd_slots(board).iter().filter(|&&(_, y)| (y as u32) > lowest_well + 1).count()
}

/// テトリスと TSD のどちらでも撃てる形の数(2026-11-09・ユーザー「テトリスとTSDのどちらでも対応できる形を良形として」)。
///
/// 同じ列 x に、下から4行以上のテトリスの井戸(x だけ空いた行が続く)と、その上に T の軸が x にある TSD の溝があり、
/// x 列は井戸の底から上まで空いている(I を縦に落とせばテトリス、T を入れれば TSD)。どちらを先に撃っても、
/// もう片方は残る。例(下から): `#####.####` ×6、`####...###`、`#####.####`、`####...###`、`......####`。
pub fn tetris_tsd_flex(board: &Board) -> usize {
    tsd_slots(board)
        .into_iter()
        .filter(|&(x, y)| {
            let x = x as usize;
            // x 列の一番上のブロックの上が井戸の底(x 列はそこから上まで空いている)
            let bottom = board.column_height(x);
            let well_row = ROW_FULL & !(1u16 << x);
            // 井戸の4行が TSD の軸の行(y−1)以下にあり、どれも x だけ空いている
            bottom + 4 <= y as u32 && (bottom..bottom + 4).all(|r| row(board, r) == well_row)
        })
        .count()
}

/// 中盤のパフェの見込みがある形か。
///
/// パフェは「そろえる行の数 × 10 − 埋まりマス」がミノ4マスの倍数のときだけ取れる。10は偶数なので、
/// 埋まりマスが奇数ならどの高さでも取れない(ユーザーの方針: 奇数なら考えない)。
/// 偶数で、穴が無く、4段以内でそろえられる(4段まで積んで取れる)ときに true。
pub fn pc_possible(board: &Board) -> bool {
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    if cells == 0 || cells % 2 == 1 {
        return false;
    }
    let h = board.max_height();
    if h > 4 {
        return false;
    }
    // 穴(上に埋まりマスがある空きマス)があれば取れない
    let holes: u32 = board.cols.iter().map(|&c| (!c & ((1u64 << (64 - c.leading_zeros())) - 1)).count_ones()).sum();
    if holes > 0 {
        return false;
    }
    (h.max(1)..=4).any(|rows| (rows * 10).checked_sub(cells).is_some_and(|rest| rest % 4 == 0))
}

/// 相手が近いうちにパフェを打ってきそうな盤面か(`Weights::pc_guard`)。
///
/// 【2026-12-16・ユーザー「お互いに盤面のマスが偶数か奇数かで警戒するかを決めた方がいいかもしれません」】`pc_possible` と同じく、
/// 4段以内でそろえる行の数 × 10 − 埋まりマスが4の倍数になる盤面。穴は問わない(上の行を消して開けてから取ることがある)。
/// 実機5回の Cold Clear 2 の 22,440手で、4段以下でもマスが奇数なら7手以内のパフェは0回、この条件はパフェ33回の2手前の94%・
/// 4手前の73%で成り立ち、ふだんの手で成り立つのは8%だった
pub fn pc_threat(board: &Board) -> bool {
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    let h = board.max_height();
    cells > 0 && (h..=4).any(|rows| (rows * 10).checked_sub(cells).is_some_and(|rest| rest % 4 == 0))
}

/// 出現位置の列(中央4列: 3〜6列目)の一番高い高さ。ここが20段に届くとミノが出られず負ける(2026-11-09)。
pub fn spawn_height(board: &Board) -> u32 {
    (3..=6).map(|x| board.column_height(x)).max().unwrap_or(0)
}

/// 倒れるまでの近さ(20 に届くと負け): 出現位置の列の高さか、40段であふれるまでの近さの大きいほう。
/// C4W の盤面は一番高い列が15段でも、中あけの底が低ければまだ遠い(2026-11-09)。
pub fn spawn_danger(board: &Board) -> u32 {
    spawn_height(board).max(board.max_height().saturating_sub(20))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ビット演算にする前の計算(行ごとに数える)。同じ答えになるかを確かめる
    fn tsd_slots_slow(board: &Board) -> Vec<(i8, i8)> {
        let top = board.max_height();
        let mut slots = Vec::new();
        let mut below = row(board, 0);
        for y in 1..top {
            let here = row(board, y);
            let empty = !here & ROW_FULL;
            let empty_below = !below & ROW_FULL;
            if empty.count_ones() == 3 && empty_below.count_ones() == 1 {
                let x = empty_below.trailing_zeros() as i8;
                if x >= 1 && x <= WIDTH as i8 - 2 && empty == 0b111u16 << (x - 1) {
                    let roof = board.occupied((x - 1, y as i8 + 1)) || board.occupied((x + 1, y as i8 + 1));
                    if roof {
                        slots.push((x, y as i8));
                    }
                }
            }
            below = here;
        }
        slots
    }

    fn top_notch_slow(board: &Board) -> Option<(i8, i8, bool)> {
        let top = board.max_height();
        for y in (1..top).rev() {
            let empty = !row(board, y) & ROW_FULL;
            let below = !row(board, y - 1) & ROW_FULL;
            if empty.count_ones() != 3 || below.count_ones() != 1 {
                continue;
            }
            let x = below.trailing_zeros() as i8;
            if x < 1 || x > WIDTH as i8 - 2 || empty != 0b111u16 << (x - 1) || board.cols[x as usize] >> y != 0 {
                continue;
            }
            let (left, right) = (board.occupied((x - 1, y as i8 + 1)), board.occupied((x + 1, y as i8 + 1)));
            if !(left && right) {
                return Some((x, y as i8, left || right));
            }
        }
        None
    }

    fn tst_slots_slow(board: &Board) -> Vec<PieceLocation> {
        let top = board.max_height();
        let mut slots = Vec::new();
        for y in 1..top {
            let (lo, mid, hi) = (!row(board, y - 1) & ROW_FULL, !row(board, y) & ROW_FULL, !row(board, y + 1) & ROW_FULL);
            if lo.count_ones() != 1 || lo != hi || mid.count_ones() != 2 {
                continue;
            }
            let x = lo.trailing_zeros() as i8;
            if board.occupied((x, y as i8 + 2)) {
                continue; // 入口がふさがっている
            }
            for (dx, rotation) in [(1i8, Rotation::East), (-1, Rotation::West)] {
                let nub = x + dx;
                if (0..WIDTH as i8).contains(&nub) && mid == lo | 1 << nub {
                    slots.push(PieceLocation::new(Piece::T, rotation, x, y as i8));
                }
            }
        }
        slots
    }

    fn center_well_rows_slow(board: &Board) -> u32 {
        (0..board.max_height()).filter(|&y| row(board, y) == SIDES).count() as u32
    }

    fn garbage_rows_slow(board: &Board) -> u32 {
        (0..board.max_height()).take_while(|&y| row(board, y).count_ones() == WIDTH as u32 - 1).count() as u32
    }

    fn center_well_rows_connected_slow(board: &Board) -> u32 {
        let height = board.max_height();
        let Some(start) = (0..height).find(|&y| row(board, y) == SIDES) else { return 0 };
        (start..height).take_while(|&y| row(board, y) == SIDES).count() as u32
    }

    fn center_well_seed_slow(board: &Board) -> u32 {
        // 中あけがあれば、そのすぐ下だけを見る(下にせり上がったおじゃまを種に数えない。2026-11-05)
        if let Some(start) = (0..board.max_height()).find(|&y| row(board, y) == SIDES) {
            return seed_below(board, start).0;
        }
        let mut seed = 0;
        for y in 0..=board.max_height() {
            let center = row(board, y) & CENTER;
            if center == 0 {
                break;
            }
            seed += center.count_ones();
        }
        seed
    }

    fn ren_rows_slow(board: &Board) -> u32 {
        let height = board.max_height();
        // 【2026-11-05・ユーザー「せり上がると C4W を消化せず通常形に戻す」】中央に穴のあるおじゃまがせり上がると、それを種と数えて
        // 3行目で打ち切り、行数が0になっていた。中央4列がすべて空いた一番下の行から数え、種はそのすぐ下の2行までを見る
        let Some(start) = (0..height).find(|&y| row(board, y) == SIDES) else { return 0 };
        let mut empty_rows = 0;
        for y in start..height {
            if row(board, y) != SIDES {
                break;
            }
            empty_rows += 1;
        }
        let (seed, seed_rows) = seed_below(board, start);
        let rows = seed_rows + empty_rows;
        match seed % 4 {
            3 => rows,
            0 => rows / 2,
            _ => rows * 3 / 4,
        }
    }

    fn garbage_hole_overstack_slow(board: &Board) -> u32 {
        let height = board.max_height();
        let Some(start) = (0..height).find(|&y| row(board, y) == SIDES) else { return 0 };
        let top = (start..height).take_while(|&y| row(board, y) == SIDES).last().map_or(start, |y| y + 1);
        let Some(hole) = (0..start)
            .rev()
            .map(|y| row(board, y))
            .filter(|r| r.count_ones() == WIDTH as u32 - 1)
            .map(|r| (!r & ROW_FULL).trailing_zeros() as usize)
            .find(|&x| !(3..=6).contains(&x))
        else {
            return 0;
        };
        let neighbors: [usize; 2] = match hole {
            0 => [1, 2],
            1 => [0, 2],
            2 => [0, 1],
            7 => [8, 9],
            8 => [7, 9],
            9 => [7, 8],
            _ => return 0,
        };
        let base = neighbors.iter().map(|&x| board.column_height(x)).max().unwrap().max(top);
        board.column_height(hole).saturating_sub(base)
    }

    fn c4w_seed_mid_slow(board: &Board) -> bool {
        let Some(start) = (0..board.max_height()).find(|&y| row(board, y) == SIDES) else { return false };
        if start == 0 || seed_below(board, start) != (3, 1) {
            return false;
        }
        let empty = !row(board, start - 1) & CENTER;
        empty == 1 << 4 || empty == 1 << 5
    }

    fn has_air_tsd_slow(board: &Board) -> usize {
        let Some(lowest_well) = (0..board.max_height()).find(|&y| row(board, y) == SIDES) else { return 0 };
        tsd_slots_slow(board).iter().filter(|&&(_, y)| (y as u32) > lowest_well + 1).count()
    }

    fn c4w_dig_rows_slow(board: &Board) -> u32 {
        let height = board.max_height();
        let Some(start) = (0..height).find(|&y| row(board, y) == SIDES) else { return 0 };
        let (_, seed_rows) = seed_below(board, start);
        (0..start - seed_rows)
            .rev()
            .map(|y| !row(board, y) & ROW_FULL)
            .take_while(|&empty| empty != 0 && empty & !CENTER == 0)
            .count() as u32
    }

    #[test]
    fn ビット演算でも前の計算と同じ() {
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: u64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s % n
        };
        let mut found = [0u32; 6];
        for i in 0..60000 {
            let mut b = Board::new();
            // おじゃまの行・中あけ・T の溝を混ぜる
            let mut y = 0;
            while y < 3 + next(14) {
                let row: u16 = match next(6) {
                    0 | 1 => ROW_FULL & !(1 << next(10)),
                    2 => SIDES,
                    3 => ROW_FULL & !(0b111 << next(8)),
                    4 => ROW_FULL & !(0b11 << next(9)),
                    _ => next(1024) as u16,
                };
                let again = if next(3) == 0 { 2 } else { 1 };
                for _ in 0..again {
                    for x in 0..WIDTH {
                        b.cols[x] |= (row as u64 >> x & 1) << y;
                    }
                    y += 1;
                }
            }
            if i % 4 == 0 {
                b.cols[next(10) as usize] ^= 1 << next(16);
            }
            b.clear_full_lines();
            let name = b.to_rows().join("\n");
            assert_eq!(tsd_slots(&b), tsd_slots_slow(&b), "\n{name}");
            assert_eq!(top_notch(&b), top_notch_slow(&b), "\n{name}");
            assert_eq!(tst_slots(&b), tst_slots_slow(&b), "\n{name}");
            assert_eq!(center_well_rows(&b), center_well_rows_slow(&b), "\n{name}");
            assert_eq!(garbage_rows(&b), garbage_rows_slow(&b), "\n{name}");
            assert_eq!(center_well_rows_connected(&b), center_well_rows_connected_slow(&b), "\n{name}");
            assert_eq!(center_well_seed(&b), center_well_seed_slow(&b), "\n{name}");
            assert_eq!(ren_rows(&b), ren_rows_slow(&b), "\n{name}");
            assert_eq!(garbage_hole_overstack(&b), garbage_hole_overstack_slow(&b), "\n{name}");
            assert_eq!(c4w_seed_mid(&b), c4w_seed_mid_slow(&b), "\n{name}");
            assert_eq!(has_air_tsd(&b), has_air_tsd_slow(&b), "\n{name}");
            assert_eq!(c4w_dig_rows(&b), c4w_dig_rows_slow(&b), "\n{name}");
            for (n, hit) in found.iter_mut().zip([!tsd_slots(&b).is_empty(), !tst_slots(&b).is_empty(), top_notch(&b).is_some(), ren_rows(&b) > 2, garbage_hole_overstack(&b) > 0, has_air_tsd(&b) > 0]) {
                *n += hit as u32;
            }
        }
        assert!(found.iter().all(|&n| n > 20), "どの形も出ていること: {found:?}");
    }

    #[test]
    fn t字のくぼみとダブルダガー() {
        // 【2026-12-15・ユーザーの画像】ダブルダガー: 1つ目の TSD の後、屋根が落ちて2つ目の溝の屋根になる
        let dagger = Board::from_rows(&["####......", "###...####", "####.#####", "###...####", "####.#####"]);
        assert_eq!(t_notches(&dagger), (false, 2), "屋根があり、続けて2回撃てる");
        // 屋根をかける前も、重なりは2つと数える
        let open = Board::from_rows(&["###...####", "####.#####", "###...####", "####.#####"]);
        assert_eq!(t_notches(&open), (true, 2));
        // 深い1列の溝の上のくぼみ(実機の678手目): 撃てるのは1回
        let deep = Board::from_rows(&["###...####", "####.#####", "####.#####"]);
        assert_eq!(t_notches(&deep), (true, 1));
        // くぼみを S で埋めた形と、両肩がふさがって T が入らない形は数えない
        assert_eq!(t_notches(&Board::from_rows(&["####..####", "####.#####", "####.#####"])), (false, 0));
        assert_eq!(t_notches(&Board::from_rows(&["####.#####", "###...####", "####.#####"])), (false, 0));
        assert_eq!(t_notches(&Board::default()), (false, 0));
    }

    #[test]
    fn c4wの中のtsdドネイト() {
        // 【2026-12-14・ユーザーの画像】種3(6列目が空き)の上に Z を縦に置くと、T を6列目へ入れる TSD の溝ができる
        let seed = Board::from_rows(&["###....###", "###....###", "###....###", "###....###", "###....###", "###....###", "#####.####"]);
        assert!(c4w_seed_mid(&seed), "種3の空きが真ん中2列にある");
        assert!(!c4w_seed_mid(&Board::from_rows(&["###....###", "###....###", "######.###"])), "空きが端の列(7列目)");
        assert!(c4w_donate(&seed).is_none(), "Z を置く前は溝が無い");
        let donate = Board::from_rows(&[
            "###....###", "###....###", "###....###", "####...###", "#####..###", "####...###", "#####.####",
        ]);
        let after = c4w_donate(&donate).expect("Z を置いた後は C4W の中の TSD ドネイト");
        // TSD で2行消すと、Z の残り3マスが次の種3になり、中あけは3行(画像の盤面なら6行がそのまま残る)
        assert_eq!(after.to_rows(), vec!["###....###", "###....###", "###....###", "####...###", "#####..###"]);
        assert_eq!(center_well_rows_connected(&donate), 3, "ドネイトのミノで中あけの行が減ったように見える");
        assert_eq!(c4w_rows_with_donate(&donate), 3);
        // 中あけの行がドネイトより上にもある時: Z の分だけ減ったように見えても、撃った後は元の行数に戻る
        let tall = Board::from_rows(&[
            "###....###", "###....###", "###....###", "###....###", "###....###", "####...###", "#####..###", "####...###", "#####.####",
        ]);
        assert_eq!(center_well_rows_connected(&tall), 5, "Z の3行は数えない");
        assert_eq!(c4w_rows_with_donate(&tall), 5, "撃った後も中あけの5行は残る");
    }

    #[test]
    fn jやlで作るc4wの中のドネイト() {
        // 【2026-12-14・ユーザーの画像2】一番下は左端の列が埋まり7列目が穴。J を4列目へ縦に入れるとドネイト
        let before = Board::from_rows(&["###....###", "###....###", "###....###", "###....###", "###....###", "###.#.####", "######.###"]);
        assert!(c4w_donate(&before).is_none(), "J を置く前は溝が無い");
        let with_j = Board::from_rows(&["###....###", "###....###", "###....###", "#####..###", "####...###", "#####.####", "######.###"]);
        let after = c4w_donate(&with_j).expect("J を置いた後は C4W の中の TSD ドネイト");
        assert_eq!(after.to_rows(), vec!["###....###", "###....###", "###....###", "#####..###", "######.###"]);
        assert_eq!(center_well_seed(&after), 5, "撃った後の種は5マス(REN の1手目で1行消える)");
        // 左右反転(L で作る形)も同じ
        let mirror: Vec<String> = with_j.to_rows().iter().map(|r| r.chars().rev().collect()).collect();
        let mirror = Board::from_rows(&mirror.iter().map(|r| r.as_str()).collect::<Vec<_>>());
        assert!(c4w_donate(&mirror).is_some(), "L で作る左右反転の形");
    }

    #[test]
    fn テトリスの井戸の深さ() {
        // 一番右の列だけ空いた行が4行: I を縦に入れてテトリス
        assert_eq!(tetris_well_rows(&Board::from_rows(&["#########."; 4])), 4);
        // 井戸の列の上に出っ張りがあると、その下は数えない(上からふさがっている)
        assert_eq!(tetris_well_rows(&Board::from_rows(&[".........#", "#########.", "#########.", "#########."])), 0);
        // 列ごとに見て深い方。井戸の底(その列のマスの上)から数える
        let b = Board::from_rows(&["#####.....", "#####.####", "#####.####", "##########"]);
        assert_eq!(tetris_well_rows(&b), 2);
        assert_eq!(tetris_well_rows(&Board::new()), 0);
    }

    #[test]
    fn テトリスとtsdの両対応の形() {
        // 2026-11-09 ユーザーの例(上から)
        let mut rows = vec!["......####", "####...###", "#####.####", "####...###"];
        rows.extend(["#####.####"; 6]);
        let b = Board::from_rows(&rows);
        assert_eq!(tetris_tsd_flex(&b), 2, "y6 と y8 の2つの溝");
        // 井戸が3行しかなければテトリスにならない
        let mut short = vec!["......####", "####...###", "#####.####", "####...###"];
        short.extend(["#####.####"; 3]);
        assert_eq!(tetris_tsd_flex(&Board::from_rows(&short)), 0);
        // 溝の軸と井戸の列がずれていれば数えない
        let mut apart = vec!["......####", "###...####", "####.#####"];
        apart.extend(["#####.####"; 4]);
        assert_eq!(tetris_tsd_flex(&Board::from_rows(&apart)), 0);
    }

    #[test]
    fn インペリアルクロス() {
        // テトリス堂の図(通常ルート 2巡目→3巡目 > インペリアルクロス)を置き終えた形(下が1段目)。十字は4列目(x=3)の1〜3段目
        let cross = [
            "...##.....", // 6段目
            ".####.....", // 5段目
            "#...##..##", // 4段目(十字の上が空いている)
            "###.######", // 3段目(十字の上の1マス)
            "##...#####", // 2段目(十字の横の3マス)
            "###.######", // 1段目(十字の下の1マス)
        ];
        assert_eq!(imperial_crosses(&Board::from_rows(&cross)), 1);
        assert_eq!(imperial_cross_slots(&Board::from_rows(&cross)), vec![PieceLocation::new(Piece::T, Rotation::South, 3, 1)]);
        // T を下向きに入れると2行消える
        let mut after = Board::from_rows(&cross);
        after.place(&PieceLocation::new(Piece::T, Rotation::South, 3, 1));
        assert_eq!(after.clear_full_lines(), 2);
        // 十字の上がふさがっていると、上から回して入れられない
        let mut covered = cross;
        covered[2] = "#..###..##";
        assert_eq!(imperial_crosses(&Board::from_rows(&covered)), 0);
        // 1段目にほかの穴があると、T を入れても2行消えない
        let mut hole = cross;
        hole[5] = "###.####.#";
        assert_eq!(imperial_crosses(&Board::from_rows(&hole)), 0);
        // 十字の左上の角が空いている(十字ではない)
        let mut corner = cross;
        corner[3] = "##..######";
        assert_eq!(imperial_crosses(&Board::from_rows(&corner)), 0);
    }

    #[test]
    fn 回して入れられる溝だけtで埋める() {
        let spawn = Spawn::default();
        let holes = |b: &Board| b.cols.iter().map(|&c| (!c & ((1u64 << (64 - c.leading_zeros())) - 1)).count_ones()).sum::<u32>();
        // C-spin の形: TST の溝は回して入れられるので埋まり、出っ張りの穴が無くなる
        let board = c_spin_board();
        let filled = fill_spin_slots(&board, spawn);
        assert_ne!(filled, board);
        assert!(holes(&filled) < holes(&board), "{} {}", holes(&filled), holes(&board));
        // インペリアルクロスも埋まる
        // 十字の真上の2段上にふた(4列目の5段目)があると、回転の補正で十字まで下りる(総当たりで確かめた形)
        let cross = Board::from_rows(&["...#......", "..........", "###.######", "##...#####", "###.######"]);
        assert_eq!(imperial_cross_slots(&cross), vec![PieceLocation::new(Piece::T, Rotation::South, 3, 1)]);
        let filled = fill_spin_slots(&cross, spawn);
        assert_eq!(holes(&filled) + 4, holes(&cross)); // 十字の4マス
        // 溝の上を広く覆うと T が入らないので、そのまま
        let mut lid = board;
        for x in 0..10 {
            lid.cols[x] |= 1 << 12;
        }
        assert_eq!(fill_spin_slots(&lid, spawn), lid);
    }

    #[test]
    fn tstの溝() {
        // 出っ張りが右の TST の溝(x=4)
        let right = Board::from_rows(&["..........", "####.#####", "####..####", "####.#####"]);
        assert_eq!(tst_slots(&right), vec![PieceLocation::new(Piece::T, Rotation::East, 4, 1)]);
        // 左右反転(出っ張りが左)
        let left = Board::from_rows(&["####.#####", "###..#####", "####.#####"]);
        assert_eq!(tst_slots(&left), vec![PieceLocation::new(Piece::T, Rotation::West, 4, 1)]);
        // 入口(軸の上)がふさがっていれば溝ではない
        let covered = Board::from_rows(&["....#.....", "####.#####", "####..####", "####.#####"]);
        assert!(tst_slots(&covered).is_empty());
        // TST の後に TSD の溝が無いので C-spin ではない
        assert_eq!(c_spins(&right), 0);
    }

    /// examples/cspin_search で見つけた、実際に SRS で TST → TSD が入る C-spin の形(下が1段目)。
    /// 左に屋根(6段目の5列目)・右が開いた「コ」の字の空間に T を入れて TST、消えた後は入口だった5段目が
    /// 1段目の上に落ちて TSD の溝になる。
    pub(crate) fn c_spin_board() -> Board {
        Board::from_rows(&[
            "##........", // 7段目
            "##..#..#..", // 6段目(5列目が屋根)
            "####...###", // 5段目(TST の入口 → TST の後は TSD の上の行)
            "####.#####", // 4段目 ┐
            "####..####", // 3段目 ├ TST の溝(出っ張り右)
            "####.#####", // 2段目 ┘
            "#####.####", // 1段目(TSD の溝の底)
        ])
    }

    #[test]
    fn c_spinの骨組み() {
        let spawn = Spawn::default();
        // 完成した C-spin は残り0
        assert_eq!(c_spin_roof(&c_spin_board(), spawn).map(|r| r.missing), Some(0));
        // 2026-12-07 の練習画面の局面で、Z で出っ張りの上をふさぎ、S を屋根にした形。残り8マスは3つのミノで埋められる
        let roofed = Board::from_rows(&[
            "...##.....",
            "..##......",
            "####.##...",
            "####..####",
            "####.#####",
            "#####.####",
            "######.###",
            "#######.##",
        ]);
        assert_eq!(c_spin_roof(&roofed, spawn).map(|r| r.missing), Some(8));
        // 屋根が無ければ骨組みではない
        let no_roof = Board::from_rows(&[
            "####.##...",
            "####..####",
            "####.#####",
            "#####.####",
            "######.###",
            "#######.##",
        ]);
        assert_eq!(c_spin_roof(&no_roof, spawn), None);
        // 屋根はあるが、出っ張りの上の2マス(上が空いていても)をどのミノでも埋められない形
        let stuck = Board::from_rows(&[
            "...##..#..",
            "..##...#..",
            "####...#..",
            "####...###",
            "####.#####",
            "#####.####",
            "######.###",
            "#######.##",
        ]);
        assert_eq!(c_spin_roof(&stuck, spawn), None);
    }

    #[test]
    fn c_spinの形() {
        let board = c_spin_board();
        assert_eq!(tst_slots(&board), vec![PieceLocation::new(Piece::T, Rotation::East, 4, 2)]);
        assert_eq!(c_spins(&board), 1);
        // 底の空きが TST の出っ張りの反対側(4列目)だと、TST の後に TSD の溝にならない
        let mut wrong = board;
        wrong.cols[5] |= 1;
        wrong.cols[3] &= !1;
        assert_eq!(c_spins(&wrong), 0);
    }

    #[test]
    fn 普通のtsdの溝() {
        let board = Board::from_rows(&["##........", "#...######", "##.#######"]);
        assert_eq!(tsd_slots(&board), vec![(2, 1)]);
    }

    #[test]
    fn 屋根が無ければtスピンにならないので溝ではない() {
        let board = Board::from_rows(&["#...######", "##.#######"]);
        assert!(tsd_slots(&board).is_empty());
    }

    /// input/practice_20261019_214345_5397d0.png: 中あけの上(空中)の TSD の溝。
    fn air_board() -> Board {
        Board::from_rows(&[
            "..#....##.",
            ".##....###",
            "##...#####",
            "###.######",
            "###....###",
            "###....###",
        ])
    }

    #[test]
    fn 空中tsdの溝と中あけの行() {
        let board = air_board();
        assert_eq!(tsd_slots(&board), vec![(3, 3)]);
        assert_eq!(center_well_rows(&board), 2);
        assert_eq!(has_air_tsd(&board), 1);
        assert_eq!(center_well_side_diff(&board), 0, "左右とも6段");
    }

    #[test]
    fn 中あけrenで消せる行数() {
        // 種3(1行)+ 中あけ4行: 5行すべてで REN が続く
        let mut rows = vec!["###....###"; 4];
        rows.push("###.######");
        assert_eq!(ren_rows(&Board::from_rows(&rows)), 5);
        // 種3が2行にまたがる(下に2マス・上に1マス)
        assert_eq!(ren_rows(&Board::from_rows(&["###....###", "###....###", "###.#..###", "#####..###"])), 4);
        // 種0(中あけ4行だけ)は半分、種2は4分の3
        assert_eq!(ren_rows(&Board::from_rows(&["###....###"; 4])), 2);
        assert_eq!(ren_rows(&Board::from_rows(&["###....###", "###....###", "###....###", "###.##.###"])), 3);
        // 下に埋まった行があっても、中あけの部分から数える。左右が欠けた行より上は数えない
        assert_eq!(ren_rows(&Board::from_rows(&["##.....###", "###....###", "###.######", "#########."])), 2);
        // テトリスの井戸(中央の1列だけ空き)や平らな盤面は中あけではない
        assert_eq!(ren_rows(&Board::from_rows(&["####.#####"; 4])), 0);
        assert_eq!(ren_rows(&Board::from_rows(&["#########."; 4])), 0);
        assert_eq!(ren_rows(&Board::new()), 0);
        // 種だけで中あけの行が無い
        assert_eq!(ren_rows(&Board::from_rows(&["###.######"])), 0);
        // 空中TSD の盤面: 中あけ2行(種0)の上に TSD の形。中あけ2行の半分
        assert_eq!(ren_rows(&air_board()), 1);
    }

    #[test]
    fn おじゃまの穴の列を高く積んだ段数() {
        // 実機(debug_log_20261108_192000)の形: 右の7列目に穴のあるおじゃまの上に中あけ2行。7列目だけ3段高い
        let board = Board::from_rows(&[
            "...#..##..",
            "...#####..",
            "#####..###",
            "###....###",
            "###....###",
            "#..#######",
            "#######.##",
            "#######.##",
        ]);
        assert_eq!(garbage_hole_overstack(&board), 2, "8・9列目(高さ6)より2段高い");
        // 同じ側の列と同じ高さまでなら数えない
        let flat = Board::from_rows(&["#####..###", "###....###", "###....###", "#######.##"]);
        assert_eq!(garbage_hole_overstack(&flat), 0);
        // 穴が中央4列にあれば数えない(中あけの上から届く)
        let center = Board::from_rows(&["......#...", "###....###", "###....###", "#####.####"]);
        assert_eq!(garbage_hole_overstack(&center), 0);
        // 2026-11-15 ユーザーの局面: 一番上のおじゃまの穴は中央(3列目)。その下の行の穴(2列目)を数える
        let under_center = Board::from_rows(&["..#.......", "..#.......", "###....###", "###....###", "###.######", "##.#######", "#.########"]);
        assert_eq!(garbage_hole_overstack(&under_center), 2, "2列目が中あけの上と0・1列目より2段高い");
        // 中央の穴の行の下が中央の穴だけなら数えない
        let all_center = Board::from_rows(&["..#.......", "###....###", "###.######", "####.#####"]);
        assert_eq!(garbage_hole_overstack(&all_center), 0);
        // 中あけの行が無ければ数えない
        assert_eq!(garbage_hole_overstack(&Board::from_rows(&["#######...", "#######.##"])), 0);
        // 左の穴: 0列目だけ高い
        let left = Board::from_rows(&["#.........", "#.........", "###....###", ".#########"]);
        assert_eq!(garbage_hole_overstack(&left), 2);
    }

    #[test]
    fn 一番近いおじゃまの穴の上のブロックを数える() {
        // 2026-11-22 実機(debug_log_20261122_103718 の局1)の形: 1列目の穴の上に C4W の左の壁を積んでいる。
        // 壁の3列が同じ高さなので garbage_hole_overstack は 0 だった
        let wall = Board::from_rows(&["###....#..", "###....###", "###....###", "###..#####", "#.########", ".#########"]);
        assert_eq!(garbage_hole_overstack(&wall), 0);
        assert_eq!(garbage_hole_cover(&wall), 4, "1列目の穴(下から2行目)の上に4個");
        // 穴の上の空きマスは数えない(穴の上にある、ブロックだけ)
        assert_eq!(
            garbage_hole_cover(&Board::from_rows(&["###....###", "..........", "#.........", "#.........", ".#########"])),
            3
        );
        // おじゃまが無ければ 0
        assert_eq!(garbage_hole_cover(&Board::from_rows(&["###....###"])), 0);
        // 穴が中央4列なら 0(中あけの上から掘れる)
        assert_eq!(garbage_hole_cover(&Board::from_rows(&["###....###", "#####.####", "####.#####"])), 0);
        // 中あけが無ければ 0(TSD の溝などを崩さない)
        assert_eq!(garbage_hole_cover(&Board::from_rows(&["#.........", "#.........", ".#########"])), 0);
    }

    #[test]
    fn 片側の3列を高く積んだ段数() {
        // 左の3列が5段、ほかは2段まで: 3段高い
        let left = Board::from_rows(&["###.......", "###.......", "###.......", "###.##.###", "####.#####"]);
        assert_eq!(side_lead(&left), 3);
        // 右の3列。3列のうち一番低い列で数える
        let right = Board::from_rows(&["........##", ".......###", ".......###", "#.....####"]);
        assert_eq!(side_lead(&right), 2);
        // 平らなら 0、中あけ(両側が高い)も 0
        assert_eq!(side_lead(&Board::from_rows(&["##########"])), 0);
        assert_eq!(side_lead(&Board::from_rows(&["###....###", "###....###"])), 0);
    }

    #[test]
    fn c4wの壁の穴() {
        // 2026-11-15 実機(debug_log_20261115_171324 の1P 局3 91手目)の形: 中あけの途中で左の壁の1・2列目が空き、上に積んである
        let board = Board::from_rows(&["###....###", "#......###", "###....###", "###....###", "######.###"]);
        assert_eq!(c4w_wall_holes(&board), 2);
        // 上にマスが無い欠け(壁の上端)は数えない
        let top = Board::from_rows(&["#......###", "###....###", "######.###"]);
        assert_eq!(c4w_wall_holes(&top), 0);
        // 中あけの行より下(おじゃま)の穴は数えない
        let garbage = Board::from_rows(&["###....###", "#.########", "##.#######"]);
        assert_eq!(c4w_wall_holes(&garbage), 0);
    }

    #[test]
    fn あと少しでtsdになる溝() {
        let n = |rows: &[&str]| near_notches(&Board::from_rows(rows));
        assert_eq!(n(&["###...####", "####.#####"]), 1, "できあがったくぼみ");
        assert_eq!(n(&["#####....#", "#######.##", "#######.##"]), 1, "実機 12/20 2局目 105手目");
        assert_eq!(n(&["...####.##", "....######", "##.#######"]), 1, "左端の1マスが余分に空いている");
        assert_eq!(n(&["#####...##", "#######.##"]), 0, "右肩が埋まって T が入らない");
        assert_eq!(n(&["####......", "#######.##"]), 0, "空きが多すぎる");
        assert_eq!(n(&["....##....", "###...####", "####.#####"]), 0, "穴の列の上がふさがっている");
        assert_eq!(n(&["#.........", "....######", "##.#######"]), 0, "余分な空きの上がふさがっていて埋められない");
    }

    #[test]
    fn 片側だけ積んだ壁の穴も数える() {
        // 実機 debug_log_20261220_080409 の1局目 300手目: 右端の空きの上に Z を置いた
        let before = ["........##", "........##", ".......###", "##.#...###", "#####..###"];
        assert_eq!(side_holes(&Board::from_rows(&before)), 0);
        let covered = [".........#", "........##", "........#.", "........##", "........##", ".......###", "##.#...###", "#####..###"];
        assert_eq!(side_holes(&Board::from_rows(&covered)), 1);
        assert_eq!(c4w_wall_holes(&Board::from_rows(&covered)), 0, "中あけの行がまだ無いので数えない");
        // おじゃまの穴と、中央の穴は数えない
        assert_eq!(side_holes(&Board::from_rows(&["##########", "#.########", "#.########"])), 0);
        assert_eq!(side_holes(&Board::from_rows(&["...###....", "....#....."])), 0);
    }

    #[test]
    fn c4wの掘りrenの行() {
        // 中あけの下の2行までは種の行(`ren_rows` が数える)。その下の中央に穴のある行を数え、左の壁の列に穴のある行で止める
        let board = Board::from_rows(&["###....###", "###.######", "####.#####", "#####.####", "######.###", "#.########", "#####.####"]);
        assert_eq!(c4w_dig_rows(&board), 2);
        // 中あけが無ければ 0
        assert_eq!(c4w_dig_rows(&Board::from_rows(&["####.#####"])), 0);
    }

    #[test]
    fn パフェの見込み() {
        // 埋まりマスが奇数(9)ならどの高さでも取れない
        assert!(!pc_possible(&Board::from_rows(&["#########."])), "9マスは奇数");
        // 相手のパフェへの警戒は、マスが偶数なら穴があっても付け、奇数・5段以上・空なら付けない
        assert!(!pc_threat(&Board::from_rows(&["#########."])) && !pc_threat(&Board::new()));
        assert!(pc_threat(&Board::from_rows(&["######....", "######...."])));
        assert!(pc_threat(&Board::from_rows(&["#####.....", ".#####....", "######...."])), "18マスに穴が1つ");
        assert!(!pc_threat(&Board::from_rows(&["#.........", "#.........", "#.........", "#.........", "#########.", "#........."])));
        // 2段で10マス埋まっている(残り10マス)のは4の倍数にならないが、4段まで積めば30マスで取れる
        assert!(pc_possible(&Board::from_rows(&["#####.....", "#####....."])));
        // 1段に8マス(残り2)は1段では取れないが、2段なら残り12 = ミノ3つで取れる
        assert!(pc_possible(&Board::from_rows(&["########.."])));
        // 穴があれば取れない
        assert!(!pc_possible(&Board::from_rows(&["##########", "##.#######"])));
        // 5段以上は考えない
        assert!(!pc_possible(&Board::from_rows(&["##........"; 5])));
        assert!(!pc_possible(&Board::new()), "空の盤面はパフェ済み");
    }

    #[test]
    fn 出現位置の列の高さ() {
        let mut rows = vec!["###....###"; 15];
        rows.push("###.######");
        let board = Board::from_rows(&rows);
        assert_eq!((spawn_height(&board), spawn_danger(&board), board.max_height()), (1, 1, 16));
        assert_eq!(spawn_height(&Board::from_rows(&["#.........", "##....####"])), 1);
    }

    #[test]
    fn 穴のある壁より上の中あけは数えない() {
        // 【2026-11-14・ユーザー「C4Wを積む際に穴をあけて積み上げたため途中でRENがつながらなくなることがある」】
        // 実機(debug_log_20261114_164308_2p の局17)の形: 右の壁に穴のある行の上に中あけを積んでいた
        let mut rows = vec!["###....###"; 2];
        rows.extend(["###......#", "###.....##"]);
        rows.extend(vec!["###....###"; 5]);
        let board = Board::from_rows(&rows);
        assert_eq!(center_well_rows(&board), 7, "今までの数え方は穴の上も数える");
        assert_eq!(center_well_rows_connected(&board), 5, "底から途切れずに続く行だけ");
        assert_eq!(center_well_rows_connected(&Board::from_rows(&["###....###"; 6])), 6);
        assert_eq!(center_well_rows_connected(&Board::new()), 0);
    }

    #[test]
    fn 下から続くおじゃまの行を数える() {
        let mut rows = vec!["###....###"; 3];
        rows.extend(vec!["####.#####"; 5]);
        rows.extend(vec!["#.########"; 3]);
        assert_eq!(garbage_rows(&Board::from_rows(&rows)), 8);
        assert_eq!(garbage_rows(&Board::from_rows(&["###....###", "#.########"])), 1);
        assert_eq!(garbage_rows(&Board::from_rows(&["####.#####", "###....###"])), 0, "一番下がおじゃまでなければ 0");
        assert_eq!(garbage_rows(&Board::new()), 0);
        // 掘って REN にできない行: 上から続く中央の穴の行は数えない
        let dig = Board::from_rows(&["###....###", "####.#####", "#####.####", "#.########", "####.#####"]);
        assert_eq!(garbage_rows(&dig), 4);
        assert_eq!(garbage_rows_walled(&dig), 2, "中央の穴の2行は掘れる。壁の列の穴の行とその下は数える");
        // 一番上の行の穴の上がふさがっていれば、すべて数える
        let covered = Board::from_rows(&["####.#####", "#####.####", "#####.####"]);
        assert_eq!(garbage_rows_walled(&Board::from_rows(&["....#.....", "####.#####", "#####.####"])), 2);
        assert_eq!(garbage_rows_walled(&covered), 0, "最上段の上は空き。3行とも中央の穴")
    }

    /// 決まった乱数で作った、おじゃま・穴・くぼみの混ざった盤面
    fn mixed_boards() -> Vec<Board> {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        (0..20_000)
            .map(|_| {
                let mut b = Board::new();
                let (garbage, own) = (next(9) as u32, next(9) as u32);
                let mut hole = next(10) as usize;
                for y in 0..garbage {
                    if next(3) == 0 {
                        hole = next(10) as usize;
                    }
                    (0..WIDTH).filter(|&x| x != hole).for_each(|x| b.cols[x] |= 1 << y);
                }
                for y in garbage..garbage + own {
                    let (gap, wide) = (next(10) as usize, next(5) as usize);
                    let extra = next(24) as usize;
                    (0..WIDTH).filter(|&x| !(gap..=gap + wide).contains(&x) && x != extra).for_each(|x| b.cols[x] |= 1 << y);
                }
                b
            })
            .collect()
    }

    #[test]
    fn まとめて数える版と1行ずつ見る版が同じ答えになる() {
        let (mut near, mut ready) = (0, 0);
        for b in mixed_boards() {
            let empty = |y: u32| !row(&b, y) & ROW_FULL;
            let open = |x: i8, y: u32| b.cols[x as usize] >> y == 0;
            let notches = (1..b.max_height())
                .filter(|&y| {
                    let (empty, below) = (empty(y), empty(y - 1));
                    let x = below.trailing_zeros() as i8;
                    if below.count_ones() != 1 || !(3..=5).contains(&empty.count_ones()) || x < 1 || x > WIDTH as i8 - 2 {
                        return false;
                    }
                    let t = 0b111u16 << (x - 1);
                    empty & t == t
                        && open(x, y)
                        && (0..WIDTH as i8).all(|i| (empty & !t) & (1 << i) == 0 || open(i, y))
                        && !(b.occupied((x - 1, y as i8 + 1)) && b.occupied((x + 1, y as i8 + 1)))
                })
                .count() as u32;
            assert_eq!(near_notches(&b), notches, "{b:?}");
            let rows = garbage_rows(&b);
            let one = (rows..b.max_height()).filter(|&y| empty(y).count_ones() == 1).count() as u32;
            assert_eq!(ready_rows(&b), one, "{b:?}");
            near += (notches > 0) as u32;
            ready += (one > 0) as u32;
        }
        assert!(near > 300 && ready > 3000, "どの形も十分に出ている: {near} {ready}");
    }
}
