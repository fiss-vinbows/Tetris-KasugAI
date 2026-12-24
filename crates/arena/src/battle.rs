//! 対戦のルール: 1人分の状態(盤面・ミノ・HOLD・攻撃ゲージ・予告)と、1手置いたときの処理。
//!
//! おじゃまの流れ(ぷよテト2。細かい値は config/rules/ppt2.toml の [garbage]):
//! 1. ラインを消すと攻撃が生まれる。まず自分への予告を古いものから打ち消す(相殺)
//! 2. 残った攻撃は攻撃ゲージにためる。REN が途切れた(ラインを消さない手を置いた)時点で相手へ送る
//! 3. 送られた攻撃は相手の予告に入り、時間ありの対局は固定から `delay_ms`(ms。相殺した残りは遅く、パフェは早い)、時間なしは `delay_pieces` 手
//!    待ってから、相手がラインを消さない手を置いたときにせり上がる(1手あたり `max_rise_per_piece` 行まで)
//!
//! 置く手は bot の提案をそのまま信じず、こちらの手の生成で届くか確かめる(届かなければ反則負け)。
//! Tスピンかどうかもこちらの判定を使う。

use std::collections::VecDeque;

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use tetrisai_core::board::WIDTH;
use tetrisai_core::{generate, Piece, Placement, PlayerState, Rules, Spin};

/// NEXT の数(ぷよテト2 は5個)。
pub const NEXT_COUNT: usize = 5;
/// 置いたミノが全部この高さ以上なら負け(可視20行より上で固定した)。
const LOCK_OUT_Y: i8 = 20;

/// 7種1巡(袋)のミノ列。両者に同じ列を配る。
pub struct PieceSequence {
    rng: StdRng,
    pieces: Vec<Piece>,
}

impl PieceSequence {
    pub fn new(seed: u64) -> Self {
        PieceSequence { rng: StdRng::seed_from_u64(seed), pieces: Vec::new() }
    }

    pub fn get(&mut self, i: usize) -> Piece {
        while self.pieces.len() <= i {
            let mut bag = Piece::ALL;
            bag.shuffle(&mut self.rng);
            self.pieces.extend(bag);
        }
        self.pieces[i]
    }
}

/// 予告の1件(相手の1回の攻撃)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub lines: u32,
    pub hole: usize,
    /// あと何手でせり上がれるようになるか。`arrive_ms` がある時は、bot に伝えるための見込み(`Player::set_clock`)
    pub delay: u32,
    /// 時間ありの対局で、せり上がれるようになる時刻(ms)。無ければ `delay` の手数で数える
    pub arrive_ms: Option<u32>,
    /// 時間ありの対局で、相手がその手を固定した時刻(ms)
    pub sent_ms: Option<u32>,
    /// 相殺した残りで、遅れて届く攻撃か(`GarbageRules::cancel_delay_ms`)
    pub cut: bool,
}

