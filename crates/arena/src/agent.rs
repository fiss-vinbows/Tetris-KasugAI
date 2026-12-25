//! 対局する側(エージェント)。TBP の bot プロセスと、同じプロセス内で探索するこのAIの2種類。

use std::io;

use tetrisai_core::{Piece, Placement, PlayerState, Rules};
use tetrisai_engine::{search, IncomingGarbage, OpeningMode, OpeningTracker, Opponent, Root, SearchOptions, StrategyTracker, Weights};

use crate::battle::{Incoming, Player, Seen};

/// 作戦ごとの手数(エージェントの名前ごと。[通常, C4Wで対抗, 早撃ち, 迎え撃ち])。arena の最後に書く(2026-11-14。
/// 迎え撃ちが本当に使われたかを確かめるため)
pub static STRATEGY_MOVES: std::sync::Mutex<Vec<(String, [u64; 4])>> = std::sync::Mutex::new(Vec::new());

fn note_strategy(label: &str, strategy: tetrisai_engine::Strategy) {
    let i = match strategy {
        tetrisai_engine::Strategy::Normal => 0,
        tetrisai_engine::Strategy::C4WRival => 1,
        tetrisai_engine::Strategy::Rush => 2,
        tetrisai_engine::Strategy::Counter => 3,
    };
    let mut all = STRATEGY_MOVES.lock().unwrap();
    match all.iter_mut().find(|(l, _)| l == label) {
        Some((_, c)) => c[i] += 1,
        None => {
            let mut c = [0; 4];
            c[i] = 1;
            all.push((label.to_string(), c));
        }
    }
}

/// 毎手、考える前に渡す対戦の状況。
pub struct BattleView<'a> {
    /// 自分への予告
    pub incoming: &'a [Incoming],
    /// 自分の攻撃ゲージ
    pub gauge: u32,
    /// 相手
    pub opponent: Seen,
}
use crate::tbp::TbpBot;

