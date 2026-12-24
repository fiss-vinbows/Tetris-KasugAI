//! ビーム探索。
//!
//! 1手ごとに、今の局面から置ける手(HOLD を使う手を含む)をすべて展開し、点数
//! (報酬の合計 + 盤面の評価)の高い順に `width` 個だけ残す。見えているミノ(操作ミノ + NEXT)を
//! 使い切るまで読み、最後に一番点数の高い局面へ至る1手目を選ぶ。
//!
//! 読む手数: HOLD が空のときに HOLD を使うと、ミノを1つ HOLD に置いたまま終わる。
//! 比べる手数をそろえるため、HOLD が空なら「見えているミノの数 − 1」手、HOLD があれば
//! 「見えているミノの数」手まで読む。
//!
//! 予測の1手(`speculate`): 見えているミノを使い切った局面に、次に来うるミノ(袋の残りから絞る)を
//! それぞれ一番良い場所へ置いてみて、その平均を局面の点数にする。運の悪いミノが来ると困る形を避けられる。
//!
//! 予告(届く予定のおじゃま)も探索の中で再現する: ラインを消す手は攻撃の分だけ予告を打ち消し(相殺)、
//! 消さない手では待ち時間の過ぎた予告がせり上がったとみなす。穴の位置は分からないので盤面には足さず、
//! 「せり上がった分 + まだ残っている予告」を盤面の高さに上乗せして評価する。
//!
//! 対戦の駆け引き(M4): 消した手の攻撃のうち相殺に使わなかった分を「相手に届く攻撃」として積み上げ、
//! 相手の危なさ(相手の高さ + 相手への予告)に応じて評価する(`eval::battle_value`)。相手が高いと
//! 届く攻撃の価値が上がるので、予告が来ていてもすぐ消して相殺せず、受けてから撃つ(相殺を外して
//! カウンターする)手が選ばれやすくなる。相手が次に撃てる攻撃の見積もりも、自分の高さの余裕として見る。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::opening::Opening;
use crate::strategy::Strategy;
use crate::eval::{
    battle_value, even_low_value, lethal_ready_value, c4w_danger_fire_value, c4w_donate_fire_value, c4w_early_fire_value, c4w_fill_value, c4w_tst_value, counter_fire_value, evaluate, high_skim_value, low_clear_exempt, low_clear_value, opponent_threat, ren_potential, reward, rival_fire_value, ren_cut_on_applies, ren_cut_value, ren_pressure, ren_short_weak, t_not_fired, t_near_fill_value, t_notch_clear_value, t_notch_fill_value, tetris_wait_value, triple_clear_value, tst_t_value, tsd_fire_value, BattleContext, EvalContext, Garbage, Weights,
};
use tetrisai_core::{generate_into, Board, ClearResult, Move, Piece, Placement, PlayerState, Rules, Spawn};

/// 予告の1件(相手の1回の攻撃)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IncomingGarbage {
    pub lines: u32,
    /// あと何手でせり上がれるようになるか(0 なら次にラインを消さない手を置いたときにせり上がる)。
    pub delay: u32,
}

/// 相手の情報(分かる範囲で)。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Opponent {
    pub board: Board,
    /// 相手への予告(こちらが送って、相手がまだ受けていない攻撃)の行数
    pub incoming: u32,
    /// 相手の攻撃ゲージ(相手が REN 中にためている攻撃)
    pub gauge: u32,
    pub back_to_back: bool,
}

/// 探索の出発点(TBP の start で受け取った局面)。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Root {
    pub state: PlayerState,
    pub hold: Option<Piece>,
    /// `queue[0]` が操作ミノ、続きが NEXT。
    pub queue: Vec<Piece>,
    /// 自分への予告(古い順)。
    pub incoming: Vec<IncomingGarbage>,
    /// NEXT の最後のミノの後で、今の袋(7種1巡)に残っているミノ。空なら次は新しい袋(7種どれでも)。
    /// 袋の情報が無いときも空にしておく(7種どれでも来うるとみなす)。
    pub bag: Vec<Piece>,
    /// 自分の攻撃ゲージ(REN 中にためている攻撃)
    pub gauge: u32,
    /// 相手の情報。無ければ相手を見ずに読む
    pub opponent: Option<Opponent>,
    /// 序盤の作戦(テンプレか素の状態。bot・対戦シミュレーターが `OpeningTracker` で選ぶ)
    pub opening: Opening,
    /// 作戦層の作戦(相手の情報があるとき、bot が `StrategyTracker` で選ぶ)
    pub strategy: Strategy,
    /// 序盤の作戦の間でも中あけ(C4W)の評価を使う(テンプレの途中で攻撃された時。`OpeningTracker::well_now`。2026-11-10)
    pub opening_well: bool,
    /// C4W を使わない(中あけの評価・REN を切った手の減点を使わない。`OpeningTracker::bans_c4w`。2026-11-13)
    pub no_c4w: bool,
    /// 開幕C4W の途中(`OpeningTracker::c4w_open_now`)。`Weights::c4w_open` があれば、それで考える(2026-12-19)
    pub c4w_open: bool,
    /// 1手目の事前の加点(AlphaZero 型の方策。tetrisai-az。2026-12-04)。空でなければ、1手目はここにある手だけを読み、
    /// その手の点に加点を足す
    pub root_prior: Vec<(Placement, f32)>,
}

impl Root {
    /// 新しく見えたミノを NEXT の最後に足し、袋の残りを更新する。
    pub fn push_piece(&mut self, piece: Piece) {
        self.queue.push(piece);
        if self.bag.is_empty() {
            self.bag = Piece::ALL.to_vec();
        }
        if let Some(i) = self.bag.iter().position(|&p| p == piece) {
            self.bag.remove(i);
        }
    }

    /// 見えている NEXT の次に来うるミノ。
    fn possible_next(&self) -> Vec<Piece> {
        if self.bag.is_empty() {
            Piece::ALL.to_vec()
        } else {
            self.bag.clone()
        }
    }
}

impl Root {
    /// 指した手で局面を進める(TBP の `play`)。手のミノが操作ミノ・HOLD(HOLD が空なら NEXT の1つ目)の
    /// どれでもなければ false を返す(盤面だけは進める)。
    pub fn play(&mut self, placement: &Placement, rules: &Rules) -> bool {
        let piece = placement.location.piece;
        let current = self.queue.first().copied();
        let ok = if current == Some(piece) {
            self.queue.remove(0);
            true
        } else if self.hold == Some(piece) && current.is_some() {
            self.hold = Some(self.queue.remove(0));
            true
        } else if self.hold.is_none() && self.queue.get(1) == Some(&piece) {
            self.hold = Some(self.queue.remove(0));
            self.queue.remove(0);
            true
        } else {
            if !self.queue.is_empty() {
                self.queue.remove(0);
            }
            false
        };
        self.state.apply(placement, rules);
        ok
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SearchOptions {
    /// 各手で残す局面の数。
    pub width: usize,
    /// 読む手数の上限。
    pub max_depth: usize,
    /// 見えているミノの先を1手だけ予測して読むか。
    pub speculate: bool,
}

/// 1手目の候補。
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub mv: Move,
    /// この1手目から読んだ最善の局面の点数。
    pub score: f32,
}

/// 読み終えた局面(最後の層の1つ)。AlphaZero 型の価値の頭で採点し直すために外に出す(tetrisai-az。2026-12-04)
#[derive(Clone, Copy, Debug)]
pub struct Leaf {
    /// この局面に至る1手目
    pub first: Placement,
    /// 探索の点(報酬の合計 + 盤面の評価)
    pub score: f32,
    pub state: PlayerState,
    pub hold: Option<Piece>,
    /// 次に操作ミノになるミノの、`Root::queue` での位置
    pub next: usize,
    /// 予告のうち、相殺かせり上がりで片付いた行数(古いほうから)
    pub consumed: u32,
    /// 予告のうち、せり上がったとみなした行数
    pub risen: u32,
    /// 相手に届く攻撃(相殺に使った分を除く)の合計
    pub outgoing: u32,
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    /// 1手目の候補(良い順)。
    pub candidates: Vec<Candidate>,
    /// 最善の読み筋(1手目から順。各手の座標はその手を置く直前の盤面のもの)。
    pub plan: Vec<Move>,
    /// 評価した局面の数。
    pub nodes: u64,
    /// 読んだ手数。
    pub depth: usize,
    /// 読み終えた局面(最後の層)
    pub leaves: Vec<Leaf>,
    /// まだ見えていない最後の NEXT が、何だった時の答えか(`Weights::next_table`。使わなければ空)
    pub by_next: Vec<NextAnswer>,
}

/// 次に見えたミノが `piece` だった時の答え
#[derive(Clone, Debug)]
pub struct NextAnswer {
    pub piece: Piece,
    pub candidates: Vec<Candidate>,
    pub plan: Vec<Move>,
}

impl SearchResult {
    /// 新しく見えたミノに合わせて、用意しておいた答えに切り替える(読み直しを待たない)。用意が無ければ何もせず false を返す。
    /// 【2026-12-24】実機の全自動は、ミノが出た瞬間に最後の NEXT を伝え、約5ミリ秒後に手を聞く。その時間では読み直せない
    pub fn apply_next(&mut self, piece: Piece) -> bool {
        let Some(i) = self.by_next.iter().position(|a| a.piece == piece) else { return false };
        let answer = self.by_next.swap_remove(i);
        self.by_next.clear(); // 使えるのは1回だけ(その次のミノの分は用意していない)
        self.candidates = answer.candidates;
        self.plan = answer.plan;
        true
    }
}

/// 探索に使うスレッドの数。1 なら並列にしない(対局を同時に何局も回す道具はこちら)。実機の bot は `--threads` で増やす
static SEARCH_THREADS: AtomicUsize = AtomicUsize::new(1);
/// 層の局面がこれより少なければ、分担の手間の方が大きいので1スレッドで読む
const PARALLEL_MIN: usize = 16;
/// この数の局面を分担するごとに、読みの中止を確かめる
const PARALLEL_CHUNK: usize = 128;

/// 探索に使うスレッドの数を決める(2026-12-24)。どの数でも選ぶ手は同じで、速さだけが変わる。
pub fn set_search_threads(n: usize) {
    SEARCH_THREADS.store(n.max(1), Ordering::Relaxed);
}

/// 画面に見えるミノの数(操作ミノ + NEXT 5個)。これより少ない時は、最後の NEXT がまだ届いていない
const VISIBLE_PIECES: usize = 6;

/// `Weights::speculate_deep` に書いた局面の数は、この幅で読む時の数(幅に比例して増やす)
const DEEP_MIN_WIDTH: usize = 64;
/// `Weights::speculate_deep` の2手目を読み始める幅。幅32でも読むと、読まない時より約 +10点(2026-12-24)
const DEEP_FROM_WIDTH: usize = 32;

/// 置いたミノが全部この高さ以上なら負け(可視20行より上で固定した)。
const LOCK_OUT_Y: i8 = 20;

/// 同じ局面をまとめるための鍵(盤面・HOLD・次のミノの位置・B2B・REN・予告の片付いた量・せり上がった量・届く攻撃・使った時間)。
/// 同じ局面をまとめる表のハッシュ(8バイトずつ掛けて混ぜる)。標準のハッシュは外からの悪意に備えた作りで遅い
#[derive(Default)]
struct QuickHasher(u64);

impl QuickHasher {
    #[inline]
    fn mix(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for QuickHasher {
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut v = [0u8; 8];
            v[..c.len()].copy_from_slice(c);
            self.mix(u64::from_le_bytes(v));
        }
    }
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.mix(v as u64);
    }
    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.mix(v as u64);
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.mix(v);
    }
    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.mix(v as u64);
    }
}

type NodeKey = (Board, Option<Piece>, usize, bool, u32, u32, u32, u32, u32, u8, u8, (bool, u32));