impl Incoming {
    /// 受け手が時刻 `locked`(ms)に固定した手で、この攻撃を相殺する。受け手の攻撃の残りが遅れて届くなら true。
    ///
    /// 【2026-12-24・実機231局の両側のログ】自分への予告がある時に消すと、攻撃は約0.4秒後に予告に届いて相殺し、残りが相手へ飛ぶ。
    /// その0.4秒の間の攻撃は、まだ相手へは飛んでいない。だから、相殺の途中の攻撃だけを消した手の残りは遅れない
    /// (せり上がりの行数と時刻が合う手は、相殺した残りを必ず遅らせると 91.6%、こうすると 94.5%)
    fn cancelled_at(&mut self, locked: u32, rules: &Rules) -> bool {
        let delay = rules.garbage.cancel_delay_ms;
        let (Some(sent), Some(arrive)) = (self.sent_ms, self.arrive_ms) else { return true };
        if sent > locked {
            // 相手がこれから固定する手(手を決めた順に進めるため、先に予告に入っている)。その時には受け手の攻撃が
            // もう飛んでいるので、遅れるのは相手の残りの方
            if !self.cut {
                (self.cut, self.arrive_ms) = (true, Some(arrive + delay));
            }
            return false;
        }
        !(self.cut && locked < sent + delay)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    /// 置ける手が無い(出現位置がふさがった)
    NoMove,
    /// 置ける手があるのに bot が手を返さなかった
    BotGaveUp,
    /// bot の手がこちらの手の生成で届かない
    IllegalMove,
    /// 可視範囲より上で固定した
    LockOut,
    /// おじゃまで上端からあふれた
    GarbageOverflow,
}

/// 1人分の成績。
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub pieces: u32,
    /// 生まれた攻撃の合計(相殺に使った分を含む)
    pub attack: u32,
    /// 相殺に使った行数
    pub cancelled: u32,
    /// 実際に相手へ送った行数
    pub sent: u32,
    /// せり上がったおじゃまの行数
    pub received: u32,
    pub lines: u32,
    pub tetrises: u32,
    pub tspin_singles: u32,
    pub tspin_doubles: u32,
    pub tspin_triples: u32,
    /// インペリアルクロス(十字の穴)に T を入れた TSD(2026-12-03・打ち方の実験)
    pub cross_tsds: u32,
    pub tspin_minis: u32,
    pub perfect_clears: u32,
    pub back_to_backs: u32,
    pub max_ren: u32,
    /// ソフトドロップが必要だった手の数
    pub soft_drop_moves: u32,
    /// 中あけの行数(REN の見込み)の最大(積み込み量)
    pub peak_well_rows: u32,
    /// 中あけが4行以上ある状態で最初に消した手の番号と、その時の行数(0 なら撃っていない)
    pub first_fire_piece: u32,
    pub first_fire_rows: u32,
    /// TSD のうち、予告があった時の数 / 予告が無く盤面が8以下だった時の数(ため込みの確認用)
    pub tsd_with_incoming: u32,
    pub tsd_low_quiet: u32,
    /// そのうち Tスピン(TSS・TSD・TST)でない手の数(2026-11-03)
    pub soft_drop_non_spin: u32,
    /// ラインを消した手の数(実機ではライン消去の演出 約0.7秒を待つ。2026-11-01 全自動の速さの比較用)
    pub clear_moves: u32,
    /// B2B が続いていたのに、普通の消去で切った回数(2026-11-05)
    pub b2b_breaks: u32,
    /// そのうち REN の途中(前の手でも消していた)で切った回数
    pub b2b_breaks_in_ren: u32,
    /// そのうち1列消しで切った回数
    pub b2b_breaks_single: u32,
    /// REN の始まり(または単独)の、Tスピンでない1〜3段消しの数(段数ごと)。
    /// 【2026-12-24・ユーザー「単発の多用と TSD ドネイトをただの2段消しにする悪癖が多い」】癖が減ったかを数えるため
    pub plain_starts: [u32; 3],
    /// T を置いた手の数 / そのうち TSD・TST を撃った手の数
    pub t_moves: u32,
    pub t_fired: u32,
    /// 中あけの REN を2行以上撃てる形で置いた手の数(C4W を組んでいる・撃っている間の目安)
    pub well_moves: u32,
    /// 壁の上を通れず、別の場所に落ちた手の数(`Player::block_margin`。2026-11-07)
    pub blocked: u32,
    /// おじゃまがある時に置いた手の数 / そのうち一番近いおじゃまの穴がふさがっていた手の数 / 10手以上ふさがったままだった回数
    /// (2026-11-22。実機ログと同じ数え方)
    pub garbage_moves: u32,
    pub covered_moves: u32,
    pub long_covers: u32,
    /// 今ふさがったまま続いている手数
    pub cover_run: u32,
    /// 途中の HOLD(`GameConfig::midhold`。2026-12-05): ソフトドロップの手を落としている間を待った回数 /
    /// その間に予告が増えた回数 / HOLD して別のミノに切り替えた回数
    pub midhold_windows: u32,
    pub midhold_changed: u32,
    pub midhold_switched: u32,
    /// 序盤に選んだテンプレの名前(テンプレを選ばなかった・外の bot なら None。2026-11-08)
    pub template: Option<String>,
    /// 最初の4回の消去(Tスピンの種類, 消した行数, パフェか)
    pub first_clears: Vec<(Spin, u32, bool)>,
    /// そのそれぞれを消した手の番号(1から)
    pub first_clear_at: Vec<u32>,
    /// 手ごとに、置く前にテンプレが続いていたか(添字はそれまでに置いた手の数)
    pub template_alive: Vec<bool>,
}

/// 1手置いた結果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// 相手へ送る攻撃(この手で REN が途切れてゲージを放った分)
    pub send: u32,
    /// おじゃまがせり上がったか(bot に局面を渡し直す必要がある)
    pub garbage_rose: bool,
    /// HOLD を使ったか
    pub used_hold: bool,
    /// この手で NEXT に新しく見えたミノの数
    pub revealed: usize,
    /// 予定の場所へ届かず、別の場所に落ちたか(bot に局面を渡し直す必要がある)
    pub blocked: bool,
    /// この手にかかる実機の時間(ms)の目安(`GameConfig::timed` で使う)
    pub move_ms: u32,
    /// そのうち固定まで(消去の演出を除く)の時間。攻撃は固定した時に出る
    pub lock_ms: u32,
    /// `send` が固定から相手に届くまでの時間(ms)。相殺した残りは遅く、パフェは早い(`Rules::flight_ms`)
    pub flight_ms: u32,
    /// `send` は、相殺した残りで遅れて届くか
    pub cut: bool,
}

/// 届くまでの時間を手数の見込みに直す時の、消さない手1手の時間(ms)。全自動が実機で伝える時の値と同じ(2026-12-16)
const FLIGHT_MOVE_MS: u32 = 250;

/// 相手から見える、ある時刻の様子(盤面・B2B・REN・予告・攻撃ゲージ)。
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub board: tetrisai_core::Board,
    pub back_to_back: bool,
    pub consecutive_clears: u32,
    pub incoming: u32,
    pub gauge: u32,
}

pub struct Player {
    pub state: PlayerState,
    pub hold: Option<Piece>,
    /// `queue[0]` が操作ミノ、続く `NEXT_COUNT` 個が NEXT。
    pub queue: VecDeque<Piece>,
    /// 次にミノ列から取り出す位置
    next_index: usize,
    /// 攻撃ゲージ(REN 中にためている攻撃)
    pub gauge: u32,
    pub incoming: VecDeque<Incoming>,
    hole_rng: StdRng,
    pub stats: Stats,
    pub loss: Option<Loss>,
    /// 実機の「壁に止められる」を再現する: 出現位置よりこの行数だけ低い位置から届かない手は、届く範囲の一番近い列に落ちる。
    /// 0 なら再現しない(2026-11-07)
    pub block_margin: u32,
    /// 今の手を決めた時刻(ms)と、手の時間の割合(%)。時間ありの対局で `set_clock` が入れる
    clock: (u32, u32),
    /// 直前にラインを消した手の、演出が終わる時刻(ms)。それまでに届く攻撃は `settle_clear` でせり上げる(2026-12-23)
    clearing_until: Option<u32>,
}

