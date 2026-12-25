//! AlphaZero 型のネットワークだけで指す bot(M1 の確かめ用。docs/ALPHAZERO_DESIGN.md)。
//!
//! 局面の追い方(序盤の作戦・作戦の層・予告)は `EngineAgent` をそのまま使い、手を選ぶ所だけを替える。
//! - 探索なし(`search` が None): 合法手の中で方策の点が一番高い手
//! - 探索あり: 方策の上位 `top_k` 手(0 なら全部)だけを1手目として、ビーム探索の点に λ × log(方策の確率) を足して読む
//!   (`Root::root_prior`。2026-12-04)
//!
//! 【2026-12-24】最後の NEXT は実機と同じ順番で使う(`EngineAgent::late_next`。対戦シミュレーターの `--late-next-ms`)。
//! - 探索なし: 推論は1回 約1ms で、見えてからでも間に合うので、見えた後の局面で決める
//! - 探索あり: 探索は見える前に終える。方策は来うるミノごとの確率の平均を使い、見えたら用意しておいた答えに切り替える
//!   (`SearchResult::apply_next`。探索だけの側と同じ)

use std::io;

use tetrisai_az::infer::{Model, Output};
use tetrisai_az::{encode, leaf_root, legal_moves};
use tetrisai_core::{Piece, Placement, Rules};
use tetrisai_engine::{search, Candidate, Root, SearchOptions};

use crate::agent::{Agent, BattleView, EngineAgent};
use crate::battle::Player;

/// 方策と探索の組み合わせ方
#[derive(Clone, Copy, Debug)]
pub struct AzSearch {
    /// 1手目に読む方策の上位の手の数(0 なら全部)
    pub top_k: usize,
    /// 探索の点に足す λ × log(方策の確率) の λ
    pub lambda: f32,
    /// 0 より大きければ、読み終えた局面(葉)を価値の頭でまとめて採点し直し、
    /// 「探索の点 + μ × 先30手の(攻撃 − 受けたおじゃま)の予測(行)」が一番高い葉の1手目を指す(`pick_with_value`)
    pub value_mu: f32,
}

pub struct AzAgent {
    inner: EngineAgent,
    model: Model,
    rules: Rules,
    label: String,
    pub search: Option<AzSearch>,
}

impl AzAgent {
    pub fn new(inner: EngineAgent, model_path: &str, rules: Rules, label: &str) -> io::Result<Self> {
        let model = Model::load(model_path).map_err(io::Error::other)?;
        Ok(AzAgent { inner, model, rules, label: label.to_string(), search: None })
    }
}

/// 方策の確率の log。局面が何通りかあれば(来うる最後の NEXT ごと。手の並びは同じ)、確率を平均する
fn mean_log_policy(outputs: &[Output]) -> Vec<f32> {
    let mut mean = vec![0f32; outputs[0].policy.len()];
    for o in outputs {
        let max = o.policy.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let z: f32 = o.policy.iter().map(|&x| (x - max).exp()).sum();
        for (m, &x) in mean.iter_mut().zip(&o.policy) {
            *m += (x - max).exp() / z / outputs.len() as f32;
        }
    }
    mean.into_iter().map(|p| p.max(f32::MIN_POSITIVE).ln()).collect()
}