pub trait Agent {
    /// 局面を渡し直す(対局の最初と、おじゃまがせり上がった後)。
    fn start(&mut self, player: &Player, bag_state: &[Piece]) -> io::Result<()>;
    /// 前回の提案どおりに指したことと、新しく見えたミノを伝える。
    fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()>;
    /// 新しく見えたミノだけを後から伝える(`GameConfig::late_next`。別スレッドで考え続ける bot だけ)。
    fn new_pieces(&mut self, _new_pieces: &[Piece]) -> io::Result<()> {
        Ok(())
    }
    /// 対戦の状況(予告・攻撃ゲージ・相手)を伝える(毎手、考える前に呼ぶ)。
    fn update_battle(&mut self, _view: &BattleView) -> io::Result<()> {
        Ok(())
    }
    /// 今の最善手。まだ無ければ None。
    fn suggest(&mut self) -> io::Result<Option<Placement>>;
    /// 途中の HOLD(`GameConfig::midhold`。2026-12-05): `original` をソフトドロップで落としている間に予告が変わった。
    /// 今の予告で、そのまま置くか HOLD して別のミノを置くかを考え直し、切り替えるなら HOLD 側のミノの手を返す
    fn reconsider(&mut self, _original: &Placement) -> io::Result<Option<Placement>> {
        Ok(None)
    }
    /// 別スレッドで考え続ける(`suggest` の前に思考時間を待つ必要がある)か。
    fn thinks_in_background(&self) -> bool;
    /// 対局の終わり。
    fn stop(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn name(&self) -> String;
    /// 今の序盤のテンプレの名前(記録用。2026-11-08)
    fn template_name(&self) -> Option<String> {
        None
    }
}

impl Agent for TbpBot {
    fn new_pieces(&mut self, new_pieces: &[Piece]) -> io::Result<()> {
        TbpBot::new_pieces(self, new_pieces)
    }
    fn start(&mut self, player: &Player, bag_state: &[Piece]) -> io::Result<()> {
        TbpBot::start(self, player, bag_state)
    }
    fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()> {
        TbpBot::play(self, placement, new_pieces)
    }
    fn update_battle(&mut self, view: &BattleView) -> io::Result<()> {
        TbpBot::battle(self, view)
    }
    fn suggest(&mut self) -> io::Result<Option<Placement>> {
        TbpBot::suggest(self)
    }
    fn thinks_in_background(&self) -> bool {
        true
    }
    fn stop(&mut self) -> io::Result<()> {
        TbpBot::stop(self)
    }
    fn name(&self) -> String {
        self.name.clone()
    }
}

/// このAIの探索を同じプロセス内で呼ぶ。思考時間ではなく探索の幅を固定するので、速く・再現性よく回せる
/// (重みの自動調整に使う)。
pub struct EngineAgent {
    pub weights: Weights,
    pub rules: Rules,
    pub width: usize,
    pub label: String,
    /// 予告を探索で考えるか(false なら予告を知らないものとして読む。比較実験用)
    pub use_incoming: bool,
    /// 相手の情報を探索で考えるか(false なら相手を見ずに読む。比較実験用)
    pub use_opponent: bool,
    /// 見えているミノの先を1手だけ予測して読むか
    pub speculate: bool,
    /// 序盤の作戦(TD系テンプレか素の状態をランダムで選ぶ)。None なら使わない
    pub opening: Option<OpeningTracker>,
    /// start で REN と B2B を伝えない(実機の TBA の古い動きを再現する実験用。2026-11-07)
    pub forget_on_start: bool,
    /// 予告の時間差を伝えない(実機の TBA は delay 0 で送る)
    pub incoming_without_delay: bool,
    /// 予告に気づくまでの遅れ(自分の手の数)。【2026-11-10・実機 debug_log_20261110_185033】実機の C4W 側は TST の6行を
    /// 受けてから2〜3手後に REN を始めた(対戦シミュレーターでは次の手)。メモリで読んだ予告を bot に伝えるまでの遅れを再現する
    pub incoming_lag: usize,
    incoming_history: std::collections::VecDeque<Vec<IncomingGarbage>>,
    /// 作戦層(相手の情報を使うとき、相手の C4W を見て作戦を選ぶ)
    strategy: StrategyTracker,
    root: Option<Root>,
    /// true なら、新しく見えたミノを知らないまま手を決める(次に置く時に知る)。実機の全自動はミノが出てから数ミリ秒後に手を聞くので、
    /// 最後の1個は読みに間に合わない(`GameConfig::late_next` と同じ条件。2026-12-24)
    pub late_next: bool,
    /// まだ読みに入れていない、新しく見えたミノ(`late_next`)
    unseen: Vec<Piece>,
    /// Some なら、手を聞かれるたびに局面(`visible_root`)と探索の結果を残す(AlphaZero 型の学習の記録。tetrisai-az。2026-12-04)
    pub history: Option<Vec<(Root, tetrisai_engine::SearchResult)>>,
}

impl EngineAgent {
    pub fn new(weights: Weights, rules: Rules, width: usize, label: &str) -> Self {
        EngineAgent {
            weights,
            rules,
            width,
            label: label.to_string(),
            use_incoming: true,
            use_opponent: true,
            speculate: false,
            opening: None,
            forget_on_start: false,
            incoming_without_delay: false,
            incoming_lag: 0,
            incoming_history: std::collections::VecDeque::new(),
            strategy: StrategyTracker::default(),
            root: None,
            late_next: false,
            unseen: Vec::new(),
            history: None,
        }
    }
}

impl EngineAgent {
    /// 今の局面(bot が知っている範囲)
    pub fn root(&self) -> Option<&Root> {
        self.root.as_ref()
    }

    /// 序盤の作戦を使う。開幕と中盤の C4W の設定は重みから渡す(`tune`・`az_record`・`c4w_audit`)。
    /// 【2026-12-24】前は道具ごとに書き並べていて、中盤の C4W などの後から足した設定が抜けていた。重みに設定を足したら、ここと
    /// 対戦シミュレーター(`main.rs` の `Engine::create`)に足す
    pub fn with_opening(mut self, mode: OpeningMode, seed: u64) -> Self {
        let w = &self.weights;
        self.opening = Some(
            OpeningTracker::with_mode(seed, mode)
                .with_after_pc(w.after_pc_seed, w.after_pc_no_rival)
                .with_attacked_well(w.td_attacked_well, w.td_attacked_clears)
                .with_after_pc_vs_c4w(w.after_pc_vs_c4w_plain)
                .with_pc_check(w.td_pc_check)
                .with_td_pick(w.td_pick)
                .with_free_pc(w.td_free_pc)
                .with_c4w_mid(w.c4w_mid_height)
                .with_c4w_mid_opponent(w.c4w_mid_opponent)
                .with_c4w_odd_only(w.c4w_odd_only),
        );
        self
    }

    /// もう見えているが、まだ `root` に入れていない最後の NEXT(`late_next`)
    pub fn unseen(&self) -> Option<Piece> {
        self.unseen.first().copied()
    }

    /// 手を聞かれた時に見えている局面(`root` に、まだ入れていない最後の NEXT も足したもの)
    pub fn visible_root(&self) -> Option<Root> {
        let mut root = self.root.clone()?;
        for &p in &self.unseen {
            root.push_piece(p);
        }
        Some(root)
    }