impl Player {
    /// `hole_seed` はおじゃまの穴の位置を決める乱数の種(両者に同じ種を使うと条件がそろう)。
    pub fn new(sequence: &mut PieceSequence, hole_seed: u64) -> Self {
        let mut p = Player {
            state: PlayerState::default(),
            hold: None,
            queue: VecDeque::new(),
            next_index: 0,
            gauge: 0,
            incoming: VecDeque::new(),
            hole_rng: StdRng::seed_from_u64(hole_seed),
            stats: Stats::default(),
            loss: None,
            block_margin: 0,
            clock: (0, 100),
            clearing_until: None,
        };
        p.refill(sequence);
        p
    }

    fn refill(&mut self, sequence: &mut PieceSequence) -> usize {
        let mut added = 0;
        while self.queue.len() < 1 + NEXT_COUNT {
            self.queue.push_back(sequence.get(self.next_index));
            self.next_index += 1;
            added += 1;
        }
        added
    }

    /// 今使えるミノ(操作ミノ・HOLD・HOLD が空なら NEXT の1つ目)のどれかで置ける手があるか。
    pub fn has_any_move(&self, rules: &Rules) -> bool {
        let usable = [self.queue.front().copied(), self.hold.or_else(|| self.queue.get(1).copied())];
        usable.into_iter().flatten().any(|piece| {
            generate(&self.state.board, piece, rules.spawn())
                .iter()
                .any(|m| m.placement.location.cells().iter().any(|&(_, y)| y < LOCK_OUT_Y))
        })
    }

    /// NEXT の最後のミノの後で、今の袋(7種1巡)に残っているミノ。TBP の `randomizer.bag_state`。
    pub fn bag_state(&self, sequence: &mut PieceSequence) -> Vec<Piece> {
        let start = self.next_index;
        let end = start.div_ceil(7).max(1) * 7;
        let end = if start.is_multiple_of(7) { start + 7 } else { end };
        (start..end).map(|i| sequence.get(i)).collect()
    }

    /// 相手から見える今の様子。
    pub fn seen(&self) -> Seen {
        Seen {
            board: self.state.board,
            back_to_back: self.state.back_to_back,
            consecutive_clears: self.state.consecutive_clears,
            incoming: self.incoming_lines(),
            gauge: self.gauge,
        }
    }

    /// 予告の合計行数。
    pub fn incoming_lines(&self) -> u32 {
        self.incoming.iter().map(|g| g.lines).sum()
    }

    /// 相手の攻撃を予告に加える。
    pub fn receive(&mut self, lines: u32, rules: &Rules) {
        if lines == 0 {
            return;
        }
        let hole = self.hole_rng.gen_range(0..WIDTH);
        self.incoming.push_back(Incoming { lines, hole, delay: rules.garbage.delay_pieces, arrive_ms: None, sent_ms: None, cut: false });
    }

    /// 時間ありの対局で、相手が時刻 `sent_ms` に固定した手 `from` の攻撃を予告に加える。
    pub fn receive_at(&mut self, from: &Outcome, rules: &Rules, sent_ms: u32) {
        self.receive(from.send, rules);
        if from.send > 0 && rules.garbage.delay_ms > 0 {
            let g = self.incoming.back_mut().unwrap();
            (g.sent_ms, g.arrive_ms, g.cut) = (Some(sent_ms), Some(sent_ms + from.flight_ms), from.cut);
        }
    }

    /// 時間ありの対局で、次に置く手を決める時刻を伝え、飛んでいる攻撃が何手後の固定でせり上がるかの見込みを付け直す。
    pub fn set_clock(&mut self, now_ms: u32, time_pct: u32) {
        self.clock = (now_ms, time_pct);
        let one = (FLIGHT_MOVE_MS * time_pct / 100).max(1);
        for g in self.incoming.iter_mut() {
            if let Some(arrive) = g.arrive_ms {
                // 次に置く手の固定は約1手分先。それまでに届くなら 0
                g.delay = arrive.saturating_sub(now_ms + one).div_ceil(one);
            }
        }
    }

    /// 時間ありの対局で、次の手を決める前に呼ぶ。直前の手でラインを消していたら、置いた時にはまだ送られていなかった攻撃のうち、
    /// 消去の演出が終わるまでに届いた分をせり上げる(ソフトドロップの手は決めてから固定まで長いので起きる)。せり上がったら true
    pub fn settle_clear(&mut self, rules: &Rules) -> Result<bool, Loss> {
        let Some(until) = self.clearing_until.take() else { return Ok(false) };
        self.mark_arrived(until);
        let result = self.rise(rules);
        if let Err(loss) = result {
            self.loss = Some(loss);
        }
        result
    }

    /// 時刻 `until`(ms)までに届く攻撃を、せり上がれる印(delay = 0)にする。
    fn mark_arrived(&mut self, until: u32) {
        for g in self.incoming.iter_mut() {
            if let Some(arrive) = g.arrive_ms {
                g.delay = (arrive > until) as u32;
            }
        }
    }

    /// bot が提案した手を置く。負けたら `self.loss` を設定して Err を返す。
    pub fn place(&mut self, suggested: &Placement, rules: &Rules, sequence: &mut PieceSequence) -> Result<Outcome, Loss> {
        let result = self.place_inner(suggested, rules, sequence);
        if let Err(loss) = result {
            self.loss = Some(loss);
        }
        result
    }