/// 葉を価値の頭で採点し直した時の1手目。`leaves` は (1手目, 探索の点, 価値を足した点)。
/// 1手目ごとに、価値を足して一番良い葉の点がどれだけ動いたかを、候補の点に足して比べる。候補が葉から作ったままなら「価値を足した点が
/// 一番高い葉の1手目」と同じ。最後の NEXT に合わせて切り替えた候補(葉は無い)にも、同じ量を足せる
fn pick_with_value(candidates: &[Candidate], leaves: &[(Placement, f32, f32)]) -> Option<Placement> {
    candidates
        .iter()
        .filter_map(|c| {
            let first = c.mv.placement;
            let (plain, valued) = leaves
                .iter()
                .filter(|l| l.0 == first)
                .fold((f32::NEG_INFINITY, f32::NEG_INFINITY), |(p, v), l| (p.max(l.1), v.max(l.2)));
            plain.is_finite().then_some((first, c.score + valued - plain))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(first, _)| first)
}

impl Agent for AzAgent {
    fn start(&mut self, player: &Player, bag_state: &[Piece]) -> io::Result<()> {
        self.inner.start(player, bag_state)
    }
    fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()> {
        self.inner.play(placement, new_pieces)
    }
    fn update_battle(&mut self, view: &BattleView) -> io::Result<()> {
        self.inner.update_battle(view)
    }
    fn suggest(&mut self) -> io::Result<Option<Placement>> {
        let Some(root) = self.inner.root() else { return Ok(None) };
        let moves = legal_moves(root, None, &self.rules);
        if moves.is_empty() {
            return Ok(None);
        }
        let unseen = self.inner.unseen();
        // 探索なしなら見えた後の局面を1つ、探索ありなら来うる最後の NEXT ごとの局面を入れる(もう全部見えていれば1つ)
        let positions: Vec<Root> = if self.search.is_none() || unseen.is_none() {
            self.inner.visible_root().into_iter().collect()
        } else {
            let possible = if root.bag.is_empty() { &Piece::ALL[..] } else { &root.bag[..] };
            possible
                .iter()
                .map(|&p| {
                    let mut r = root.clone();
                    r.push_piece(p);
                    r
                })
                .collect()
        };
        let feats: Vec<_> = positions.iter().map(|r| encode(r, moves.clone())).collect();
        let out = self.model.run(&feats.iter().collect::<Vec<_>>()).map_err(io::Error::other)?;
        let policy = mean_log_policy(&out);
        let mut order: Vec<usize> = (0..policy.len()).collect();
        order.sort_by(|&a, &b| policy[b].total_cmp(&policy[a]));
        let best = moves[order[0]].placement;
        let Some(az) = self.search else { return Ok(Some(best)) };
        if az.top_k > 0 {
            order.truncate(az.top_k);
        }
        let mut r = root.clone();
        r.root_prior = order.iter().map(|&i| (moves[i].placement, az.lambda * policy[i])).collect();
        let options = SearchOptions { width: self.inner.width, max_depth: 6, speculate: self.inner.speculate };
        let read = |root: &Root| {
            let mut result = search(root, &options, &self.inner.weights, &self.rules, &|| false);
            if let (Some(res), Some(piece)) = (result.as_mut(), unseen) {
                res.apply_next(piece);
            }
            result
        };
        let result = read(&r);
        if let (true, Some(res)) = (az.value_mu > 0.0, &result) {
            // 2手先の予測から外れた葉の点は -∞ なので除く
            let leaves: Vec<_> = res.leaves.iter().filter(|l| l.score.is_finite()).collect();
            if !leaves.is_empty() {
                let feats: Vec<_> = leaves.iter().map(|l| encode(&leaf_root(&r, l), Vec::new())).collect();
                let values = self.model.run(&feats.iter().collect::<Vec<_>>()).map_err(io::Error::other)?;
                let scored: Vec<_> =
                    leaves.iter().zip(&values).map(|(l, v)| (l.first, l.score, l.score + az.value_mu * 10.0 * v.value[1])).collect();
                if let Some(first) = pick_with_value(&res.candidates, &scored) {
                    return Ok(Some(first));
                }
            }
        }
        let first = |s: tetrisai_engine::SearchResult| s.candidates.first().map(|c| c.mv.placement);
        // 絞った手で読めなければ(序盤のテンプレの縛りと重ならない時など)、絞らずに読む
        Ok(result.and_then(first).or_else(|| read(root).and_then(first)).or(Some(best)))
    }
    fn thinks_in_background(&self) -> bool {
        false
    }
    fn name(&self) -> String {
        self.label.clone()
    }
    fn template_name(&self) -> Option<String> {
        self.inner.template_name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetrisai_core::Board;

    #[test]
    fn 方策は来うるミノごとの確率の平均になる() {
        let out = |policy: &[f32]| Output { value: [0.0; 3], policy: policy.to_vec() };
        let one = mean_log_policy(&[out(&[3f32.ln() + 5.0, 5.0])]);
        assert!((one[0] - 0.75f32.ln()).abs() < 1e-5 && (one[1] - 0.25f32.ln()).abs() < 1e-5, "{one:?}");
        let two = mean_log_policy(&[out(&[3f32.ln(), 0.0]), out(&[0.0, 0.0])]);
        assert!((two[0] - 0.625f32.ln()).abs() < 1e-5 && (two[1] - 0.375f32.ln()).abs() < 1e-5, "{two:?}");
    }

    #[test]
    fn 価値を足した分は切り替えた後の候補にも効く() {
        let rules = Rules::ppt2();
        let moves = tetrisai_core::generate(&Board::default(), Piece::T, rules.spawn());
        let (a, b, c) = (moves[0], moves[1], moves[2]);
        let leaves = [
            (a.placement, 10.0, 11.0),
            (a.placement, 9.0, 9.0),
            (b.placement, 8.0, 12.0),
        ];
        let pick = |list: &[(tetrisai_core::Move, f32)]| {
            pick_with_value(&list.iter().map(|&(mv, score)| Candidate { mv, score }).collect::<Vec<_>>(), &leaves)
        };
        // 葉から作ったままの候補: 価値を足した点が一番高い葉(12点)の1手目
        assert_eq!(pick(&[(a, 10.0), (b, 8.0)]), Some(b.placement));
        // 最後の NEXT に合わせて切り替えた候補: a は 20 + 1、b は 15 + 4
        assert_eq!(pick(&[(a, 20.0), (b, 15.0)]), Some(a.placement));
        // 葉の無い1手目は比べられないので選ばない
        assert_eq!(pick(&[(c, 99.0)]), None);
    }
}