struct Node {
    state: PlayerState,
    hold: Option<Piece>,
    /// 次に操作ミノになるミノの、queue での位置。
    next: usize,
    reward: f32,
    score: f32,
    /// 1つ前の手番の層での位置。
    parent: u32,
    /// この局面に至った手。
    mv: Option<Move>,
    /// この局面に至る1手目の、1手目の層での位置。
    first: u32,
    /// 予告のうち、相殺かせり上がりで片付いた行数(古いほうから)。
    consumed: u32,
    /// 予告のうち、せり上がったとみなした行数。
    risen: u32,
    /// ここまでに使った時間(消さない手の1手分 = 約0.25秒を1とする)。`Weights::clear_clock` でなければ手数と同じ
    ticks: u32,
    /// 相手に届く攻撃(相殺に使った分を除く)の合計。
    outgoing: u32,
    /// 今の REN でためている、まとめて届く攻撃(相殺に使った分を除く。ラインを消さない手で 0 に戻る。2026-11-09)
    burst: u32,
    /// この局面までに1回にまとめて届く攻撃の最大
    chunk: u32,
    /// この局面までに1回の消去で届いた攻撃の最大(相殺に使った分を除く。ぷよテト2 は REN も1回ごとに送る。`Weights::lethal_chunk`)
    single: u32,
    /// 今の REN で、読みの中で打った弱い消去の数(`Weights::ren_short`)
    weak: u8,
    /// この読みの中で、中盤に T を発火以外に使ったか(`Weights::tst_t_only` を使う時だけ数える)
    t_spent: bool,
    /// 序盤のテンプレの図どおりに置き続けているか。0 なら外れた。1 以上なら 1 + これまでに撃った回数(テンプレを選んでからの合計)。
    /// 【2026-11-08・ユーザー】撃った回数が `TEMPLATE_CLEARS` に届くまで(TST→TSD)続ける。
    on_template: u8,
}

/// この手が、消さないハードドロップの1手(約0.25秒)より余分に使う時間を手数で返す (固定まで, 消去の演出)。
/// 【2026-12-23・実機 12/21〜22 の約2万手】ソフトドロップの手は固定まで平均 +0.52秒、演出は1列 0.60・2〜3列 0.68・4列 0.77秒、
/// パフェはほぼ無し。予告の手数は切り上げで伝わるので、演出は 1列 2・2列以上 3 とする
fn hand_ticks(mv: &Move, result: &ClearResult) -> (u32, u32) {
    let lock = if mv.soft_drop_sections > 0 { 2 } else { 0 };
    let animation = match result.lines {
        0 => 0,
        _ if result.perfect_clear => 0,
        1 => 2,
        _ => 3,
    };
    (lock, animation)
}

/// 1手置いた後の予告の状態 (consumed, risen)。`depth` はこの手が何手目か(0 から。`Weights::clear_clock` なら、消去の演出が
/// 終わるまでに使った時間)。
fn garbage_after(
    incoming: &[IncomingGarbage],
    total: u32,
    (mut consumed, mut risen): (u32, u32),
    depth: u32,
    result: &ClearResult,
    rules: &Rules,
) -> (u32, u32) {
    if result.lines > 0 && rules.garbage.cancel_incoming_first {
        consumed += result.attack.min(total - consumed);
    }
    if result.lines == 0 || rules.garbage.rise_on_clear {
        // 待ち時間の過ぎた予告を古い順にせり上げる(1回の固定で max_rise_per_piece 行まで。0 は上限なし)。
        // ぷよテト2 はラインを消した手(REN の途中)でも、相殺しきれなかった分がせり上がる(rise_on_clear)
        let mut budget = match rules.garbage.max_rise_per_piece {
            0 => u32::MAX,
            n => n,
        };
        let mut end = 0;
        for g in incoming {
            end += g.lines;
            if end <= consumed {
                continue;
            }
            if g.delay > depth || budget == 0 {
                break;
            }
            let n = (end - consumed).min(budget);
            consumed += n;
            risen += n;
            budget -= n;
        }
    }
    (consumed, risen)
}

/// 出現位置を `margin` 行だけ低く見て手を探す。そこから出せない(手が無い)時は、本来の出現位置で探す。
fn generate_safe(board: &Board, piece: Piece, spawn: Spawn, margin: u32, out: &mut Vec<Move>) {
    if margin > 0 {
        generate_into(board, piece, Spawn { x: spawn.x, y: spawn.y - margin as i8 }, out);
        if !out.is_empty() {
            return;
        }
    }
    generate_into(board, piece, spawn, out);
}

/// この手が TST(Tスピンで3ライン消し)か
fn is_tst(state: &PlayerState, mv: &Move, rules: &Rules) -> bool {
    if mv.placement.location.piece != Piece::T || mv.placement.spin != tetrisai_core::Spin::Full {
        return false;
    }
    let mut after = *state;
    after.apply(&mv.placement, rules).lines == 3
}