    fn place_inner(&mut self, suggested: &Placement, rules: &Rules, sequence: &mut PieceSequence) -> Result<Outcome, Loss> {
        let piece = suggested.location.piece;
        let current = *self.queue.front().ok_or(Loss::NoMove)?;

        // 使うミノ(操作ミノ / HOLD / HOLD が空なら NEXT の1つ目)
        let used_hold = piece != current;
        if used_hold {
            match self.hold {
                Some(h) if h == piece => {}
                None if self.queue.get(1) == Some(&piece) => {}
                _ => return Err(Loss::IllegalMove),
            }
        }

        // こちらの手の生成で届くか確かめ、Tスピンの判定もこちらのものを使う
        let cells = suggested.location.sorted_cells();
        let moves = generate(&self.state.board, piece, rules.spawn());
        let mut matching = moves.iter().filter(|m| m.placement.location.sorted_cells() == cells);
        let first = matching.next().copied().ok_or(Loss::IllegalMove)?;
        let mut mv = std::iter::once(first)
            .chain(matching.copied())
            .find(|m| m.placement.spin == suggested.spin)
            .unwrap_or(first);
        let mut blocked = false;
        if self.block_margin > 0 {
            let spawn = rules.spawn();
            let low = generate(&self.state.board, piece, tetrisai_core::Spawn { x: spawn.x, y: spawn.y - self.block_margin as i8 });
            if !low.is_empty() && !low.iter().any(|m| m.placement.location.sorted_cells() == cells) {
                // 同じ向きのまま、一番近い列へハードドロップしたことにする
                let target = suggested.location;
                let near = low
                    .iter()
                    .filter(|m| m.soft_drop_sections == 0)
                    .min_by_key(|m| {
                        let l = m.placement.location;
                        ((l.x - target.x).abs() as i32) * 2 + (l.rotation != target.rotation) as i32 * 100
                    })
                    .copied();
                if let Some(near) = near {
                    mv = near;
                    blocked = true;
                    self.stats.blocked += 1;
                }
            }
        }
        if mv.placement.location.cells().iter().all(|&(_, y)| y >= LOCK_OUT_Y) {
            return Err(Loss::LockOut);
        }

        // ミノ列を進める
        if used_hold {
            if self.hold.is_none() {
                self.hold = self.queue.pop_front();
                self.queue.pop_front();
            } else {
                self.hold = self.queue.pop_front();
            }
        } else {
            self.queue.pop_front();
        }
        let revealed = self.refill(sequence);

        let height_before = self.state.board.max_height();
        let rows_before = tetrisai_engine::shape::ren_rows(&self.state.board);
        let incoming_before = self.incoming_lines();
        let had_b2b = self.state.back_to_back;
        let cross_before = tetrisai_engine::shape::imperial_cross_slots(&self.state.board);
        let result = self.state.apply(&mv.placement, rules);
        let s = &mut self.stats;
        if had_b2b && result.lines > 0 && !self.state.back_to_back {
            s.b2b_breaks += 1;
            s.b2b_breaks_in_ren += (result.ren > 0) as u32;
            s.b2b_breaks_single += (result.lines == 1) as u32;
        }
        if result.ren == 0 && result.spin == Spin::None && !result.perfect_clear && (1..=3).contains(&result.lines) {
            s.plain_starts[result.lines as usize - 1] += 1;
        }
        if mv.placement.location.piece == Piece::T {
            s.t_moves += 1;
            s.t_fired += (result.spin == Spin::Full && result.lines >= 2) as u32;
        }
        s.well_moves += (rows_before >= 2) as u32;
        s.pieces += 1;
        s.peak_well_rows = s.peak_well_rows.max(rows_before);
        if tetrisai_engine::shape::garbage_rows(&self.state.board) > 0 {
            s.garbage_moves += 1;
        }
        if tetrisai_engine::shape::garbage_hole_cover(&self.state.board) > 0 {
            s.covered_moves += 1;
            s.cover_run += 1;
            if s.cover_run == 10 {
                s.long_covers += 1;
            }
        } else {
            s.cover_run = 0;
        }
        if result.lines > 0 && rows_before >= 4 && s.first_fire_piece == 0 {
            s.first_fire_piece = s.pieces;
            s.first_fire_rows = rows_before;
        }
        s.attack += result.attack;
        s.lines += result.lines;
        s.max_ren = s.max_ren.max(result.ren);
        s.back_to_backs += result.back_to_back as u32;
        s.perfect_clears += result.perfect_clear as u32;
        s.soft_drop_moves += (mv.soft_drop_sections > 0) as u32;
        s.soft_drop_non_spin += (mv.soft_drop_sections > 0 && result.spin != Spin::Full) as u32;
        s.clear_moves += (result.lines > 0) as u32;
        if result.lines > 0 && s.first_clears.len() < 8 {
            s.first_clears.push((result.spin, result.lines, result.perfect_clear));
            s.first_clear_at.push(s.pieces);
        }
        match (result.spin, result.lines) {
            (Spin::None, 4) => s.tetrises += 1,
            (Spin::Full, 1) => s.tspin_singles += 1,
            (Spin::Full, 2) => {
                s.tspin_doubles += 1;
                s.tsd_with_incoming += (incoming_before > 0) as u32;
                s.tsd_low_quiet += (incoming_before == 0 && height_before <= 8) as u32;
                let mut cells = mv.placement.location.cells();
                cells.sort_unstable();
                s.cross_tsds += cross_before.iter().any(|c| {
                    let mut want = c.cells();
                    want.sort_unstable();
                    want == cells
                }) as u32;
            }
            (Spin::Full, 3) => s.tspin_triples += 1,
            (Spin::Mini, 1..) => s.tspin_minis += 1,
            _ => {}
        }

        let lock_ms = move_ms_without_clear(&mv, rules);
        let clear_ms = clear_animation_ms(result.lines, result.perfect_clear);
        let move_ms = lock_ms + clear_ms;
        let flight_ms = rules.flight_ms(false, false);
        let mut outcome = Outcome { used_hold, revealed, blocked, move_ms, lock_ms, flight_ms, ..Default::default() };
        // この手の固定までに届いた攻撃は、今せり上がれる。ラインを消した手は、演出が終わるまでに届く分もせり上がる
        // (次に消して相殺する機会は、その後のミノまで来ない。2026-12-23)
        let during_clear = result.lines > 0 && rules.garbage.rise_during_clear;
        let locked = self.clock.0 + lock_ms * self.clock.1 / 100;
        let until = self.clock.0 + if during_clear { move_ms } else { lock_ms } * self.clock.1 / 100;
        self.clearing_until = during_clear.then_some(until);
        self.mark_arrived(until);
        if result.lines > 0 {
            let mut attack = result.attack;
            if rules.garbage.cancel_incoming_first {
                while attack > 0 {
                    let Some(front) = self.incoming.front_mut() else { break };
                    let c = attack.min(front.lines);
                    front.lines -= c;
                    attack -= c;
                    self.stats.cancelled += c;
                    outcome.cut |= front.cancelled_at(locked, rules);
                    if front.lines == 0 {
                        self.incoming.pop_front();
                    }
                }
            }
            outcome.flight_ms = rules.flight_ms(result.perfect_clear, outcome.cut);
            self.gauge += attack;
            if !rules.garbage.send_after_ren_ends {
                outcome.send = std::mem::take(&mut self.gauge);
            }
            // ぷよテト2 は REN の途中でも、相殺しきれなかった予告がせり上がる(2026-11-08・ユーザー)
            if rules.garbage.rise_on_clear {
                outcome.garbage_rose = self.rise(rules)?;
            }
        } else {
            // REN が途切れたのでゲージを放ち、届いている予告をせり上げる
            outcome.send = std::mem::take(&mut self.gauge);
            outcome.garbage_rose = self.rise(rules)?;
        }
        for g in self.incoming.iter_mut() {
            g.delay = g.delay.saturating_sub(1);
        }
        self.stats.sent += outcome.send;
        Ok(outcome)
    }

