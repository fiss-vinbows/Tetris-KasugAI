//! AlphaZero 型のネットワークだけで指す bot(M1 の確かめ用。docs/ALPHAZERO_DESIGN.md)。
//!
//! 局面の追い方(序盤の作戦・作戦の層・予告)は `EngineAgent` をそのまま使い、手を選ぶ所だけを替える。
//! - 探索なし(`search` が None): 合法手の中で方策の点が一番高い手
//! - 探索あり: 方策の上位 `top_k` 手(0 なら全部)だけを1手目として、ビーム探索の点に λ × log(方策の確率) を足して読む
//!   (`Root::root_prior`。2026-12-04)

use std::io;

use tetrisai_az::infer::Model;
use tetrisai_az::{encode, leaf_root, legal_moves};
use tetrisai_core::{Piece, Placement, Rules};
use tetrisai_engine::{search, SearchOptions};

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
    /// 「探索の点 + μ × 先30手の(攻撃 − 受けたおじゃま)の予測(行)」が一番高い葉の1手目を指す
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
        let f = encode(root, moves);
        let out = self.model.run(&[&f]).map_err(io::Error::other)?;
        let policy = &out[0].policy;
        let best = policy.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap();
        let Some(az) = self.search else { return Ok(Some(f.moves[best].placement)) };
        // log softmax
        let max = policy[best];
        let log_z = max + policy.iter().map(|&x| (x - max).exp()).sum::<f32>().ln();
        let mut order: Vec<usize> = (0..policy.len()).collect();
        order.sort_by(|&a, &b| policy[b].total_cmp(&policy[a]));
        if az.top_k > 0 {
            order.truncate(az.top_k);
        }
        let mut r = root.clone();
        r.root_prior = order.iter().map(|&i| (f.moves[i].placement, az.lambda * (policy[i] - log_z))).collect();
        let options = SearchOptions { width: self.inner.width, max_depth: 6, speculate: self.inner.speculate };
        let result = search(&r, &options, &self.inner.weights, &self.rules, &|| false);
        if let (true, Some(res)) = (az.value_mu > 0.0, &result) {
            if !res.leaves.is_empty() {
                let feats: Vec<_> = res.leaves.iter().map(|l| encode(&leaf_root(&r, l), Vec::new())).collect();
                let refs: Vec<_> = feats.iter().collect();
                let values = self.model.run(&refs).map_err(io::Error::other)?;
                let best_leaf = res
                    .leaves
                    .iter()
                    .zip(&values)
                    .map(|(l, v)| (l, l.score + az.value_mu * 10.0 * v.value[1]))
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(l, _)| l.first);
                if best_leaf.is_some() {
                    return Ok(best_leaf);
                }
            }
        }
        let found = result.and_then(|s| s.candidates.first().map(|c| c.mv.placement));
        // 絞った手で読めなければ(序盤のテンプレの縛りと重ならない時など)、絞らずに読む
        let found = found.or_else(|| search(root, &options, &self.inner.weights, &self.rules, &|| false).and_then(|s| s.candidates.first().map(|c| c.mv.placement)));
        Ok(found.or(Some(f.moves[best].placement)))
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