/// 探索する。`cancelled` が true を返したら途中でやめて None を返す。
/// 置ける手が1つも無い(負け)ときも None。
pub fn search(
    root: &Root,
    options: &SearchOptions,
    weights: &Weights,
    rules: &Rules,
    cancelled: &dyn Fn() -> bool,
) -> Option<SearchResult> {
    if root.queue.is_empty() {
        return None;
    }
    // 【2026-12-24】先のミノの予測は、最上位の重みで入れてあれば、下の専用の重み一式に切り替わっても続ける。前は切り替わった先の
    // 設定だけを見ていたので、最上位にだけ書くと、迎え撃ち中と C4W を組む間は黙って切れていた
    let options = &SearchOptions { speculate: options.speculate || weights.speculate, ..*options };
    // 次の設定も、最上位に書いた値を全部の区画で使う
    let deep = weights.speculate_deep as usize;
    let deep_keep = weights.speculate_keep.max(1) as usize;
    let next_table = weights.next_table as usize;
    let deep_share = if weights.speculate_share == 0 { u32::MAX } else { weights.speculate_share };
    // 【2026-11-09】早撃ちの間は、C4W 相手専用の重み一式(`Weights::rush`)があればそれで考える
    // 【2026-11-14】迎え撃ちの間は、迎え撃ちの重み一式(`Weights::counter`)で考える
    let weights = match (&root.strategy, &weights.rush, &weights.counter) {
        (crate::strategy::Strategy::Rush, Some(rush), _) => rush.as_ref(),
        (crate::strategy::Strategy::Counter, _, Some(counter)) => counter.as_ref(),
        _ => match &weights.c4w_open {
            // 【2026-12-19】開幕C4W の局は、最初の C4W を撃ち終えるまで専用の重み一式で考える
            Some(open) if root.c4w_open => open.as_ref(),
            _ => match &weights.danger {
                // 【2026-12-24】高くて危ない時は専用の重み一式で考える
                Some(danger)
                    if root.state.board.max_height() + root.incoming.iter().map(|g| g.lines).sum::<u32>() >= weights.danger_height
                        && crate::shape::ren_rows(&root.state.board) < 4 =>
                {
                    danger.as_ref()
                }
                _ => weights,
            },
        },
    };
    // この重みの間の幅の上限(`Weights::width_cap`)。2手先まで予測する局面の数は、幅に合わせて増やす
    // (幅だけを広げても強くならないので、増えた時間を深さに使う)
    let width = if weights.width_cap > 0 { options.width.min(weights.width_cap as usize) } else { options.width };
    let options = &SearchOptions { width, ..*options };
    let deep = deep * width / DEEP_MIN_WIDTH;
    // 【2026-11-09】開幕パフェの間は、pco.rs が選んだ位置に置く(入らなければふつうに考える)
    if let Opening::Pco(loc) = &root.opening {
        if let Some(mv) = crate::pco::to_move(&root.state.board, &crate::pco::Action { loc: *loc }, rules) {
            return Some(SearchResult { candidates: vec![Candidate { mv, score: 0.0 }], plan: vec![mv], nodes: 0, depth: 1, leaves: Vec::new(), by_next: Vec::new() });
        }
        let mut free = root.clone();
        free.opening = Opening::None;
        return search(&free, options, weights, rules, cancelled);
    }
    let depth_limit = if root.hold.is_some() { root.queue.len() } else { root.queue.len().saturating_sub(1).max(1) };
    let depth_limit = depth_limit.min(options.max_depth).max(1);
    let spawn = rules.spawn();

    let mut layers: Vec<Vec<Node>> = vec![vec![Node {
        state: root.state,
        hold: root.hold,
        next: 0,
        reward: 0.0,
        score: 0.0,
        parent: 0,
        mv: None,
        first: 0,
        consumed: 0,
        risen: 0,
        ticks: 0,
        outgoing: 0,
        burst: if root.state.consecutive_clears > 0 { root.gauge } else { 0 },
        chunk: 0,
        single: 0,
        weak: 0,
        t_spent: false,
        on_template: if let Opening::Template(t) = &root.opening { 1 + t.clears as u8 } else { 0 },
    }]];
    let incoming_total: u32 = root.incoming.iter().map(|g| g.lines).sum();
    let battle = BattleContext {
        opponent_danger: root.opponent.map(|o| {
            if weights.c4w_spawn_danger && root.strategy != crate::strategy::Strategy::Normal {
                crate::shape::spawn_danger(&o.board) + o.incoming
            } else {
                o.board.max_height() + o.incoming
            }
        }),
        opponent_spawn_danger: root.opponent.map(|o| crate::shape::spawn_danger(&o.board) + o.incoming),
        opponent_pc: weights.pc_guard != 0.0 && root.opponent.is_some_and(|o| crate::shape::pc_threat(&o.board)),
        opponent_threat: root.opponent.map_or(0, |o| opponent_threat(rules, &o.board, o.gauge, o.back_to_back)),
        opponent_ren: root.opponent.map_or(0, |o| ren_potential(rules, &o.board, 0) + o.gauge),
        opponent_rows: root.opponent.map_or(0, |o| crate::shape::ren_rows(&o.board)),
        gauge: root.gauge,
        strategy: root.strategy,
        opponent_cancel: root.opponent.map_or(0, |o| crate::eval::opponent_cancel(rules, o.gauge)),
        own_danger: root.state.board.max_height() + incoming_total,
        opponent_tetris_well: root.opponent.is_some_and(|o| crate::shape::tetris_well_rows(&o.board) >= 4),
    };
    // 低い時は整地の点を弱める(`Weights::low_tidy`)。読みの途中で切り替わらないよう、読み始めの高さで決める
    let low_root = root.state.board.max_height() + incoming_total <= weights.low_tidy_height;
    let mut nodes = 0u64;
    let threads = SEARCH_THREADS.load(Ordering::Relaxed);
    // 親1つから次の局面を全部作る(親どうしは独立なので、複数スレッドで分担できる)。`queue` は見えているミノ、`depth` は何手目か
    let expand = |queue: &[Piece], depth: usize, pi: usize, parent: &Node| -> Vec<(NodeKey, Node)> {
        let mut out: Vec<(NodeKey, Node)> = Vec::new();
        let mut moves = Vec::with_capacity(64);
        let Some(&current) = queue.get(parent.next) else { return out };
        // (置くミノ, 置いた後の HOLD, 置いた後の next)
        let mut options_here: [(Piece, Option<Piece>, usize); 2] = [(current, parent.hold, parent.next + 1); 2];
        let mut count = 1;
        match parent.hold {
            Some(h) if h != current => {
                options_here[1] = (h, Some(current), parent.next + 1);
                count = 2;
            }
            None => {
                if let Some(&after) = queue.get(parent.next + 1) {
                    if after != current {
                        options_here[1] = (after, Some(current), parent.next + 2);
                        count = 2;
                    }
                }
            }
            _ => {}
        }

        // あと少しで TSD になる溝(`Weights::t_near_fill`)。T が見えていて、中あけの REN を撃つ形でない時だけ数える
        let near = if weights.t_near_fill != 0.0
            && !root.opening.is_active()
            && (parent.hold == Some(Piece::T) || queue[parent.next.min(queue.len())..].contains(&Piece::T))
            && crate::shape::ren_rows(&parent.state.board) < 2
        {
            crate::shape::near_notches(&parent.state.board)
        } else {
            0
        };

        // 【2026-11-08・ユーザー「はちみつ砲の2巡目を早々にあきらめた。序盤なので組み切って」】テンプレの間は、
        // 実際に置く手(根の手)に図どおりの手が1つでもあれば、図に無い手を選ばない(加点だけだと、評価の高い別の手で
        // 図から外れた: debug_log_20261108_192000 の1P 局4・2P 局6)
        // 【2026-11-11】図どおりの手が複数あれば、見えていない先のミノまで試して図どおりに置き続けられる見込みの高い手に絞り
        // (`template_allowed`)、縛るのもテンプレの終わり(TST の後の TSD・パフェ)までにした(`template_restricted`)
        let allowed: Vec<tetrisai_core::Placement> = match (&root.opening, depth) {
            (Opening::Template(t), 0) if !weights.template_bonus_only && template_restricted(parent.on_template) => {
                template_allowed(t, root, &parent.state.board, &options_here[..count], spawn, weights.spawn_margin, weights.td_plan, weights.td_free_pc, rules)
            }
            _ => Vec::new(),
        };
        let template_only = !allowed.is_empty();
        // 【2026-12-13・ユーザー「TSTドネイトはできたらすぐ発火したほうがいい」】1手目で TST を撃てるなら TST だけを考える
        // (`Weights::tst_fire_now`)。序盤のテンプレの間は図の手順に任せる
        let tst_only = depth == 0
            && weights.tst_fire_now
            && !matches!(root.opening, Opening::Template(_))
            && options_here[..count].iter().any(|&(piece, _, _)| {
                piece == Piece::T && {
                    generate_safe(&parent.state.board, piece, spawn, weights.spawn_margin, &mut moves);
                    moves.iter().any(|mv| is_tst(&parent.state, mv, rules))
                }
            });
        // 長い REN の途中で、まだ消せる手があるのに切る手の減点(`Weights::ren_cut_on`)。失う行数は次の REN の攻撃で見る
        let cut_on = if ren_cut_on_applies(weights, parent.state.consecutive_clears)
            && !root.opening.is_active()
            && options_here[..count].iter().any(|&(piece, _, _)| {
                generate_safe(&parent.state.board, piece, spawn, weights.spawn_margin, &mut moves);
                moves.iter().any(|mv| {
                    let mut s = parent.state;
                    s.apply(&mv.placement, rules).lines > 0
                })
            }) {
            weights.ren_cut_on * rules.combo_attack(parent.state.consecutive_clears) as f32
        } else {
            0.0
        };
        for &(piece, hold, next) in &options_here[..count] {
            generate_safe(&parent.state.board, piece, spawn, weights.spawn_margin, &mut moves);
            for mv in &moves {
                if mv.placement.location.cells().iter().all(|&(_, y)| y >= LOCK_OUT_Y) {
                    continue;
                }
                let off_template = template_only && !allowed.contains(&mv.placement);
                if tst_only && !is_tst(&parent.state, mv, rules) {
                    continue;
                }
                let prior = if depth == 0 && !root.root_prior.is_empty() {
                    match root.root_prior.iter().find(|(p, _)| *p == mv.placement) {
                        Some(&(_, b)) => b,
                        None => continue,
                    }
                } else {
                    0.0
                };
                let mut state = parent.state;
                let result = state.apply(&mv.placement, rules);
                // 図に無くても、Tスピンダブル以上とパフェは撃てる(消えた後の図と撃ち方がずれると、撃つ手が図に無い手に
                // なる。縛るだけだと TST→TSD が 43% → 29%、TST→TSD→パフェが 21% → 15% に減った: 対戦シミュレーター)
                // 【2026-11-11】TST の後は、図に無いパフェで TSD を飛ばさない(`tsd_pending`)
                let pc_ok = result.perfect_clear && !matches!(&root.opening, Opening::Template(t) if tsd_pending(t));
                if off_template && !(pc_ok || (result.spin == tetrisai_core::Spin::Full && result.lines >= 2)) {
                    continue;
                }
                // 【2026-11-14・ユーザー「くろみつ砲でIミノを入れずにTSTをしようとする挙動が見られました。悪手なので修正してください」】
                // 図の最後に入れる T が、他のミノ(TST の壁の I など)より先に来ると、図どおりの手が無くなって縛りが外れ、T を図の溝へ
                // 入れて消えない Tスピンを選んでいた(debug_log_20261114_135512 の1P 局2 102手目)。消えないなら溝に入れない。
                // 図から外れて序盤が終わった後も、I を待たずに同じ溝へ T を入れたので、消えない Tスピン(spin Full で 0行)は図に
                // かかわらず選ばない(溝の壁ができる前に T を使ってしまう手。T を HOLD して壁を先に作る手が残る)
                if result.lines == 0
                    && mv.placement.location.piece == Piece::T
                    && (mv.placement.spin == tetrisai_core::Spin::Full
                        || matches!(&root.opening, Opening::Template(t) if t.premature_last(&parent.state.board, &mv.placement.location)))
                {
                    continue;
                }
                // 【2026-11-14・ユーザー「パフェ後に単発消しを入れているのを修正して」】低い時の小さな消去の点は、テンプレの間
                // 以外で使う(パフェの後に次のテンプレが組めない「素の状態」でも単発を選んでいた)
                let low = if matches!(root.opening, Opening::Template(_)) || low_clear_exempt(weights, parent.state.consecutive_clears, &parent.state.board) {
                    0.0
                } else {
                    low_clear_value(weights, &result, parent.state.board.max_height() + parent.risen, incoming_total - parent.consumed)
                        + triple_clear_value(weights, &result, mv.placement.location.piece, parent.state.board.max_height() + parent.risen, incoming_total - parent.consumed)
                };
                let (lock_ticks, clear_ticks) = if weights.clear_clock { hand_ticks(mv, &result) } else { (0, 0) };
                let mut r = parent.reward
                    + low
                    + weights.tick_cost * (lock_ticks + clear_ticks) as f32
                    + if root.strategy == crate::strategy::Strategy::Counter {
                        counter_fire_value(weights, &result, incoming_total - parent.consumed)
                    } else {
                        0.0
                    }
                    + reward(weights, rules, mv, &result) + high_skim_value(weights, &result, parent.state.board.max_height() + parent.risen)
                    + if root.no_c4w { 0.0 } else { ren_cut_value(weights, parent.state.consecutive_clears, result.lines, &parent.state.board, &state.board, ren_pressure(weights, incoming_total - parent.consumed, &battle)) }
                    + if root.no_c4w { 0.0 } else { c4w_fill_value(weights, &parent.state.board, &state.board, result.lines) }
                        + if root.opening.is_active() { 0.0 } else { t_notch_fill_value(weights, &parent.state.board, &state.board, result.lines) }
                        + if root.opening.is_active() { 0.0 } else { t_notch_clear_value(weights, &parent.state.board, &state.board, &mv.placement.location, &result, incoming_total - parent.consumed) }
                        + t_near_fill_value(weights, near, &state.board, mv.placement.location.piece, &result, incoming_total - parent.consumed)
                        + if root.opening.is_active() { 0.0 } else { tetris_wait_value(weights, &parent.state.board, options_here[..count].iter().any(|o| o.0 == Piece::I), mv.placement.location.piece, &result, parent.state.board.max_height() + parent.risen + incoming_total - parent.consumed) }
                        + if root.no_c4w || root.opening.is_active() { 0.0 } else { c4w_early_fire_value(weights, &parent.state.board, &state.board, result.lines, parent.state.consecutive_clears, parent.risen + incoming_total - parent.consumed, battle.opponent_threat) }
                        + if root.no_c4w || root.opening.is_active() { 0.0 } else { c4w_danger_fire_value(weights, &parent.state.board, &state.board, result.lines, parent.state.consecutive_clears, parent.risen + incoming_total - parent.consumed, battle.opponent_threat) }
                        + if root.no_c4w { 0.0 } else { c4w_donate_fire_value(weights, &parent.state.board, &result, incoming_total - parent.consumed) }
                    + rival_fire_value(weights, root.strategy, parent.state.consecutive_clears, result.lines, &parent.state.board, battle.opponent_rows)
                    + if root.opening.is_active() {
                        0.0
                    } else {
                        tsd_fire_value(
                            weights,
                            &result,
                            parent.state.board.max_height() + parent.risen,
                            incoming_total - parent.consumed,
)
                    };
                // 見えているツモの途中で切れた REN(2026-12-16)。弱い消去を数えておき、切れた手でまとめて減点する
                let mut weak = 0;
                if !root.opening.is_active() {
                    if result.lines > 0 {
                        let top = parent.state.board.max_height() + parent.risen;
                        weak = parent.weak + ren_short_weak(weights, &result, incoming_total - parent.consumed, top) as u8;
                    } else if parent.state.consecutive_clears >= 2 {
                        r += weights.ren_short * parent.weak as f32;
                    }
                    r += c4w_tst_value(weights, &parent.state.board, &state.board, result.lines);
                }
                if result.lines == 0 {
                    r += cut_on;
                }
                r += prior;
                // 序盤のテンプレ: 図どおりの手に加点する。消した後は、消した回数が TEMPLATE_CLEARS に届くまで続ける
                // (読みの中では消えた行を図から取り除かないので、消した後の加点は次に局面を受け取ってから)
                let mut on_template = 0;
                if let (1.., Opening::Template(t)) = (parent.on_template, &root.opening) {
                    if t.accepts(&parent.state.board, &mv.placement.location) && !first_stage_soft(parent.on_template, &parent.state.board, mv) {
                        r += weights.template_piece;
                        on_template = if result.lines == 0 {
                            parent.on_template
                        } else if (parent.on_template as u32) < crate::opening::TEMPLATE_CLEARS {
                            parent.on_template + 1
                        } else {
                            0
                        };
                    }
                }
                if matches!(root.opening, Opening::Tsd) && result.spin == tetrisai_core::Spin::Full && result.lines == 2 {
                    r += weights.opening_tsd;
                }
                let t_known = hold.map_or(0, |h| (h == Piece::T) as usize)
                    + queue[next.min(queue.len())..].iter().filter(|&&p| p == Piece::T).count();
                let t_available = t_known.clamp(1, 2);
                let (consumed, risen) = garbage_after(
                    &root.incoming,
                    incoming_total,
                    (parent.consumed, parent.risen),
                    parent.ticks + lock_ticks + clear_ticks,
                    &result,
                    rules,
                );
                // 中盤の TST の T は発火だけに使う(2026-12-17)。読みの中で T を発火以外に使ったかを覚えておく
                let mut t_spent = false;
                if weights.tst_t_only != 0.0 && !root.opening.is_active() {
                    let piece = mv.placement.location.piece;
                    r += tst_t_value(weights, rules, &parent.state.board, &state.board, piece, &result, parent.t_spent, t_known > 0);
                    t_spent = parent.t_spent || t_not_fired(piece, &result);
                }
                let pending = incoming_total - consumed;
                let garbage = Garbage { extra_height: risen + pending, pending };
                // 相殺した行数 = 消費した予告のうち、せり上がらなかった分(消した手でもせり上がる規則があるので分ける。2026-11-08)
                    let cancelled_now = (consumed - parent.consumed) - (risen - parent.risen);
                let outgoing = parent.outgoing + result.attack - cancelled_now;
                let burst = if result.lines > 0 { parent.burst + result.attack - cancelled_now } else { 0 };
                let chunk = parent.chunk.max(parent.burst).max(burst);
                let single = parent.single.max(result.attack.saturating_sub(cancelled_now));
                let our_top = state.board.max_height() + risen + pending;
                let ctx = EvalContext {
                    t_available,
                    garbage,
                    // 【2026-12-02】ren_cut_calm で追撃が来そうにない時は、残った中あけを REN をやり直す前提で見る(続けている REN の分を上乗せしない)
                    consecutive_clears: if weights.ren_cut_calm && !ren_pressure(weights, pending, &battle) { 0 } else { state.consecutive_clears },
                    opponent_rows: battle.opponent_rows,
                    opening: root.opening.is_active() && !root.opening_well,
                    strategy: root.strategy,
                    no_c4w: root.no_c4w,
                    opponent_threat: battle.opponent_threat,
                    low: low_root,
                };
                let score = r
                    + evaluate(weights, rules, &state.board, state.back_to_back, &ctx)
                    + battle_value(weights, &battle, outgoing, chunk, single, our_top, consumed - risen)
                    + lethal_ready_value(weights, rules, &battle, &state.board, state.back_to_back, t_known > 0)
                    + even_low_value(weights, root.state.board.max_height(), &state.board, risen + pending)
                    + hold.map_or(0.0, |h| weights.hold_value[h as usize]);

                let first = if depth == 0 { u32::MAX } else { parent.first };
                let child = Node {
                    state,
                    hold,
                    next,
                    reward: r,
                    score,
                    parent: pi as u32,
                    mv: Some(*mv),
                    first,
                    consumed,
                    risen,
                    ticks: parent.ticks + 1 + lock_ticks + clear_ticks,
                    outgoing,
                    burst,
                    chunk,
                    single,
                    weak,
                    t_spent,
                    on_template,
                };
                let key = (
                    state.board,
                    hold,
                    next,
                    state.back_to_back,
                    state.consecutive_clears,
                    consumed,
                    risen,
                    outgoing,
                    // まとめて届く攻撃は早撃ちの評価でだけ使う(ほかの作戦では今までどおり同じ局面とみなして1つにまとめる)
                    if root.strategy == crate::strategy::Strategy::Rush { chunk } else { 0 },
                    on_template,
                    weak,
                    // 使った時間の違いは、まだ片付いていない予告がある間だけ、先の読みに関係する
                    (t_spent, if pending > 0 { parent.ticks + 1 + lock_ticks + clear_ticks } else { 0 }),
                );
                out.push((key, child));
            }
        }
        out
    };

    for depth in 0..depth_limit {
        let parents = &layers[depth];
        let mut children: Vec<Node> = Vec::new();
        let mut seen: HashMap<NodeKey, usize, std::hash::BuildHasherDefault<QuickHasher>> = HashMap::default();

        let parallel = threads > 1 && parents.len() >= PARALLEL_MIN;
        let step = if parallel { PARALLEL_CHUNK } else { 1 };
        for (ci, chunk) in parents.chunks(step).enumerate() {
            if cancelled() {
                return None;
            }
            let made: Vec<Vec<(NodeKey, Node)>> = if parallel {
                chunk.par_iter().enumerate().map(|(i, parent)| expand(&root.queue, depth, ci * step + i, parent)).collect()
            } else {
                chunk.iter().enumerate().map(|(i, parent)| expand(&root.queue, depth, ci * step + i, parent)).collect()
            };
            // まとめる順は親の順(1スレッドの時と同じ結果になる)
            for (key, child) in made.into_iter().flatten() {
                nodes += 1;
                match seen.get(&key) {
                    Some(&i) if children[i].score >= child.score => {}
                    Some(&i) => children[i] = child,
                    None => {
                        seen.insert(key, children.len());
                        children.push(child);
                    }
                }
            }
        }

        if children.is_empty() {
            break;
        }
        if children.len() > options.width {
            children.select_nth_unstable_by(options.width - 1, |a, b| b.score.total_cmp(&a.score));
            children.truncate(options.width);
        }
        if depth == 0 {
            for (i, c) in children.iter_mut().enumerate() {
                c.first = i as u32;
            }
        }
        layers.push(children);
    }

    let last = layers.len() - 1;
    if last == 0 {
        return None; // 置ける手が無い
    }

    // 1手目の置き方(1手しか置けない時は、下で layers[1] を取り出してしまうので、先に写しておく)
    let first_moves: Vec<Move> = layers[1].iter().map(|n| n.mv.unwrap()).collect();
    // 1手目ごとの最善の点数(良い順)
    let summarize = |nodes: &[Node]| -> Vec<Candidate> {
        let mut best_of_first = vec![f32::NEG_INFINITY; first_moves.len()];
        for node in nodes {
            let f = node.first as usize;
            best_of_first[f] = best_of_first[f].max(node.score);
        }
        let mut candidates: Vec<Candidate> =
            first_moves.iter().zip(&best_of_first).filter(|(_, s)| s.is_finite()).map(|(&mv, &score)| Candidate { mv, score }).collect();
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        candidates
    };
    let best_of = |nodes: &[Node]| nodes.iter().enumerate().max_by(|a, b| a.1.score.total_cmp(&b.1.score)).map(|(i, _)| i);
    let mut by_next: Vec<NextAnswer> = Vec::new();

    if options.speculate || weights.speculate {
        let firsts = first_moves.len();
        // 局面1つに `use_piece` を置いてみて、一番良い点を返す。`has_i` は来たミノか HOLD が I か、`hold` は置いた後の HOLD。
        // `out` があれば、置いた後の局面も全部入れる
        let place = |node: &Node, use_piece: Piece, has_i: bool, hold: Option<Piece>, moves: &mut Vec<Move>, nodes: &mut u64, mut out: Option<&mut Vec<Node>>| -> f32 {
            let mut best = f32::NEG_INFINITY;
            {
                generate_safe(&node.state.board, use_piece, spawn, weights.spawn_margin, moves);
                for mv in moves.iter() {
                    if mv.placement.location.cells().iter().all(|&(_, y)| y >= LOCK_OUT_Y) {
                        continue;
                    }
                    let mut state = node.state;
                    let result = state.apply(&mv.placement, rules);
                    let (lock_ticks, clear_ticks) = if weights.clear_clock { hand_ticks(mv, &result) } else { (0, 0) };
                    let (consumed, risen) = garbage_after(
                        &root.incoming,
                        incoming_total,
                        (node.consumed, node.risen),
                        node.ticks + lock_ticks + clear_ticks,
                        &result,
                        rules,
                    );
                    let pending = incoming_total - consumed;
                    let garbage = Garbage { extra_height: risen + pending, pending };
                    // 相殺した行数 = 消費した予告のうち、せり上がらなかった分(消した手でもせり上がる規則があるので分ける。2026-11-08)
                    let cancelled_now = (consumed - node.consumed) - (risen - node.risen);
                    let outgoing = node.outgoing + result.attack - cancelled_now;
                    let burst = if result.lines > 0 { node.burst + result.attack - cancelled_now } else { 0 };
                    let chunk = node.chunk.max(node.burst).max(burst);
                    let single = node.single.max(result.attack.saturating_sub(cancelled_now));
                    let our_top = state.board.max_height() + risen + pending;
                    let ctx = EvalContext {
                        t_available: 1,
                        garbage,
                        // 【2026-12-02】ren_cut_calm で追撃が来そうにない時は、残った中あけを REN をやり直す前提で見る(続けている REN の分を上乗せしない)
                    consecutive_clears: if weights.ren_cut_calm && !ren_pressure(weights, pending, &battle) { 0 } else { state.consecutive_clears },
                    opponent_rows: battle.opponent_rows,
                        opening: root.opening.is_active() && !root.opening_well,
                        strategy: root.strategy,
                        no_c4w: root.no_c4w,
                        opponent_threat: battle.opponent_threat,
                        low: low_root,
                    };
                    let low = if matches!(root.opening, Opening::Template(_)) || low_clear_exempt(weights, node.state.consecutive_clears, &node.state.board) {
                        0.0
                    } else {
                        low_clear_value(weights, &result, node.state.board.max_height() + node.risen, incoming_total - node.consumed)
                    };
                    let r = node.reward
                        + low
                        + weights.tick_cost * (lock_ticks + clear_ticks) as f32
                        + if root.strategy == crate::strategy::Strategy::Counter {
                            counter_fire_value(weights, &result, incoming_total - node.consumed)
                        } else {
                            0.0
                        }
                        + reward(weights, rules, mv, &result) + high_skim_value(weights, &result, node.state.board.max_height() + node.risen)
                        + if root.no_c4w { 0.0 } else { ren_cut_value(weights, node.state.consecutive_clears, result.lines, &node.state.board, &state.board, ren_pressure(weights, incoming_total - node.consumed, &battle)) }
                        + if root.no_c4w { 0.0 } else { c4w_fill_value(weights, &node.state.board, &state.board, result.lines) }
                        + if root.opening.is_active() { 0.0 } else { tst_t_value(weights, rules, &node.state.board, &state.board, mv.placement.location.piece, &result, node.t_spent, true) }
                        + if root.opening.is_active() { 0.0 } else { t_notch_fill_value(weights, &node.state.board, &state.board, result.lines) }
                        + if root.opening.is_active() { 0.0 } else { t_notch_clear_value(weights, &node.state.board, &state.board, &mv.placement.location, &result, incoming_total - node.consumed) }
                        + if root.opening.is_active() { 0.0 } else { tetris_wait_value(weights, &node.state.board, has_i, mv.placement.location.piece, &result, node.state.board.max_height() + node.risen + incoming_total - node.consumed) }
                        + if root.no_c4w || root.opening.is_active() { 0.0 } else { c4w_early_fire_value(weights, &node.state.board, &state.board, result.lines, node.state.consecutive_clears, node.risen + incoming_total - node.consumed, battle.opponent_threat) }
                        + if root.no_c4w || root.opening.is_active() { 0.0 } else { c4w_danger_fire_value(weights, &node.state.board, &state.board, result.lines, node.state.consecutive_clears, node.risen + incoming_total - node.consumed, battle.opponent_threat) }
                        + if root.no_c4w { 0.0 } else { c4w_donate_fire_value(weights, &node.state.board, &result, incoming_total - node.consumed) }
                        + rival_fire_value(weights, root.strategy, node.state.consecutive_clears, result.lines, &node.state.board, battle.opponent_rows)
                        + if root.opening.is_active() {
                            0.0
                        } else {
                            tsd_fire_value(
                                weights,
                                &result,
                                node.state.board.max_height() + node.risen,
                                incoming_total - node.consumed,
)
                        };
                    let s = r
                        + evaluate(weights, rules, &state.board, state.back_to_back, &ctx)
                        + battle_value(weights, &battle, outgoing, chunk, single, our_top, consumed - risen)
                        + lethal_ready_value(weights, rules, &battle, &state.board, state.back_to_back, true)
                        + even_low_value(weights, root.state.board.max_height(), &state.board, risen + pending)
                        + hold.map_or(0.0, |h| weights.hold_value[h as usize]);
                    *nodes += 1;
                    best = best.max(s);
                    if let Some(out) = out.as_deref_mut() {
                        out.push(Node {
                            state,
                            hold,
                            next: node.next + 1,
                            reward: r,
                            score: s,
                            parent: node.parent,
                            mv: node.mv,
                            first: node.first,
                            consumed,
                            risen,
                            ticks: node.ticks + 1 + lock_ticks + clear_ticks,
                            outgoing,
                            burst,
                            chunk,
                            single,
                            weak: 0,
                            t_spent: node.t_spent,
                            on_template: 0,
                        });
                    }
                }
            }
            best
        };
        // 置けないミノが来たら負け
        let lost = |best: f32| if best.is_finite() { best } else { -1000.0 };
        // `pieces` のどれかが来た時の、一番良い点の平均。HOLD のミノを置く手の点は、来たミノが I かどうかでしか変わらないので、
        // 1回(多くて2回)だけ計算して使い回す
        let average = |node: &Node, pieces: &[Piece], moves: &mut Vec<Move>, nodes: &mut u64| -> f32 {
            let mut held: [Option<f32>; 2] = [None; 2];
            let mut sum = 0.0;
            for &piece in pieces {
                let has_i = piece == Piece::I || node.hold == Some(Piece::I);
                let mut best = place(node, piece, has_i, node.hold, moves, nodes, None);
                if let Some(h) = node.hold.filter(|&h| h != piece) {
                    let b = match held[has_i as usize] {
                        Some(b) => b,
                        None => place(node, h, has_i, None, moves, nodes, None),
                    };
                    held[has_i as usize] = Some(b);
                    best = best.max(b + weights.hold_value[piece as usize]);
                }
                sum += lost(best);
            }
            sum / pieces.len() as f32
        };
        // 読み終えた局面の点を、見えていない先のミノの予測で付け直す。`queue` は見えているミノ、`possible` はその次に来うるミノ
        let refine = |queue: &[Piece], possible: &[Piece], leaves: &mut Vec<Node>| -> Option<u64> {
            let mut nodes = 0u64;
            // 読み終えた局面1つの点を、来うるミノの平均で付け直す
            let rescore = |node: &mut Node| -> u64 {
                let mut nodes = 0u64;
                let mut moves = Vec::with_capacity(64);
                // 次の操作ミノ: まだ見えているミノが残っていればそれ、無ければ袋の残りのどれか
                node.score = match queue.get(node.next) {
                    Some(&p) => average(node, &[p], &mut moves, &mut nodes),
                    None => average(node, possible, &mut moves, &mut nodes),
                };
                nodes
            };
            // さらに1手先まで予測して付け直す(`Weights::speculate_deep`)。1手目の置き方は、来うるミノごとに点の高い数個だけ残す
            let rescore_deep = |node: &mut Node| -> u64 {
                let mut nodes = 0u64;
                let mut moves = Vec::with_capacity(64);
                let visible = queue.get(node.next).copied();
                let candidates: Vec<Piece> = visible.map_or_else(|| possible.to_vec(), |p| vec![p]);
                let top = |v: &mut Vec<Node>| {
                    v.sort_by(|a, b| b.score.total_cmp(&a.score));
                    v.truncate(deep_keep);
                };
                // HOLD のミノを置いた局面(来たミノが I かどうかの2通り。置いた後の HOLD は後で入れる)
                let mut held: [Option<Vec<Node>>; 2] = [None, None];
                let mut children: Vec<Node> = Vec::with_capacity(128);
                let mut sum = 0.0;
                for &piece in &candidates {
                    let has_i = piece == Piece::I || node.hold == Some(Piece::I);
                    children.clear();
                    place(node, piece, has_i, node.hold, &mut moves, &mut nodes, Some(&mut children));
                    top(&mut children);
                    if let Some(h) = node.hold.filter(|&h| h != piece) {
                        let from_hold = held[has_i as usize].get_or_insert_with(|| {
                            let mut v = Vec::with_capacity(64);
                            place(node, h, has_i, None, &mut moves, &mut nodes, Some(&mut v));
                            top(&mut v);
                            v
                        });
                        let value = weights.hold_value[piece as usize];
                        children.extend(from_hold.iter().map(|n| Node { hold: Some(piece), score: n.score + value, ..*n }));
                        top(&mut children);
                    }
                    let mut rest: Vec<Piece> = if visible.is_some() { possible.to_vec() } else { possible.iter().copied().filter(|&p| p != piece).collect() };
                    if rest.is_empty() {
                        rest = Piece::ALL.to_vec();
                    }
                    let mut best = f32::NEG_INFINITY;
                    for child in &children {
                        best = best.max(average(child, &rest, &mut moves, &mut nodes));
                    }
                    sum += lost(best);
                }
                node.score = sum / candidates.len() as f32;
                nodes
            };
            let parallel = threads > 1 && leaves.len() >= PARALLEL_MIN;
            for chunk in leaves.chunks_mut(if parallel { PARALLEL_CHUNK } else { 1 }) {
                if cancelled() {
                    return None;
                }
                nodes += if parallel { chunk.par_iter_mut().map(rescore).sum::<u64>() } else { chunk.iter_mut().map(rescore).sum() };
            }
            // 幅を広げながら何度も読む時は、狭いうちは2手目を読まない(同じ計算を繰り返さない)
            if deep > 0 && options.width >= DEEP_FROM_WIDTH {
                // 2手目まで付け直した局面だけで決める(読む手数の違う点は比べられないので、残りは候補から外す)
                leaves.sort_by(|a, b| b.score.total_cmp(&a.score));
                let mut used = vec![0u32; firsts];
                let (mut top, mut i) = (0, 0);
                while i < leaves.len() && top < deep {
                    let n = &mut used[leaves[i].first as usize];
                    *n += 1;
                    if *n <= deep_share {
                        leaves.swap(top, i);
                        top += 1;
                    }
                    i += 1;
                }
                for leaf in &mut leaves[top..] {
                    leaf.score = f32::NEG_INFINITY;
                }
                for chunk in leaves[..top].chunks_mut(if threads > 1 { PARALLEL_CHUNK } else { 1 }) {
                    if cancelled() {
                        return None;
                    }
                    nodes += if threads > 1 { chunk.par_iter_mut().map(rescore_deep).sum::<u64>() } else { chunk.iter_mut().map(rescore_deep).sum() };
                }
            }
            Some(nodes)
        };
        let possible = root.possible_next();
        let mut leaves = std::mem::take(&mut layers[last]);
        let table = next_table * options.width / DEEP_MIN_WIDTH;
        if table > 0 && root.queue.len() < VISIBLE_PIECES {
            // まだ見えていない最後の NEXT が何だった時の答えも、来うるミノごとに用意する(`Weights::next_table`)
            let mut sums = vec![0.0f32; leaves.len()];
            for &piece in &possible {
                let mut queue = root.queue.clone();
                queue.push(piece);
                let mut rest: Vec<Piece> = possible.iter().copied().filter(|&p| p != piece).collect();
                if rest.is_empty() {
                    rest = Piece::ALL.to_vec();
                }
                let mut best = vec![f32::NEG_INFINITY; leaves.len()];
                let mut children: Vec<Node> = Vec::new();
                let mut seen: HashMap<NodeKey, usize, std::hash::BuildHasherDefault<QuickHasher>> = HashMap::default();
                let parallel = threads > 1 && leaves.len() >= PARALLEL_MIN;
                let step = if parallel { PARALLEL_CHUNK } else { 1 };
                for (ci, chunk) in leaves.chunks(step).enumerate() {
                    if cancelled() {
                        return None;
                    }
                    let made: Vec<Vec<(NodeKey, Node)>> = if parallel {
                        chunk.par_iter().enumerate().map(|(i, leaf)| expand(&queue, last, ci * step + i, leaf)).collect()
                    } else {
                        chunk.iter().enumerate().map(|(i, leaf)| expand(&queue, last, ci * step + i, leaf)).collect()
                    };
                    for (key, child) in made.into_iter().flatten() {
                        nodes += 1;
                        let b = &mut best[child.parent as usize];
                        *b = b.max(child.score);
                        match seen.get(&key) {
                            Some(&i) if children[i].score >= child.score => {}
                            Some(&i) => children[i] = child,
                            None => {
                                seen.insert(key, children.len());
                                children.push(child);
                            }
                        }
                    }
                }
                for (sum, b) in sums.iter_mut().zip(best) {
                    *sum += lost(b);
                }
                if children.len() > table {
                    children.select_nth_unstable_by(table - 1, |a, b| b.score.total_cmp(&a.score));
                    children.truncate(table);
                }
                nodes += refine(&queue, &rest, &mut children)?;
                let Some(i) = best_of(&children) else { continue };
                let mut plan = vec![children[i].mv.unwrap()];
                let mut node = &leaves[children[i].parent as usize];
                for d in (1..=last).rev() {
                    plan.push(node.mv.unwrap());
                    if d > 1 {
                        node = &layers[d - 1][node.parent as usize];
                    }
                }
                plan.reverse();
                by_next.push(NextAnswer { piece, candidates: summarize(&children), plan });
            }
            for (leaf, sum) in leaves.iter_mut().zip(sums) {
                leaf.score = sum / possible.len() as f32;
            }
        } else {
            nodes += refine(&root.queue, &possible, &mut leaves)?;
        }
        layers[last] = leaves;
    }

    let candidates = summarize(&layers[last]);

    // 最善の読み筋をたどる
    let best = best_of(&layers[last])?;
    let mut plan = Vec::with_capacity(last);
    let mut i = best;
    for d in (1..=last).rev() {
        let node = &layers[d][i];
        plan.push(node.mv.unwrap());
        i = node.parent as usize;
    }
    plan.reverse();

    let leaves = layers[last]
        .iter()
        .map(|n| Leaf {
            first: layers[1][n.first as usize].mv.unwrap().placement,
            score: n.score,
            state: n.state,
            hold: n.hold,
            next: n.next,
            consumed: n.consumed,
            risen: n.risen,
            outgoing: n.outgoing,
        })
        .collect();
    Some(SearchResult { candidates, plan, nodes, depth: last, leaves, by_next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetrisai_core::{Board, Spin};

    fn run(board: Board, hold: Option<Piece>, queue: &[Piece], width: usize) -> SearchResult {
        let root = Root { state: PlayerState::new(board), hold, queue: queue.to_vec(), ..Default::default() };
        let options = SearchOptions { width, max_depth: 6, speculate: false };
        search(&root, &options, &Weights::default(), &Rules::ppt2(), &|| false).expect("手がある")
    }

    #[test]
    fn 読み筋の1手目は候補の先頭と同じ() {
        let r = run(Board::new(), None, &[Piece::T, Piece::I, Piece::O, Piece::S, Piece::Z, Piece::L], 64);
        assert_eq!(r.plan[0].placement, r.candidates[0].mv.placement);
        assert_eq!(r.plan.len(), 5, "HOLD が空なら見えているミノ − 1 手");
        assert!(r.nodes > 0);
    }

    #[test]
    fn テンプレの間は図どおりの手があれば必ず選ぶ() {
        // 【2026-11-08・ユーザー「はちみつ砲の2巡目を早々にあきらめた。序盤なので組み切って」】
        // テンプレの加点を 0 にしても(評価がほかの手を好んでも)、根の手は図どおりの手から選ぶ
        let rules = Rules::ppt2();
        let honey = crate::opening::priority_templates()[1].clone();
        let queue = [Piece::I, Piece::O, Piece::L, Piece::S, Piece::Z, Piece::T];
        assert!(honey.buildable_hard_drop(&queue, None, &rules));
        let mut weights = Weights::default();
        weights.template_piece = 0.0;
        let root = Root {
            state: PlayerState::new(Board::new()),
            queue: queue.to_vec(),
            opening: Opening::Template(honey.clone()),
            ..Default::default()
        };
        let options = SearchOptions { width: 64, max_depth: 6, speculate: false };
        let r = search(&root, &options, &weights, &rules, &|| false).expect("手がある");
        let first = r.candidates[0].mv.placement.location;
        assert!(honey.accepts(&Board::new(), &first), "{first:?}");
        assert!(r.candidates.iter().all(|c| honey.accepts(&Board::new(), &c.mv.placement.location)));
        // テンプレでなければ縛らない
        let free = Root { opening: Opening::None, ..root };
        let r = search(&free, &options, &weights, &rules, &|| false).expect("手がある");
        assert!(r.candidates.iter().any(|c| !honey.accepts(&Board::new(), &c.mv.placement.location)));
    }

    #[test]
    fn tsdの溝があればtsdを撃つ() {
        let board = Board::from_rows(&[
            "##........",
            "#...######",
            "##.#######",
        ]);
        let r = run(board, None, &[Piece::T, Piece::I, Piece::O], 128);
        let first = r.candidates[0].mv.placement;
        assert_eq!(first.location.piece, Piece::T);
        assert_eq!(first.spin, Spin::Full, "{:?}", r.candidates[0]);
    }

    #[test]
    fn テンプレのtstの壁ができる前にtを溝へ入れない() {
        // 【2026-11-14・ユーザー「くろみつ砲でIミノを入れずにTSTをしようとする挙動が見られました。悪手なので修正してください」】
        // 実機(debug_log_20261114_135512 の1P 局2 102手目)では、操作ミノ T・HOLD O・次 O I O S Z で、0列目の I より先に
        // T を TST の溝へ入れ、1行も消えない Tスピンにしていた
        let board = crate::opening::tests::kuromitsu_before_wall();
        let kuro = std::sync::Arc::new(crate::opening::all_templates().iter().find(|t| t.name == "くろみつ砲").unwrap().as_ref().clone()).narrowed(&board);
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/b2b.toml")).unwrap();
        let weights: Weights = toml::from_str(&text).unwrap();
        let root = Root {
            state: PlayerState::new(board),
            hold: Some(Piece::O),
            queue: vec![Piece::T, Piece::O, Piece::I, Piece::O, Piece::S, Piece::Z],
            opening: Opening::Template(kuro),
            ..Default::default()
        };
        for width in [8, 64, 512] {
            let options = SearchOptions { width, max_depth: 6, speculate: false };
            let r = search(&root, &options, &weights, &Rules::ppt2(), &|| false).expect("手がある");
            let mut state = root.state;
            let result = state.apply(&r.candidates[0].mv.placement, &Rules::ppt2());
            let first = r.candidates[0].mv.placement;
            assert!(
                !(first.location.piece == Piece::T && result.lines == 0 && first.spin == Spin::Full),
                "幅{width}: 消えない Tスピン {first:?}"
            );
            assert_ne!(first.location.sorted_cells(), [(6, 1), (5, 2), (6, 2), (6, 3)], "幅{width}: 壁の前に T を溝へ入れた");
            // 読み筋の中でも、消えない Tスピンは選ばない
            let mut st = root.state;
            for m in &r.plan {
                let p = m.placement;
                let res = st.apply(&p, &Rules::ppt2());
                assert!(!(p.location.piece == Piece::T && p.spin == Spin::Full && res.lines == 0), "幅{width}: 読み筋 {:?}", r.plan);
            }
        }
    }

    #[test]
    fn b2bの重みはb2bが切れていてもtsdの溝を掘りrenで崩さない() {
        // 【2026-11-14・ユーザー「C4W以外の盤面においてTSDのドネイトが出来上がっているが掘りRENで消化する癖がある」】
        // 実機(13:00 の1局目66手目)の局面。B2B が切れていると、TSD の点(1.43)が掘って穴・高さを減らす盤面の点の差より小さく、
        // T を縦に置いて単発で消し、掘り REN を選んでいた。b2b.toml の TSD の点を 8 にして TSD を選ぶようにした
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/b2b.toml")).unwrap();
        let weights: Weights = toml::from_str(&text).unwrap();
        let board = Board::from_rows(&[
            "#.........",
            "####...###",
            "#####..###",
            "####...###",
            "#####.####",
            "#########.",
            "#######.##",
            "####.#####",
            "####.#####",
            "####.#####",
            "####.#####",
            "####.#####",
        ]);
        let mut state = PlayerState::new(board);
        state.back_to_back = false;
        let root = Root {
            state,
            hold: Some(Piece::Z),
            queue: vec![Piece::T, Piece::S, Piece::L, Piece::I, Piece::J, Piece::Z],
            ..Default::default()
        };
        // 実機は思考を待たずに浅い探索(幅 8〜64)の手を使うことが多い。幅 128・256 ではまだ単発を選ぶ(点 8 は境目に近い)
        for width in [8, 64, 1024] {
            let options = SearchOptions { width, max_depth: 6, speculate: false };
            let r = search(&root, &options, &weights, &Rules::ppt2(), &|| false).expect("手がある");
            let first = r.candidates[0].mv.placement;
            assert_eq!((first.location.piece, first.spin), (Piece::T, Spin::Full), "幅{width}: {:?}", r.candidates[0]);
        }
    }

    #[test]
    fn テトリスを取れる局面ではiでテトリス() {
        let board = Board::from_rows(&["#########."; 4]);
        let r = run(board, Some(Piece::O), &[Piece::I, Piece::T, Piece::L], 128);
        let first = r.candidates[0].mv;
        let mut state = PlayerState::new(Board::from_rows(&["#########."; 4]));
        let result = state.apply(&first.placement, &Rules::ppt2());
        assert_eq!(result.lines, 4, "{first:?}");
    }

    #[test]
    fn 予告がせり上がると危ないなら相殺する() {
        // 13段の高さで、右端の井戸に I を入れればテトリス(攻撃4)。予告は8行ですぐせり上がる。
        // 消さずに積むと 13 + 8 = 21 段で負けなので、テトリスで相殺するはず
        let mut rows = vec!["#########."; 13];
        rows.insert(0, "#.........");
        let board = Board::from_rows(&rows);
        let root = Root {
            state: PlayerState::new(board),
            hold: None,
            queue: vec![Piece::I, Piece::O, Piece::O],
            incoming: vec![IncomingGarbage { lines: 8, delay: 0 }],
            ..Default::default()
        };
        let options = SearchOptions { width: 64, max_depth: 6, speculate: false };
        let r = search(&root, &options, &Weights::default(), &Rules::ppt2(), &|| false).unwrap();
        let mut state = root.state;
        let result = state.apply(&r.candidates[0].mv.placement, &Rules::ppt2());
        assert_eq!(result.lines, 4, "{:?}", r.candidates[0]);
    }

    #[test]
    fn 消去の演出の間に届く予告を読みに入れる() {
        // 右端の井戸に I を入れると4列消し(攻撃4)。6行が3手後(約0.75秒)に届く: 演出(0.77秒)の間なので、残りの2行が上がる
        let rules = Rules::ppt2();
        let board = Board::from_rows(&["#.........", "#########.", "#########.", "#########.", "#########."]);
        let state = PlayerState::new(board);
        let spawn = rules.spawn();
        let mut moves = Vec::new();
        generate_into(&board, Piece::I, spawn, &mut moves);
        let (tetris, result) = moves
            .iter()
            .map(|m| (m, { let mut s = state; s.apply(&m.placement, &rules) }))
            .find(|(_, r)| r.lines == 4)
            .unwrap();
        assert_eq!(hand_ticks(tetris, &result), (0, 3));
        let incoming = [IncomingGarbage { lines: 6, delay: 3 }];
        assert_eq!(garbage_after(&incoming, 6, (0, 0), 0, &result, &rules), (4, 0), "以前の数え方では、残りはまだ飛んでいる");
        assert_eq!(garbage_after(&incoming, 6, (0, 0), 3, &result, &rules), (6, 2), "演出の間に届いて上がる");
        // 消さない手は余分な時間を使わない
        let flat = moves.iter().find(|m| m.soft_drop_sections == 0 && { let mut s = state; s.apply(&m.placement, &rules).lines == 0 }).unwrap();
        assert_eq!(hand_ticks(flat, &ClearResult::default()), (0, 0));
        // パフェには演出が無い
        let pc = ClearResult { lines: 4, perfect_clear: true, ..Default::default() };
        assert_eq!(hand_ticks(tetris, &pc).1, 0);
    }

    #[test]
    fn 予告の相殺とせり上がりの計算() {
        let rules = Rules::ppt2();
        let incoming = [IncomingGarbage { lines: 3, delay: 0 }, IncomingGarbage { lines: 2, delay: 2 }];
        let clear = ClearResult { lines: 2, attack: 4, ..Default::default() };
        let none = ClearResult::default();
        // 攻撃4で古いほうから4行を相殺(残りの1行はまだ待ち時間の中)
        assert_eq!(garbage_after(&incoming, 5, (0, 0), 0, &clear, &rules), (4, 0));
        // 攻撃の無い消去(REN の始め)でも、待ち時間の過ぎた予告はせり上がる(ぷよテト2)
        let single = ClearResult { lines: 1, attack: 0, ..Default::default() };
        assert!(rules.garbage.rise_on_clear);
        assert_eq!(garbage_after(&incoming, 5, (0, 0), 0, &single, &rules), (3, 3));
        let mut old = rules.clone();
        old.garbage.rise_on_clear = false;
        assert_eq!(garbage_after(&incoming, 5, (0, 0), 0, &single, &old), (0, 0));
        // 消さない手: 1手目(depth 0)では待ち時間0の3行だけせり上がる
        assert_eq!(garbage_after(&incoming, 5, (0, 0), 0, &none, &rules), (3, 3));
        // 3手目(depth 2)なら残りの2行もせり上がる
        assert_eq!(garbage_after(&incoming, 5, (3, 3), 2, &none, &rules), (5, 5));
        // ぷよテト2 は1回の固定で予告の全部がせり上がる(2026-11-08・実機ログで 10行・11行が1手でせり上がった)
        assert_eq!(rules.garbage.max_rise_per_piece, 0);
        let big = [IncomingGarbage { lines: 10, delay: 0 }];
        assert_eq!(garbage_after(&big, 10, (0, 0), 0, &none, &rules), (10, 10));
        // 上限のある規則なら、その行数まで
        let mut capped = rules.clone();
        capped.garbage.max_rise_per_piece = 7;
        assert_eq!(garbage_after(&big, 10, (0, 0), 0, &none, &capped), (7, 7));
        assert_eq!(garbage_after(&big, 10, (7, 7), 1, &none, &capped), (10, 10));
    }

    #[test]
    fn テンプレの手をパフェまで見通して選ぶ() {
        use Piece::*;
        // 【2026-12-15・ユーザー「2巡目以降を直す」】くろみつ砲の途中で、見通して選んだ手も図どおりの手で、同じ局面なら同じ手
        let rules = Rules::ppt2();
        let kuro = crate::opening::all_templates().iter().find(|t| t.name == "くろみつ砲").unwrap().clone();
        let mut root = Root { queue: vec![Z, I, L, S, O, J], bag: vec![T], opening: Opening::Template(kuro), ..Default::default() };
        let weights = Weights { td_plan: 8, ..Default::default() };
        let options = SearchOptions { width: 16, max_depth: 6, speculate: false };
        for next in [T, S, I, O, L, J] {
            let Opening::Template(t) = root.opening.clone() else { unreachable!() };
            let first = search(&root, &options, &weights, &rules, &|| false).unwrap().candidates[0].mv.placement;
            let again = search(&root, &options, &weights, &rules, &|| false).unwrap().candidates[0].mv.placement;
            assert_eq!(first, again);
            assert!(t.accepts(&root.state.board, &first.location), "{first:?}");
            assert!(root.play(&first, &rules));
            root.push_piece(next);
            root.opening = Opening::Template(t.follow(&root.state.board, 0).expect("図の途中"));
        }
    }

    #[test]
    fn 中断できる() {
        let root = Root { queue: vec![Piece::T, Piece::I], ..Default::default() };
        let options = SearchOptions { width: 64, max_depth: 6, speculate: false };
        assert!(search(&root, &options, &Weights::default(), &Rules::ppt2(), &|| true).is_none());
    }

    #[test]
    fn 予測の1手を読んでも1手目は候補の先頭と同じ() {
        let root = Root {
            queue: vec![Piece::T, Piece::I, Piece::O],
            bag: vec![Piece::S, Piece::Z],
            ..Default::default()
        };
        let options = SearchOptions { width: 32, max_depth: 6, speculate: true };
        let r = search(&root, &options, &Weights::default(), &Rules::ppt2(), &|| false).unwrap();
        assert_eq!(r.plan[0].placement, r.candidates[0].mv.placement);
    }

    #[test]
    fn 最上位の予測は専用の重みに切り替わっても続く() {
        let rules = Rules::ppt2();
        let part = || Some(Box::new(Weights::default()));
        let weights = |speculate: bool| Weights { speculate, counter: part(), c4w_open: part(), ..Weights::default() };
        let root = Root { queue: vec![Piece::T, Piece::I, Piece::O], bag: vec![Piece::S, Piece::Z], ..Default::default() };
        let nodes = |root: &Root, flag: bool, weight: bool| {
            let options = SearchOptions { width: 32, max_depth: 6, speculate: flag };
            search(root, &options, &weights(weight), &rules, &|| false).unwrap().nodes
        };
        let counter = Root { strategy: crate::strategy::Strategy::Counter, ..root.clone() };
        let c4w = Root { c4w_open: true, ..root.clone() };
        for (name, root) in [("ふつう", &root), ("迎え撃ち", &counter), ("C4W を組む間", &c4w)] {
            assert!(nodes(root, false, true) > nodes(root, false, false), "{name}: 予測の分だけ多く読む");
            assert_eq!(nodes(root, false, true), nodes(root, true, false), "{name}: 起動の引数で入れた時と同じ");
        }
    }

    #[test]
    fn 高くて危ない時だけ専用の重みで考える() {
        // 【2026-12-24】`Weights::danger` は「自分の高さ + 予告」が `danger_height` 以上で、中あけが4行より少ない時だけ使う
        let rules = Rules::ppt2();
        let danger = Weights { holes: -20.0, height: -3.0, ..Weights::default() };
        let usual = Weights { danger_height: 14, ..Weights::default() };
        let split = Weights { danger: Some(Box::new(danger.clone())), ..usual.clone() };
        // 右端だけを空けた高さ `h` の盤面と、中央4列を空けた(C4W の)高さ `h` の盤面
        let flat = |h: u32| Board { cols: std::array::from_fn(|x| if x == 9 { 0 } else { (1u64 << h) - 1 }) };
        let center = |h: u32| Board { cols: std::array::from_fn(|x| if (3..7).contains(&x) { 0b1 } else { (1u64 << h) - 1 }) };
        let root = |board: Board, coming: u32| Root {
            state: PlayerState::new(board),
            queue: vec![Piece::T, Piece::S, Piece::O],
            bag: vec![Piece::Z, Piece::L, Piece::J, Piece::I],
            incoming: if coming > 0 { vec![IncomingGarbage { lines: coming, delay: 1 }] } else { Vec::new() },
            ..Default::default()
        };
        let scores = |root: &Root, w: &Weights| {
            let r = search(root, &SearchOptions { width: 16, max_depth: 6, speculate: false }, w, &rules, &|| false).expect("手がある");
            r.candidates.iter().map(|c| (c.mv.placement, c.score)).collect::<Vec<_>>()
        };
        for (name, root, used) in [
            ("低い", root(flat(8), 0), false),
            ("境目の1段下", root(flat(13), 0), false),
            ("高い", root(flat(14), 0), true),
            ("予告を足すと高い", root(flat(8), 6), true),
            ("高いが C4W を組んでいる", root(center(14), 0), false),
        ] {
            assert_ne!(scores(&root, &danger), scores(&root, &usual), "{name}: 重みで点が変わる局面で比べる");
            assert_eq!(scores(&root, &split), scores(&root, if used { &danger } else { &usual }), "{name}");
        }
    }

    #[test]
    fn 何スレッドで読んでも同じ手と同じ点になる() {
        rayon::ThreadPoolBuilder::new().num_threads(4).build_global().ok();
        let rules = Rules::ppt2();
        let mut root = Root { queue: vec![Piece::T, Piece::I, Piece::O, Piece::L], bag: vec![Piece::S, Piece::Z, Piece::J], ..Default::default() };
        for (x, h) in [3, 3, 0, 4, 4, 5, 2, 2, 3, 3].into_iter().enumerate() {
            root.state.board.cols[x] = (1u64 << h) - 1;
        }
        let run = |threads: usize, weights: &Weights| {
            set_search_threads(threads);
            let r = search(&root, &SearchOptions { width: 64, max_depth: 6, speculate: false }, weights, &rules, &|| false).unwrap();
            (r.nodes, r.candidates.iter().map(|c| (c.mv.placement, c.score)).collect::<Vec<_>>(), r.plan.iter().map(|m| m.placement).collect::<Vec<_>>())
        };
        for (deep, table) in [(0, 0), (8, 0), (0, 32), (4, 16)] {
            let weights = Weights { speculate: true, next_table: table, speculate_deep: deep, speculate_keep: 2, ..Weights::default() };
            let (one, many) = (run(1, &weights), run(4, &weights));
            set_search_threads(1);
            assert_eq!(one, many, "2手先まで読む局面 {deep}・ミノごとの用意 {table}");
        }
    }

    #[test]
    fn 一手しか置けない局面でも先を読んで落ちない() {
        // 【2026-12-24】負ける寸前(次のミノが出られない)で1手目しか読めない時に、先のミノの予測が配列の外を見て落ちた
        let rules = Rules::ppt2();
        // 見えているミノが操作中の1個だけなら、読めるのは1手目だけ
        let root = Root { queue: vec![Piece::T], bag: vec![Piece::S, Piece::Z, Piece::I], ..Default::default() };
        for (deep, table) in [(0, 0), (8, 0), (0, 32), (8, 32)] {
            let weights = Weights { speculate: true, next_table: table, speculate_deep: deep, speculate_keep: 2, speculate_share: 2, ..Weights::default() };
            let r = search(&root, &SearchOptions { width: 64, max_depth: 6, speculate: false }, &weights, &rules, &|| false).expect("置き場所がある");
            assert!(r.depth == 1 && !r.candidates.is_empty(), "予測2手 {deep}・ミノごとの用意 {table}");
        }
    }

    #[test]
    fn 用意しておいた答えは最後のミノを見て読んだ時と同じ() {
        // 【2026-12-24】最後の NEXT が届く前に、来うるミノごとの答えを用意しておく(`Weights::next_table`)。
        // 幅と同じ数の局面を残せば、そのミノを見てから同じ幅で読んだ時と同じ手になる
        let rules = Rules::ppt2();
        let board = Board::from_rows(&[
            "#.........",
            "###...##..",
            "####.####.",
            "#########.",
            "#########.",
        ]);
        let root = Root {
            state: PlayerState::new(board),
            hold: Some(Piece::L),
            queue: vec![Piece::T, Piece::S, Piece::I, Piece::O, Piece::J],
            bag: vec![Piece::Z, Piece::L, Piece::T],
            ..Default::default()
        };
        let weights = Weights { speculate: true, next_table: 64, ..Weights::default() };
        let options = SearchOptions { width: 64, max_depth: 6, speculate: false };
        let before = search(&root, &options, &weights, &rules, &|| false).expect("手がある");
        assert_eq!(before.by_next.len(), 3, "来うるミノは3種類");
        for piece in [Piece::Z, Piece::L, Piece::T] {
            let mut known = root.clone();
            known.push_piece(piece);
            let seen = search(&known, &options, &weights, &rules, &|| false).expect("手がある");
            assert!(seen.by_next.is_empty(), "全部見えている時は用意しない");
            let mut quick = before.clone();
            assert!(quick.apply_next(piece));
            assert_eq!(quick.candidates[0].mv.placement, seen.candidates[0].mv.placement, "{piece:?}");
            assert!((quick.candidates[0].score - seen.candidates[0].score).abs() < 1e-3, "{piece:?}");
            assert_eq!(quick.plan.len(), 6, "{piece:?}: 最後のミノまでの読み筋");
            assert_eq!(quick.plan[0].placement, quick.candidates[0].mv.placement);
            assert!(!quick.apply_next(piece), "使えるのは1回だけ");
        }
        assert!(!before.clone().apply_next(Piece::S), "来ないはずのミノの用意は無い");
    }

    #[test]
    fn 重みに幅の上限があればその幅で読む() {
        let rules = Rules::ppt2();
        let root = Root { state: PlayerState::new(Board::from_rows(&["##..######", "###.######"])), queue: vec![Piece::T, Piece::I, Piece::O, Piece::S, Piece::L, Piece::J], ..Default::default() };
        let run = |cap: u32, width: usize| {
            let weights = Weights { speculate: true, speculate_deep: 8, speculate_keep: 2, width_cap: cap, ..Weights::default() };
            let r = search(&root, &SearchOptions { width, max_depth: 6, speculate: true }, &weights, &rules, &mut || false).unwrap();
            (r.nodes, r.candidates.iter().map(|c| (c.mv.placement, c.score.to_bits())).collect::<Vec<_>>())
        };
        assert_eq!(run(32, 128), run(0, 32), "広い幅を渡しても上限の幅で読む");
        assert_eq!(run(32, 16), run(0, 16), "上限より狭ければそのまま");
        assert_ne!(run(0, 128).0, run(0, 32).0);
    }

    #[test]
    fn 二手先まで予測すると読んだ局面だけから選ぶ() {
        let rules = Rules::ppt2();
        let mut root = Root { queue: vec![Piece::T, Piece::I, Piece::O], hold: Some(Piece::L), bag: vec![Piece::S, Piece::Z, Piece::J], ..Default::default() };
        for (x, h) in [3, 3, 0, 4, 4, 5, 2, 2, 3, 3].into_iter().enumerate() {
            root.state.board.cols[x] = (1u64 << h) - 1;
        }
        let run = |width: usize, deep: u32, share: u32| {
            let weights = Weights { speculate: true, speculate_deep: deep, speculate_keep: 2, speculate_share: share, ..Weights::default() };
            search(&root, &SearchOptions { width, max_depth: 6, speculate: false }, &weights, &rules, &|| false).unwrap()
        };
        let (one, two) = (run(64, 0, 0), run(64, 6, 0));
        assert!(two.nodes > one.nodes, "2手目の分だけ多く読む");
        assert_eq!(two.leaves.iter().filter(|l| l.score.is_finite()).count(), 6, "付け直した局面だけが残る");
        assert_eq!(two.plan[0].placement, two.candidates[0].mv.placement);
        // 1手目ごとに分けると、選べる1手目が増える
        let spread = run(64, 6, 1);
        assert_eq!(spread.candidates.len(), 6);
        assert!(two.candidates.len() < 6, "分けないと同じ1手目に偏る");
        // 2手目を読む局面の数は幅に比例する。幅16までは読まない
        assert_eq!(run(32, 6, 0).leaves.iter().filter(|l| l.score.is_finite()).count(), 3);
        assert_eq!(run(16, 6, 0).nodes, run(16, 0, 0).nodes);
    }

    #[test]
    fn 袋の残りの更新() {
        let mut root = Root { bag: vec![Piece::S], ..Default::default() };
        root.push_piece(Piece::S);
        assert!(root.bag.is_empty(), "袋を使い切った");
        assert_eq!(root.possible_next().len(), 7, "次は新しい袋");
        root.push_piece(Piece::T);
        assert_eq!(root.bag.len(), 6);
    }
}

/// 根の手を図どおりの手に絞る段階か(`on_template` は 1 + 撃った回数)。
/// 【2026-11-08】以前は最初の消去(TST)まで(消えた後も縛ると TST→TSD が 43% → 39% に減った)。それは後のミノの置き場を
/// 見ずに縛っていたためで、先のミノまで試して選ぶ(`template_allowed`)ようにしてからは、テンプレの終わりまで縛る方が
/// TSD・パフェまで届く(2026-11-11、`td_solo_probe`)。環境変数 TD_RESTRICT_CLEARS(比べる時用)で何回撃つまで縛るかを変えられる。
fn template_restricted(on_template: u8) -> bool {
    static LIMIT: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let limit = *LIMIT.get_or_init(|| std::env::var("TD_RESTRICT_CLEARS").ok().and_then(|s| s.parse().ok()).unwrap_or(crate::opening::TEMPLATE_CLEARS as u8));
    (1..=limit).contains(&on_template)
}

/// テンプレの間に根で選んでよい手(空なら縛らない)。
/// 図どおりの手(1巡目は T 以外のソフトドロップなしで、置いた後もソフトドロップなしで1巡目を組み続けられる手)が複数あれば、
/// 見えているミノ(と袋の残り)の後に見えていない先のミノをランダムに足した `continue_samples` 通りで、図どおりに置き続けられる
/// 割合を試し、「置き続けられる割合 + `hard_bonus` × T 以外をハードドロップだけで置き続けられる割合」が一番高い手に絞る。
///
/// 【2026-11-11・ユーザー「TDテンプレについてさらに最適化を追究したい。2巡目でもソフトドロップしないのが好ましい。
/// パフェができる確率が高いものを用いたい」】以前は今のミノを図に置けるかしか見ず、HOLD の使い方を誤って後のミノの置き場が
/// 無くなりテンプレが終わっていた(ミノ順を全部知っていれば 皐月積みは TSD まで 92% 届くのに、探索では 4%)。
fn template_allowed(
    t: &std::sync::Arc<crate::opening::Template>,
    root: &Root,
    board: &Board,
    options: &[(Piece, Option<Piece>, usize)],
    spawn: tetrisai_core::Spawn,
    spawn_margin: u32,
    plan: u32,
    free_pc: bool,
    rules: &Rules,
) -> Vec<tetrisai_core::Placement> {
    let mut moves = Vec::with_capacity(64);
    // (手, 置いた後の HOLD, 次の位置)
    let mut accepted: Vec<(tetrisai_core::Move, Option<Piece>, usize)> = Vec::new();
    for &(piece, hold, next) in options {
        generate_safe(board, piece, spawn, spawn_margin, &mut moves);
        for mv in &moves {
            // 1巡目(盤面が28マスに満たない間)は T 以外のソフトドロップを使わない(どの段階でも)
            if t.accepts(board, &mv.placement.location) && !first_stage_soft(1 + t.clears as u8, board, mv) {
                accepted.push((*mv, hold, next));
            }
        }
    }
    // TSD の後は、図に無い置き方も含めてパフェの見込みが一番高い手にする(`Weights::td_free_pc`)。同じ局面なら前の結果を使う
    if free_pc && t.clears >= 2 {
        type PcKey = (Board, Vec<Piece>, Option<Piece>, Vec<Piece>);
        thread_local! {
            static PC: std::cell::RefCell<Option<(PcKey, Option<tetrisai_core::Placement>)>> = const { std::cell::RefCell::new(None) };
        }
        let key: PcKey = (*board, root.queue.clone(), root.hold, root.bag.clone());
        let hit = PC.with(|c| c.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, v)| *v));
        let found = hit.unwrap_or_else(|| {
            let found = crate::opening::pc_best(root, rules, 40).filter(|(_, p)| *p > 0.0).and_then(|(loc, _)| {
                options.iter().find_map(|&(piece, ..)| {
                    generate_safe(board, piece, spawn, spawn_margin, &mut moves);
                    moves.iter().find(|m| m.placement.location.sorted_cells() == loc.sorted_cells() && piece == loc.piece).map(|m| m.placement)
                })
            });
            PC.with(|c| *c.borrow_mut() = Some((key, found)));
            found
        });
        if let Some(p) = found {
            return vec![p];
        }
    }
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    // 1巡目は、置いた後もソフトドロップなしで1巡目を組み続けられる手だけ(無ければ縛らない)
    if t.clears == 0 && cells < 24 {
        accepted.retain(|(mv, hold, next)| first_stage_continues(t, root, board, mv, *hold, *next, rules));
        if accepted.is_empty() {
            return Vec::new();
        }
    }
    let samples = continue_samples();
    if accepted.len() <= 1 || samples == 0 {
        return accepted.iter().map(|(mv, ..)| mv.placement).collect();
    }
    // bot は同じ局面を幅を広げながら読み直すので、直前と同じ局面なら前の結果を使う
    type Key = (Board, Vec<Piece>, Option<Piece>, Vec<Piece>, String, u32, u32);
    thread_local! {
        static LAST: std::cell::RefCell<Option<(Key, Vec<tetrisai_core::Placement>)>> = const { std::cell::RefCell::new(None) };
    }
    let key: Key = (*board, root.queue.clone(), root.hold, root.bag.clone(), t.name.clone(), t.clears, t.rise);
    if let Some(hit) = LAST.with(|l| l.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return hit;
    }
    // 候補が複数あれば、見えていない先のミノまで試した割合で点数を付け、一番高い手だけにする
    let rate = |mv: &tetrisai_core::Move, hold: Option<Piece>, next: usize, hard: bool| {
        let mut s = tetrisai_core::PlayerState::new(*board);
        let r = s.apply(&mv.placement, rules);
        let tsd = r.spin == tetrisai_core::Spin::Full && r.lines >= 2;
        // TST を撃った後(1回撃った後)は、TSD を撃つまでのパフェを組めたとみなさない
        let need_tsd = !t.pc_after_tst && ((t.clears == 0 && r.spin == tetrisai_core::Spin::Full && r.lines == 3) || (tsd_pending(t) && !tsd));
        if r.perfect_clear {
            return if tsd_pending(t) && !tsd { 0.0 } else { 1.0 };
        }
        match t.follow(&s.board, r.lines) {
            Some(nt) => {
                nt.continue_rate(&s.board, root.queue.get(next..).unwrap_or(&[]), hold, &root.bag, rules, samples, hard, need_tsd)
            }
            None => 0.0,
        }
    };
    let bonus = hard_bonus();
    // TSD・パフェまで届く見込みで選ぶ(`Weights::td_plan`)。どの手も見込みが無ければ、今までの選び方にする
    if plan > 0 {
        let after: Vec<_> = accepted
            .iter()
            .map(|(mv, hold, next)| {
                let mut s = tetrisai_core::PlayerState::new(*board);
                let r = s.apply(&mv.placement, rules);
                let spin = r.spin == tetrisai_core::Spin::Full && r.lines >= 2;
                let stage = match t.clears {
                    0 if spin && r.lines == 3 => 1,
                    0 => 0,
                    1 if spin => 2,
                    1 => 1,
                    _ => 2,
                };
                let dead = (r.lines > 0 && stage == 0) || (r.perfect_clear && stage < 2);
                (r.perfect_clear && stage == 2, (!dead).then(|| t.follow(&s.board, r.lines)).flatten(), s.board, *hold, *next, stage)
            })
            .collect();
        let live: Vec<_> = after
            .iter()
            .filter_map(|(_, nt, b, hold, next, stage)| nt.clone().map(|nt| (nt.narrowed(b), *b, *hold, root.queue.get(*next..).unwrap_or(&[]), *stage)))
            .collect();
        let mut got = crate::opening::plan_scores(&live, &root.bag, rules, plan, bonus).into_iter();
        let scores: Vec<f32> = after
            .iter()
            .map(|(pc, nt, _, _, _, stage)| {
                let v = if nt.is_some() { got.next().unwrap_or(0.0) } else { 0.0 };
                if *pc { 15.0 * (1.0 + bonus) } else if *stage == 2 { v.max(5.0) } else { v }
            })
            .collect();
        let best = scores.iter().copied().fold(f32::MIN, f32::max);
        // TSD の後はどの手も 5 点以上なので、パフェの見込みがある時だけ
        if best > if t.clears >= 2 { 5.0 * (1.0 + bonus) + 1e-3 } else { 1e-3 } {
            let chosen: Vec<tetrisai_core::Placement> =
                accepted.iter().zip(&scores).filter(|&(_, &sc)| sc >= best - 1e-4).map(|((mv, ..), _)| mv.placement).collect();
            LAST.with(|l| *l.borrow_mut() = Some((key, chosen.clone())));
            return chosen;
        }
    }
    let scores: Vec<f32> = accepted
        .iter()
        .map(|(mv, hold, next)| {
            let is_hard = mv.placement.location.piece == Piece::T || mv.soft_drop_sections == 0;
            let h = if is_hard && bonus > 0.0 { rate(mv, *hold, *next, true) } else { 0.0 };
            rate(mv, *hold, *next, false) + bonus * h
        })
        .collect();
    let best = scores.iter().copied().fold(f32::MIN, f32::max);
    let chosen: Vec<tetrisai_core::Placement> =
        accepted.iter().zip(&scores).filter(|&(_, &sc)| sc >= best - 1e-6).map(|((mv, ..), _)| mv.placement).collect();
    LAST.with(|l| *l.borrow_mut() = Some((key, chosen.clone())));
    chosen
}