    /// 置く前に、提案された手がソフトドロップの手か、HOLD を使うかと、消去の演出を除いた手の時間(ms)を見る
    /// (途中の HOLD の見積もり。`GameConfig::midhold`)。届かない手なら None。
    pub fn preview(&self, suggested: &Placement, rules: &Rules) -> Option<(bool, bool, u32)> {
        let piece = suggested.location.piece;
        let used_hold = Some(&piece) != self.queue.front();
        let cells = suggested.location.sorted_cells();
        let moves = generate(&self.state.board, piece, rules.spawn());
        let mut matching = moves.iter().filter(|m| m.placement.location.sorted_cells() == cells);
        let first = matching.next().copied()?;
        let mv = std::iter::once(first).chain(matching.copied()).find(|m| m.placement.spin == suggested.spin).unwrap_or(first);
        Some((mv.soft_drop_sections > 0, used_hold, move_ms_without_clear(&mv, rules)))
    }

    /// 待ち時間を過ぎた予告をせり上げる。せり上がったら true。
    fn rise(&mut self, rules: &Rules) -> Result<bool, Loss> {
        let mut budget = match rules.garbage.max_rise_per_piece {
            0 => u32::MAX,
            n => n,
        };
        let mut rose = false;
        // このせり上がりで直前に上げた行の穴の列(`hole_change_chance` の時だけ使う)
        let mut last_hole: Option<usize> = None;
        while budget > 0 {
            let Some(front) = self.incoming.front_mut() else { break };
            if front.delay > 0 {
                break;
            }
            let n = front.lines.min(budget);
            let overflow = if rules.garbage.hole_change_chance > 0.0 {
                // せり上がり1回ごとに最初の列を選び、続く行は一定の確率で別の列に変える(実機に合わせる。2026-12-23)
                let mut overflow = false;
                for _ in 0..n {
                    let hole = match last_hole {
                        None => self.hole_rng.gen_range(0..WIDTH),
                        Some(h) if self.hole_rng.gen::<f32>() < rules.garbage.hole_change_chance => (h + self.hole_rng.gen_range(1..WIDTH)) % WIDTH,
                        Some(h) => h,
                    };
                    overflow |= self.state.board.add_garbage(1, hole);
                    last_hole = Some(hole);
                }
                overflow
            } else if rules.garbage.hole_changes_within_attack {
                let mut overflow = false;
                for _ in 0..n {
                    let hole = self.hole_rng.gen_range(0..WIDTH);
                    overflow |= self.state.board.add_garbage(1, hole);
                }
                overflow
            } else if rules.garbage.hole_keep_chance < 1.0 {
                // 行ごとに、一定の確率で穴の列を選び直す(実機の盤面に合わせる。2026-11-09)
                let mut overflow = false;
                for _ in 0..n {
                    overflow |= self.state.board.add_garbage(1, front.hole);
                    if self.hole_rng.gen::<f32>() >= rules.garbage.hole_keep_chance {
                        front.hole = self.hole_rng.gen_range(0..WIDTH);
                    }
                }
                overflow
            } else {
                self.state.board.add_garbage(n, front.hole)
            };
            front.lines -= n;
            budget -= n;
            self.stats.received += n;
            rose = true;
            if front.lines == 0 {
                self.incoming.pop_front();
            }
            if overflow {
                return Err(Loss::GarbageOverflow);
            }
        }
        Ok(rose)
    }
}

