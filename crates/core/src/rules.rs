//! ゲームのルール(出現位置・攻撃量・おじゃまの扱い)と、1手置いたときの結果の計算。
//!
//! 数値はコードに埋め込まず `config/rules/*.toml` から読む。既定のぷよテト2のルールは
//! ビルド時に取り込んでおき(`Rules::ppt2`)、設定ファイルが無くても動くようにする。

use crate::board::Board;
use crate::movegen::{Placement, Spawn};
use crate::srs::Spin;
use serde::Deserialize;

const PPT2_TOML: &str = include_str!("../../../config/rules/ppt2.toml");

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Rules {
    pub name: String,
    pub spawn: SpawnConfig,
    pub attack: AttackTable,
    pub garbage: GarbageRules,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct SpawnConfig {
    pub x: i8,
    pub y: i8,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AttackTable {
    pub single: u32,
    pub double: u32,
    pub triple: u32,
    pub tetris: u32,
    pub tspin_mini_single: u32,
    pub tspin_mini_double: u32,
    pub tspin_single: u32,
    pub tspin_double: u32,
    pub tspin_triple: u32,
    pub back_to_back_bonus: u32,
    pub perfect_clear: u32,
    /// パフェの攻撃に REN と B2B のボーナスを足さないか(false なら足す)。【2026-12-24・実機の両側のログで確認】
    #[serde(default)]
    pub perfect_clear_flat: bool,
    /// 添字が REN 数。表より長い REN は最後の値。
    pub combo: Vec<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GarbageRules {
    /// 1回のミノ固定でせり上がる行数の上限(0 は上限なし)
    pub max_rise_per_piece: u32,
    /// 1回の攻撃の中で穴の列が行ごとに変わるか
    pub hole_changes_within_attack: bool,
    /// 攻撃が届いてからせり上がれるようになるまでの、受け手のミノ数
    pub delay_pieces: u32,
    /// 時間ありの対局で、攻撃した手の固定から、せり上がれるようになるまでの時間(ms)。0 なら時間ありでも `delay_pieces` を使う
    #[serde(default)]
    pub delay_ms: u32,
    /// 自分への予告(飛んでいる途中の分も)を相殺した手の、残りの攻撃が、さらに遅れる時間(ms)。【2026-12-24・実機の両側のログで確認】
    #[serde(default)]
    pub cancel_delay_ms: u32,
    /// パフェの攻撃が届くまでの時間(ms)。0 なら `delay_ms` と同じ。【2026-12-24・実機の両側のログで確認】
    #[serde(default)]
    pub perfect_clear_delay_ms: u32,
    /// REN 中の攻撃をゲージにため、ラインを消さない手を置いたときにまとめて送るか
    pub send_after_ren_ends: bool,
    /// 攻撃を自分への予告の打ち消し(相殺)に先に使うか
    pub cancel_incoming_first: bool,
    /// ラインを消した手(REN の途中を含む)でも、相殺しきれなかった予告がせり上がるか(false ならラインを消さない手だけ)。
    /// 【2026-11-08・ユーザー「REN 中もせり上がる」】
    #[serde(default)]
    pub rise_on_clear: bool,
    /// 時間ありの対局で、ラインを消した手は、消去の演出が終わるまでに届いた予告もせり上がるか(false なら固定までに届いた分だけ)。
    /// 【2026-12-23・実機の両側のログで確認】
    #[serde(default)]
    pub rise_during_clear: bool,
    /// 1回の攻撃の中で、次の行も同じ穴の列にする確率(1 なら攻撃の中は同じ列。`hole_changes_within_attack` が false の時だけ使う)。
    /// 【2026-11-09】実機の盤面 2,917 個で、同じ穴の列が続いた行数は 1行 6834・2行 3585・3行 1671・4行 834… と1行ごとに約半分
    #[serde(default = "one")]
    pub hole_keep_chance: f32,
    /// 0 より大きければ、穴の列をせり上がり1回ごとに決め、続く行は攻撃の切れ目に関わらずこの確率で別の列に変える
    /// (上の2つの設定は使わない)。0 なら攻撃ごとに決める(以前の動き)。
    /// 【2026-12-23・実機のログで確認】1つの攻撃の中で変わる割合 30.1±0.5%(9,568か所、行の位置によらない)・同じ手で上がった
    /// 別の攻撃との切れ目 27%(30か所)・前の手で上がった行との切れ目 89%(1,589か所 = 10列から選び直した時の 90% と同じ)
    #[serde(default)]
    pub hole_change_chance: f32,
}

fn one() -> f32 {
    1.0
}

impl Rules {
    /// ぷよテト2 テトリス vs テトリスの既定ルール。
    pub fn ppt2() -> Rules {
        Rules::from_toml(PPT2_TOML).expect("同梱のルール設定が読めない")
    }

    pub fn from_toml(text: &str) -> Result<Rules, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn spawn(&self) -> Spawn {
        Spawn { x: self.spawn.x, y: self.spawn.y }
    }

    /// ライン消去の種類ごとの基本の攻撃量(B2B・REN・パフェを除く)。
    pub fn line_attack(&self, lines: u32, spin: Spin) -> u32 {
        let a = &self.attack;
        match (spin, lines) {
            (_, 0) => 0,
            (Spin::None, 1) => a.single,
            (Spin::None, 2) => a.double,
            (Spin::None, 3) => a.triple,
            (Spin::None, _) => a.tetris,
            (Spin::Mini, 1) => a.tspin_mini_single,
            (Spin::Mini, _) => a.tspin_mini_double,
            (Spin::Full, 1) => a.tspin_single,
            (Spin::Full, 2) => a.tspin_double,
            (Spin::Full, _) => a.tspin_triple,
        }
    }

    /// 時間ありの対局で、攻撃が固定から届くまでの時間(ms)。`cancelled` は、その手で自分への予告を相殺したか。
    pub fn flight_ms(&self, perfect_clear: bool, cancelled: bool) -> u32 {
        let g = &self.garbage;
        let base = if perfect_clear && g.perfect_clear_delay_ms > 0 { g.perfect_clear_delay_ms } else { g.delay_ms };
        base + if cancelled { g.cancel_delay_ms } else { 0 }
    }

    pub fn combo_attack(&self, ren: u32) -> u32 {
        let table = &self.attack.combo;
        match table.get(ren as usize) {
            Some(&v) => v,
            None => table.last().copied().unwrap_or(0),
        }
    }
}

/// 1人分の、盤面以外も含めた状態(B2B・REN)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlayerState {
    pub board: Board,
    /// 直前のライン消去がテトリスかTスピン(ミニを含む)だったか。
    pub back_to_back: bool,
    /// 続けてラインを消した回数(直前の手で消していなければ 0)。REN 数はこれ − 1。
    pub consecutive_clears: u32,
}

/// 1手置いた結果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearResult {
    pub lines: u32,
    pub spin: Spin,
    pub perfect_clear: bool,
    /// B2B のボーナスが付いたか。
    pub back_to_back: bool,
    /// 続いていた B2B を普通の消去で切ったか(2026-11-05)。
    pub back_to_back_broken: bool,
    /// この手での REN 数(消していなければ 0)。
    pub ren: u32,
    /// この手で生まれた攻撃量(相殺前)。
    pub attack: u32,
}

impl PlayerState {
    pub fn new(board: Board) -> Self {
        PlayerState { board, ..Default::default() }
    }

    /// ミノを置き、ライン消去・B2B・REN・攻撃量を計算する。
    pub fn apply(&mut self, placement: &Placement, rules: &Rules) -> ClearResult {
        self.board.place(&placement.location);
        let lines = self.board.clear_full_lines();
        if lines == 0 {
            self.consecutive_clears = 0;
            // ラインを消さないTスピンは B2B を切らない
            return ClearResult { spin: placement.spin, ..Default::default() };
        }

        let hard = lines >= 4 || placement.spin != Spin::None;
        let back_to_back = hard && self.back_to_back;
        let back_to_back_broken = !hard && self.back_to_back;
        self.back_to_back = hard;
        self.consecutive_clears += 1;
        let ren = self.consecutive_clears - 1;
        let perfect_clear = self.board.is_empty();

        let base = if perfect_clear { rules.attack.perfect_clear } else { rules.line_attack(lines, placement.spin) };
        let b2b = if back_to_back { rules.attack.back_to_back_bonus } else { 0 };
        let bonus = if perfect_clear && rules.attack.perfect_clear_flat { 0 } else { b2b + rules.combo_attack(ren) };
        let attack = base + bonus;

        ClearResult { lines, spin: placement.spin, perfect_clear, back_to_back, back_to_back_broken, ren, attack }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::piece::{Piece, PieceLocation, Rotation};

    fn place(piece: Piece, rotation: Rotation, x: i8, y: i8, spin: Spin) -> Placement {
        Placement { location: PieceLocation::new(piece, rotation, x, y), spin }
    }

    #[test]
    fn 同梱のルールが読める() {
        let rules = Rules::ppt2();
        assert_eq!(rules.spawn(), Spawn { x: 4, y: 19 });
        assert_eq!(rules.line_attack(4, Spin::None), 4);
        assert_eq!(rules.line_attack(2, Spin::Full), 4);
        assert_eq!(rules.line_attack(3, Spin::Full), 6);
        assert_eq!(rules.combo_attack(0), 0);
        assert_eq!(rules.combo_attack(2), 1);
        assert_eq!([8, 9, 10, 11, 12].map(|ren| rules.combo_attack(ren)), [4; 5], "8REN〜12REN は4段");
        assert_eq!(rules.combo_attack(13), 5, "13REN(14回目)から5段");
        assert_eq!(rules.combo_attack(100), 5, "表より長いRENは最後の値");
    }

    #[test]
    fn 攻撃が届くまでの時間() {
        let rules = Rules::ppt2();
        assert_eq!(rules.flight_ms(false, false), 910);
        assert_eq!(rules.flight_ms(false, true), 1310, "相殺した残りは遅れて届く");
        assert_eq!(rules.flight_ms(true, false), 420, "パフェは早く届く");
        assert_eq!(rules.flight_ms(true, true), 820);
        // 以前の設定(項目が無い)では、全部同じ時間で届く
        let mut old = rules.clone();
        (old.garbage.cancel_delay_ms, old.garbage.perfect_clear_delay_ms) = (0, 0);
        assert_eq!([old.flight_ms(false, true), old.flight_ms(true, false)], [910; 2]);
    }

    #[test]
    fn テトリスのb2bとren() {
        let rules = Rules::ppt2();
        // 右端1列が空いた8段
        let rows = ["#########."; 8];
        let mut state = PlayerState::new(Board::from_rows(&rows));
        let i = place(Piece::I, Rotation::East, 9, 2, Spin::None); // (9,0)〜(9,3)
        let r = state.apply(&i, &rules);
        assert_eq!((r.lines, r.attack, r.back_to_back, r.ren), (4, 4, false, 0));
        let r = state.apply(&i, &rules);
        // 2回目: 盤面が空になるのでパフェ。B2B と REN は足さずに 10
        assert!(r.perfect_clear);
        assert_eq!((r.lines, r.back_to_back, r.ren, r.attack), (4, true, 1, 10));
        let mut old = rules.clone();
        old.attack.perfect_clear_flat = false;
        let mut state = PlayerState { back_to_back: true, consecutive_clears: 3, ..PlayerState::new(Board::from_rows(&rows[..4])) };
        assert_eq!(state.apply(&i, &old).attack, 12, "足す設定なら 10 + B2B1 + 3REN1");
    }

    #[test]
    fn 消さない手でrenが切れる() {
        let rules = Rules::ppt2();
        let mut state = PlayerState::new(Board::from_rows(&["#########.", "#########."]));
        state.consecutive_clears = 3;
        let o = place(Piece::O, Rotation::North, 0, 2, Spin::None);
        let r = state.apply(&o, &rules);
        assert_eq!(r.lines, 0);
        assert_eq!(state.consecutive_clears, 0);
    }
}