/// テンプレで TST を撃った後、TSD をまだ撃っていないか(1回だけ撃った後とみなす)。この間は TSD を撃たずにパフェにする
/// 道筋を選ばない(`template_allowed` の点数で 0、図に無いパフェも撃たない)。TSD の道筋が見込めない時(点数がすべて 0)だけ
/// TST→パフェになりうる。
///
/// 【2026-11-11・ユーザー「止める方法を調べて」(TSD を飛ばすパフェ)】実機 debug_log_20261111_204212 の10局中3局と、1人で
/// 組ませた時の 14〜45% が、TST の後に TSD を撃たずパフェになっていた(TST 6行 + パフェ 10行。TSD の約5行が抜ける)。
/// TBA の図に、TSD の溝を T 以外のミノで埋めて行を消す「3巡目 - パフェ狙い」の図(はちみつ砲など)があり、探索はパフェを高く
/// 見るのでその図を選んでいた。
///
/// 【2026-11-13】TST→パフェを狙うテンプレ(`Template::pc_after_tst`)は除く。
fn tsd_pending(t: &crate::opening::Template) -> bool {
    t.clears == 1 && !t.pc_after_tst
}

/// 点数の、T 以外をハードドロップで置き続けられる割合の重み(環境変数 TD_HARD_BONUS で変えられる。比べる時用)。
/// 【2026-11-11】`td_solo_probe`(1人で300局)で 0・0.3・1 を比べ、パフェまで届く割合は誤差の範囲で、0.3 は 0 より2巡目に
/// ソフトドロップを使う局が減った(はちみつ砲 49%→33%、迷走砲 39%→28%)。1 は 0.3 と差なし
fn hard_bonus() -> f32 {
    static B: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *B.get_or_init(|| std::env::var("TD_HARD_BONUS").ok().and_then(|s| s.parse().ok()).unwrap_or(0.3))
}