    /// 今の作戦(道具で数えるため)。
    pub fn strategy_now(&self) -> tetrisai_engine::Strategy {
        self.strategy.current()
    }

    /// 局面が変わったら、序盤の作戦を選ぶ・進める・終える。
    fn observe_opening(&mut self) {
        if let (Some(tracker), Some(root)) = (self.opening.as_mut(), self.root.as_mut()) {
            root.opening = tracker.observe(root, &self.rules);
            root.opening_well = tracker.well_now();
            root.no_c4w = tracker.avoids_c4w_now();
            root.c4w_open = tracker.c4w_open_now();
        }
    }
}

impl Agent for EngineAgent {
    fn template_name(&self) -> Option<String> {
        self.opening.as_ref()?.template_name().map(String::from)
    }

    fn start(&mut self, player: &Player, bag_state: &[Piece]) -> io::Result<()> {
        // 袋の切れ目(7個まるごと残っている)は「次は新しい袋」なので空にする
        let bag = if bag_state.len() == 7 { Vec::new() } else { bag_state.to_vec() };
        self.unseen.clear();
        self.root = Some(Root {
            state: if self.forget_on_start {
                PlayerState { board: player.state.board, back_to_back: false, consecutive_clears: 0 }
            } else {
                PlayerState { ..player.state }
            },
            hold: player.hold,
            queue: player.queue.iter().copied().collect(),
            incoming: Vec::new(),
            bag,
            ..Default::default()
        });
        self.observe_opening();
        Ok(())
    }

    fn update_battle(&mut self, view: &BattleView) -> io::Result<()> {
        let Some(root) = self.root.as_mut() else { return Ok(()) };
        if self.use_incoming {
            let now: Vec<IncomingGarbage> =
                view.incoming.iter().map(|g| IncomingGarbage { lines: g.lines, delay: if self.incoming_without_delay { 0 } else { g.delay } }).collect();
            if self.incoming_lag == 0 {
                root.incoming = now;
            } else {
                // 遅れの分だけ前の手の時点の予告を見せる
                self.incoming_history.push_back(now);
                while self.incoming_history.len() > self.incoming_lag + 1 {
                    self.incoming_history.pop_front();
                }
                root.incoming = if self.incoming_history.len() > self.incoming_lag { self.incoming_history.front().cloned().unwrap_or_default() } else { Vec::new() };
            }
        }
        if self.use_opponent {
            root.gauge = view.gauge;
            let o = view.opponent;
            root.opponent = Some(Opponent {
                board: o.board,
                incoming: o.incoming,
                gauge: o.gauge,
                back_to_back: o.back_to_back,
            });
            root.strategy = self.strategy.observe(&root.state.board, Some(&o.board)).forced(self.weights.c4w_response);
            // 【2026-11-14】相手の REN がこちらより rival_ren_gap 以上多ければ迎え撃つ(bot と同じ。シミュレーターは相手の REN を正確に知っている)
            root.strategy = root.strategy.with_ren_gap(root.state.consecutive_clears, o.consecutive_clears, self.weights.rival_ren_gap);
            if let Some(tracker) = self.opening.as_mut() {
                tracker.note_opponent(&o.board);
                tracker.note_parity(root);
                root.no_c4w = tracker.avoids_c4w_now();
                root.c4w_open = tracker.c4w_open_now();
            }
            // 【2026-11-10】速攻の相手(テンプレの途中で攻撃された)には、TSD の後 C4W に移る
            if self.opening.as_ref().is_some_and(|t| t.force_rival()) && root.strategy == tetrisai_engine::Strategy::Normal {
                root.strategy = tetrisai_engine::Strategy::C4WRival;
            }
            if self.opening.as_ref().is_some_and(|t| t.suppress_rival()) && root.strategy != tetrisai_engine::Strategy::Normal {
                root.strategy = tetrisai_engine::Strategy::Normal;
            }
            // 【2026-11-13】C4W を使わないモードでは、相手の C4W に「早撃ち」で答える(bot と同じ)
            if self.opening.as_ref().is_some_and(|t| t.bans_c4w()) && root.strategy == tetrisai_engine::Strategy::C4WRival {
                root.strategy = tetrisai_engine::Strategy::Rush;
            }
            // 【2026-11-14】相手が C4W の局でパフェまで撃った後は、必ず迎え撃ち(bot と同じ)
            if self.opening.as_ref().is_some_and(|t| t.force_counter()) {
                root.strategy = tetrisai_engine::Strategy::Rush;
            }
            // 【2026-11-14】迎え撃ちの重み一式があれば、早撃ちの代わりに迎え撃ち(bot と同じ)
            root.strategy = root.strategy.with_counter(self.weights.counter.is_some());
            note_strategy(&self.label, root.strategy);
            if let Some(tracker) = self.opening.as_mut() {
                if tracker.pivot_if_opponent_c4w(&o.board, self.weights.pivot_opening_rows) {
                    root.opening = tetrisai_engine::Opening::None;
                }
            }
        }
        Ok(())
    }

    fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()> {
        if !self.unseen.is_empty() {
            for p in std::mem::take(&mut self.unseen) {
                if let Some(root) = self.root.as_mut() {
                    root.push_piece(p);
                }
            }
            self.observe_opening();
        }
        if let Some(root) = self.root.as_mut() {
            root.play(placement, &self.rules);
            if self.late_next {
                self.unseen = new_pieces.to_vec();
            } else {
                for &p in new_pieces {
                    root.push_piece(p);
                }
            }
        }
        self.observe_opening();
        Ok(())
    }

    fn suggest(&mut self) -> io::Result<Option<Placement>> {
        let Some(root) = &self.root else { return Ok(None) };
        let options = SearchOptions { width: self.width, max_depth: 6, speculate: self.speculate };
        let mut result = search(root, &options, &self.weights, &self.rules, &|| false);
        // 新しく見えたミノは、読み直さずに、用意しておいた答えの切り替えにだけ使う(実機の bot と同じ。`Weights::next_table`)
        if let (Some(r), Some(&piece)) = (result.as_mut(), self.unseen.first()) {
            r.apply_next(piece);
        }
        if self.history.is_some() {
            // 答えは最後の NEXT に合わせて選んであるので、局面にもそのミノを入れて残す(2026-12-24)
            let seen = self.visible_root();
            if let (Some(history), Some(root), Some(r)) = (self.history.as_mut(), seen, &result) {
                history.push((root, r.clone()));
            }
        }
        Ok(result.and_then(|r| r.candidates.first().map(|c| c.mv.placement)))
    }

    fn reconsider(&mut self, original: &Placement) -> io::Result<Option<Placement>> {
        let Some(root) = &self.root else { return Ok(None) };
        let Some(&current) = root.queue.first() else { return Ok(None) };
        if original.location.piece != current {
            return Ok(None); // もう HOLD を使った手なので、この手の間は HOLD できない
        }
        let alt = match root.hold {
            Some(h) => h,
            None => match root.queue.get(1) {
                Some(&p) => p,
                None => return Ok(None),
            },
        };
        if alt == current {
            return Ok(None);
        }
        // 1手目を「そのまま置く」と「HOLD して出てきたミノのどれか」に絞って読み直す
        let mut r = root.clone();
        r.root_prior = std::iter::once((*original, 0.0))
            .chain(tetrisai_core::generate(&r.state.board, alt, self.rules.spawn()).into_iter().map(|m| (m.placement, 0.0)))
            .collect();
        let options = SearchOptions { width: self.width, max_depth: 6, speculate: self.speculate };
        let best = search(&r, &options, &self.weights, &self.rules, &|| false).and_then(|res| res.candidates.first().map(|c| c.mv.placement));
        Ok(best.filter(|p| p.location.piece == alt))
    }

    fn thinks_in_background(&self) -> bool {
        false
    }

    fn name(&self) -> String {
        self.label.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 後から見えた最後のミノは答えの切り替えと記録の局面に入る() {
        let rules = Rules::ppt2();
        let weights = Weights { speculate: true, next_table: 64, ..Weights::default() };
        let mut agent = EngineAgent::new(weights.clone(), rules.clone(), 16, "test");
        agent.late_next = true;
        agent.history = Some(Vec::new());
        agent.root = Some(Root {
            hold: Some(Piece::L),
            queue: vec![Piece::T, Piece::S, Piece::I, Piece::O, Piece::J],
            bag: vec![Piece::Z, Piece::L, Piece::T],
            ..Default::default()
        });
        agent.unseen = vec![Piece::L];
        let chosen = agent.suggest().unwrap().expect("手がある");
        let options = SearchOptions { width: 16, max_depth: 6, speculate: false };
        let mut expected = search(agent.root().unwrap(), &options, &weights, &rules, &|| false).unwrap();
        assert!(expected.apply_next(Piece::L), "ミノごとの答えがある");
        assert_eq!(chosen, expected.candidates[0].mv.placement);
        let (seen, result) = &agent.history.as_ref().unwrap()[0];
        assert_eq!(seen.queue, [Piece::T, Piece::S, Piece::I, Piece::O, Piece::J, Piece::L]);
        assert_eq!(seen.bag, [Piece::Z, Piece::T]);
        assert_eq!(result.candidates[0].mv.placement, chosen);
        assert_eq!(agent.root().unwrap().queue.len(), 5, "読む局面には、まだ入れない");
    }
}