/// 手にかかる実機の時間(ms)のうち、消去の演出(+600ms)を除いた分。
/// 【2026-12-23・実機 12/21〜22 の約2万手の平均に当てはめた】キー1回 28ms(移動・回転 + ハードドロップ)と、
/// それ以外(出現待ち・思考)110ms で、消さない手は平均 227ms。ソフトドロップは +100ms と1段 29ms
/// (11/08 の全自動ではキー1回 33ms・それ以外 130ms・ソフトドロップ1段 33ms だった)
fn move_ms_without_clear(mv: &tetrisai_core::Move, rules: &Rules) -> u32 {
    let drop_rows = (rules.spawn().y - mv.placement.location.y).max(0) as u32;
    110 + 28 * (mv.inputs as u32 + 1) + if mv.soft_drop_sections > 0 { 100 + 29 * drop_rows } else { 0 }
}

/// 消去の演出の時間(ms)。出現待ちの中央値から、消さない手の出現待ち(100ms)を引いた値。
/// 【2026-12-23・実機 12/21〜22 の約5千回】1列 700・2列と3列 784・4列 867・パフェ 117ms。Tスピンも同じ列数の消去と同じ
/// (以前は全部 600ms とみなしていた)
fn clear_animation_ms(lines: u32, perfect_clear: bool) -> u32 {
    match lines {
        0 => 0,
        _ if perfect_clear => 17,
        1 => 600,
        2 | 3 => 684,
        _ => 767,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetrisai_core::{Board, PieceLocation, Rotation};

    fn rules() -> Rules {
        Rules::ppt2()
    }

    /// テスト用: ミノ列を固定した Player(操作ミノ + NEXT を指定)。
    /// 相手の1手の攻撃(行数と、固定から届くまでの時間)
    fn sent(send: u32, flight_ms: u32) -> Outcome {
        Outcome { send, flight_ms, ..Default::default() }
    }

    fn player(board: Board, pieces: &[Piece]) -> (Player, PieceSequence) {
        let mut seq = PieceSequence::new(1);
        seq.pieces = pieces.to_vec();
        seq.pieces.extend(std::iter::repeat_n(Piece::O, 50));
        let mut p = Player::new(&mut seq, 7);
        p.state.board = board;
        (p, seq)
    }

    fn at(piece: Piece, rotation: Rotation, x: i8, y: i8) -> Placement {
        Placement { location: PieceLocation::new(piece, rotation, x, y), spin: Spin::None }
    }

    #[test]
    fn 同じ種なら同じミノ列() {
        let mut a = PieceSequence::new(5);
        let mut b = PieceSequence::new(5);
        let xs: Vec<_> = (0..21).map(|i| a.get(i)).collect();
        let ys: Vec<_> = (0..21).map(|i| b.get(i)).collect();
        assert_eq!(xs, ys);
        // 7個ごとに7種がそろう
        let mut first: Vec<_> = xs[..7].to_vec();
        first.sort();
        assert_eq!(first, Piece::ALL.to_vec());
    }

    #[test]
    fn 袋の残り() {
        let mut seq = PieceSequence::new(3);
        let mut p = Player::new(&mut seq, 1);
        // 最初は6個(操作ミノ + NEXT5)を配ったので、1つ目の袋の残りは1個
        assert_eq!(p.bag_state(&mut seq), vec![seq.get(6)]);
        p.next_index = 7;
        assert_eq!(p.bag_state(&mut seq).len(), 7, "袋の切れ目ではまるごと残っている");
    }

    /// 盤面の下から `n` 行のおじゃまの穴の列
    fn holes(board: &Board, n: usize) -> Vec<usize> {
        (0..n).map(|y| (0..WIDTH).find(|&x| board.cols[x] >> y & 1 == 0).unwrap()).collect()
    }

    #[test]
    fn おじゃまの穴の列は行ごとに3割の確率で変わる() {
        // 2026-12-23: 実機の1つの攻撃の中では、1行ごとに 30.1±0.5% で別の列に変わる。同じ手で上がる別の攻撃との切れ目でも同じ
        let r = rules();
        assert_eq!(r.garbage.hole_change_chance, 0.3);
        let (mut inside, mut between, mut fresh, mut last) = (0, 0, 0, None);
        for seed in 0..2000 {
            let mut p = Player::new(&mut PieceSequence::new(1), seed);
            for lines in [5, 5] {
                p.receive(lines, &r);
                p.incoming.back_mut().unwrap().delay = 0;
            }
            p.rise(&r).unwrap();
            let h = holes(&p.state.board, 10);
            inside += h.windows(2).enumerate().filter(|(i, w)| *i != 4 && w[0] != w[1]).count();
            between += (h[4] != h[5]) as usize;
            fresh += last.is_some_and(|l| l != h[9]) as usize;
            last = Some(h[0]);
        }
        assert!((4600..5000).contains(&inside), "攻撃の中で変わった回数 {inside}(16000か所)");
        assert!((530..670).contains(&between), "攻撃の切れ目で変わった回数 {between}(2000か所)");
        assert!((1750..1850).contains(&fresh), "別のせり上がりとの間で変わった回数 {fresh}(1999か所)");
        // 以前の決め方(攻撃ごと): 確率 1 なら攻撃の中は同じ列
        let mut same = rules();
        same.garbage.hole_change_chance = 0.0;
        same.garbage.hole_keep_chance = 1.0;
        let (mut q, _) = player(Board::new(), &[Piece::O]);
        q.receive(10, &same);
        q.incoming.front_mut().unwrap().delay = 0;
        q.rise(&same).unwrap();
        let h = holes(&q.state.board, 10);
        assert!(h.windows(2).all(|w| w[0] == w[1]), "{h:?}");
    }

    #[test]
    fn 届かない手は反則負け() {
        let (mut p, mut seq) = player(Board::new(), &[Piece::T]);
        // 空中に浮いた位置
        let r = p.place(&at(Piece::T, Rotation::North, 4, 5), &rules(), &mut seq);
        assert_eq!(r, Err(Loss::IllegalMove));
        assert_eq!(p.loss, Some(Loss::IllegalMove));
    }

    #[test]
    fn テトリスは消した手ですぐ送る() {
        // ぷよテト2 は1REN ごとに相手のせり上がりが増える(2026-11-28・ユーザー)ので、消した手ごとに送る
        // 4段の右端が空いた盤面(上に1マス残るのでパフェにはならない)
        let board = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
        let r = p.place(&at(Piece::I, Rotation::East, 9, 2), &rules(), &mut seq).unwrap();
        assert_eq!((r.send, p.gauge, p.stats.sent), (4, 0, 4), "消した手で送る");
    }

    #[test]
    fn send_after_ren_endsならゲージにためrenが途切れたら送る() {
        // 以前の規則(REN が終わってからまとめて送る)も、設定で選べる
        let mut rules = rules();
        rules.garbage.send_after_ren_ends = true;
        let board = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
        let r = p.place(&at(Piece::I, Rotation::East, 9, 2), &rules, &mut seq).unwrap();
        assert_eq!((r.send, p.gauge), (0, 4), "消した手ではまだ送らない");
        let r = p.place(&at(Piece::O, Rotation::North, 4, 0), &rules, &mut seq).unwrap();
        assert_eq!((r.send, p.gauge, p.stats.sent), (4, 0, 4), "消さない手で放つ");
    }

    #[test]
    fn 攻撃はまず予告を相殺する() {
        // 4段の右端が空いた盤面(上に1マス残るのでパフェにはならない)
        let board = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
        p.receive(3, &rules());
        let r = p.place(&at(Piece::I, Rotation::East, 9, 2), &rules(), &mut seq).unwrap();
        assert_eq!(p.incoming_lines(), 0);
        assert_eq!((p.stats.cancelled, r.send, p.gauge), (3, 1, 0), "相殺の残りの1行を送る");
    }

    #[test]
    fn 予告は時間差のあとラインを消さない手でせり上がる() {
        let rules = rules();
        assert_eq!(rules.garbage.delay_pieces, 3);
        let (mut p, mut seq) = player(Board::new(), &[Piece::O; 4]);
        p.receive(2, &rules);
        for x in [0, 4, 6] {
            let r = p.place(&at(Piece::O, Rotation::North, x, 0), &rules, &mut seq).unwrap();
            assert!(!r.garbage_rose, "3手目まではまだ待つ");
        }
        let r = p.place(&at(Piece::O, Rotation::North, 2, 0), &rules, &mut seq).unwrap();
        assert!(r.garbage_rose);
        assert_eq!(p.stats.received, 2);
        assert_eq!(p.state.board.max_height(), 4, "おじゃま2行 + O の2段");
    }

    #[test]
    fn 時間ありの攻撃は約1秒後の固定でせり上がる() {
        let rules = rules();
        assert_eq!(rules.garbage.delay_ms, 910);
        let (mut p, mut seq) = player(Board::new(), &[Piece::O; 6]);
        p.receive_at(&sent(2, 910), &rules, 1000);
        // 1手 約250ms: 時刻 1000・1250・1500 に決めた手の固定(約250ms 後)はまだ届く前、1800 に決めた手で届く
        for (now, x, delay, rose) in [(1000, 0, 3, false), (1250, 2, 2, false), (1500, 4, 1, false), (1800, 6, 0, true)] {
            p.set_clock(now, 100);
            assert_eq!(p.incoming[0].delay, delay, "時刻 {now} に bot へ伝える手数");
            let r = p.place(&at(Piece::O, Rotation::North, x, 0), &rules, &mut seq).unwrap();
            assert_eq!(r.garbage_rose, rose, "時刻 {now}");
        }
    }

    #[test]
    fn 消去の演出の間に届いた攻撃もせり上がる() {
        // 2026-12-23: 実機では、消した手の固定の後、演出(ダブルは 684ms)が終わるまでに届いた分もその場でせり上がる
        let board = Board::from_rows(&["#########.", "#########."]);
        let i = at(Piece::I, Rotation::East, 9, 2); // ダブル(攻撃1)。上に2マス残る
        let rules = rules();
        assert!(rules.garbage.rise_during_clear);
        let run = |rules: &Rules, at_ms: u32| {
            let (mut p, mut seq) = player(board, &[Piece::I]);
            p.receive_at(&sent(4, 910), rules, at_ms);
            p.set_clock(1000, 100);
            let r = p.place(&i, rules, &mut seq).unwrap();
            (r.garbage_rose, p.stats.received)
        };
        // 1000 に決めた手は約 1250 に固定し、約 1930 に演出が終わる
        assert_eq!(run(&rules, 800), (true, 3), "1710 に届く: 演出の間なので、相殺の残り3行が上がる");
        assert_eq!(run(&rules, 1100), (false, 0), "2010 に届く: 次のミノが出た後なので、まだ上がらない");
        let mut old = rules.clone();
        old.garbage.rise_during_clear = false;
        assert_eq!(run(&old, 800), (false, 0), "以前の規則では、固定までに届いた分だけ");

        // 置いた後で送られたと分かった攻撃も、演出が終わるまでに届くなら次の手の前に上がる
        let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
        p.set_clock(1000, 100);
        p.place(&i, &rules, &mut seq).unwrap();
        p.receive_at(&sent(2, 910), &rules, 900);
        assert_eq!(p.settle_clear(&rules), Ok(true));
        assert_eq!(p.stats.received, 2);
        assert_eq!(p.settle_clear(&rules), Ok(false), "1回だけ");
    }

    #[test]
    fn 飛んでいる途中の攻撃も相殺する() {
        let board = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
        p.receive_at(&sent(3, 910), &rules(), 1000);
        p.set_clock(1000, 100);
        let r = p.place(&at(Piece::I, Rotation::East, 9, 2), &rules(), &mut seq).unwrap();
        assert_eq!((p.stats.cancelled, r.send, r.garbage_rose), (3, 1, false));
    }

    #[test]
    fn 相殺した残りは遅くパフェは早く届く() {
        // 2026-12-24: 実機の両側のログで、相殺しなかった攻撃は 0.91秒・相殺した残りは 1.31秒・パフェは 0.42秒で上がれるようになる
        let tetris = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let i = at(Piece::I, Rotation::East, 9, 2);
        let fire = |board: Board, incoming: u32| {
            let (mut p, mut seq) = player(board, &[Piece::I, Piece::O]);
            p.receive_at(&sent(incoming, 910), &rules(), 1000);
            p.set_clock(1000, 100);
            let r = p.place(&i, &rules(), &mut seq).unwrap();
            (r.send, r.flight_ms)
        };
        assert_eq!(fire(tetris, 0), (4, 910));
        assert_eq!(fire(tetris, 3), (1, 1310), "まだ飛んでいる攻撃を相殺した残りも遅れる");
        assert_eq!(fire(Board::from_rows(&["#########."; 4]), 0), (10, 420), "パフェ");
        assert_eq!(fire(Board::from_rows(&["#########."; 4]), 3), (7, 820), "パフェで相殺した残り");

        // 送った時刻と届く時刻を覚え、届く時刻より後の固定でせり上がる
        let (mut p, mut seq) = player(Board::new(), &[Piece::O; 3]);
        p.receive_at(&sent(2, 1310), &rules(), 1000);
        assert_eq!((p.incoming[0].sent_ms, p.incoming[0].arrive_ms), (Some(1000), Some(2310)));
        p.set_clock(1800, 100);
        assert!(!p.place(&at(Piece::O, Rotation::North, 0, 0), &rules(), &mut seq).unwrap().garbage_rose, "0.91秒を過ぎてもまだ");
        p.set_clock(2200, 100);
        assert!(p.place(&at(Piece::O, Rotation::North, 2, 0), &rules(), &mut seq).unwrap().garbage_rose);
    }

    #[test]
    fn 相殺の途中の攻撃だけを消した時は残りが遅れない() {
        // 2026-12-24: 相手が 1000 に相殺した残り(1行)は、1400 まで相手の予告を消している途中で、まだこちらへ飛んでいない
        let tetris = Board::from_rows(&[".#........", "#########.", "#########.", "#########.", "#########."]);
        let i = at(Piece::I, Rotation::East, 9, 2);
        let fire = |now: u32, from: Outcome, lines: u32| {
            let (mut p, mut seq) = player(tetris, &[Piece::I, Piece::O]);
            p.receive_at(&Outcome { send: lines, ..from }, &rules(), 1000);
            p.set_clock(now, 100);
            let r = p.place(&i, &rules(), &mut seq).unwrap();
            (r.send, r.flight_ms, p.incoming.front().map(|g| (g.lines, g.arrive_ms.unwrap())))
        };
        let cut = Outcome { flight_ms: 1310, cut: true, ..Default::default() };
        // 縦の I を右端へ運ぶ手は、決めてから約0.3秒後に固定する
        assert_eq!(fire(1000, cut, 1), (3, 910, None), "1300 ごろに固定: 相殺の途中なので、残りはふつうに届く");
        assert_eq!(fire(1300, cut, 1), (3, 1310, None), "1600 ごろに固定: もう飛んでいるので、残りは遅れる");
        let plain = Outcome { flight_ms: 910, ..Default::default() };
        // 相手の方が後に固定する手(1000)を、先に固定した手で相殺する: 遅れるのは相手の残り
        assert_eq!(fire(500, plain, 5), (0, 910, Some((1, 2310))));
    }

    #[test]
    fn renの途中でも相殺しきれなかった予告はせり上がる() {
        // 2段の右端が空いた盤面: I を縦に入れて2行消す(ダブル = 攻撃1。上に2マス残るのでパフェにはならない)
        let board = Board::from_rows(&["#########.", "#########."]);
        let rules = rules();
        assert!(rules.garbage.rise_on_clear);
        let (mut p, mut seq) = player(board, &[Piece::I]);
        p.receive(4, &rules);
        p.incoming[0].delay = 0;
        let r = p.place(&at(Piece::I, Rotation::East, 9, 2), &rules, &mut seq).unwrap();
        assert!(r.garbage_rose, "消した手でも、相殺の残り3行がせり上がる");
        assert_eq!((p.stats.cancelled, p.stats.received), (1, 3));
    }

    #[test]
    fn holdが空なら次のミノを使える() {
        let (mut p, mut seq) = player(Board::new(), &[Piece::T, Piece::I, Piece::S]);
        let r = p.place(&at(Piece::I, Rotation::North, 4, 0), &rules(), &mut seq).unwrap();
        assert!(r.used_hold);
        assert_eq!(p.hold, Some(Piece::T));
        assert_eq!(p.queue[0], Piece::S);
        assert_eq!(r.revealed, 2);
    }
}