/// `template_allowed` で先のミノを試す数(環境変数 TD_SAMPLES で変えられる。比べる時用)。
fn continue_samples() -> u32 {
    static N: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("TD_SAMPLES").ok().and_then(|s| s.parse().ok()).unwrap_or(8))
}

/// テンプレの1巡目(まだ1回も消しておらず、盤面が7個分の28マスに満たない)の手で、ソフトドロップを使う手か(T は除く)。
/// 図どおりとみなさない。
/// 【2026-11-11・ユーザー「TDテンプレの中で1巡目にソフトドロップが不要になるものを選ぶ」】図のマスへの置き方でも、置く順によっては
/// 張り出しの下へソフトドロップで入れることになる。ハードドロップで入る順で組む。2巡目(TST の形を作る所)は差し込みが要る図が
/// あるので縛らない(縛ると TST まで届く割合が 81% → 63% に下がった)。
fn first_stage_soft(on_template: u8, board: &Board, mv: &tetrisai_core::Move) -> bool {
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    on_template == 1 && cells < 28 && mv.soft_drop_sections > 0 && mv.placement.location.piece != Piece::T
}

/// テンプレの1巡目(盤面が28マスに満たない)の根の手で、置いた後も分かっているミノ(NEXT と袋の残り)でソフトドロップなしに
/// 組み続けられるか(1巡目でなければ true)。選ぶ時に確かめた「ソフトドロップなしで組める順」に沿って置くため(2026-11-11)。
/// これが無いと、今のミノはハードドロップで置けても後のミノで差し込みが要る順に入り、図から外れた(TST まで 81% → 71%)。
fn first_stage_continues(
    t: &crate::opening::Template,
    root: &Root,
    board: &Board,
    mv: &tetrisai_core::Move,
    hold: Option<Piece>,
    next: usize,
    rules: &Rules,
) -> bool {
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    if t.clears > 0 || cells >= 24 {
        return true; // 1巡目の最後の1個か、1巡目の後
    }
    let mut after = *board;
    after.place(&mv.placement.location);
    t.continues_hard_drop(&after, root.queue.get(next..).unwrap_or(&[]), hold, &root.bag, rules)
}
