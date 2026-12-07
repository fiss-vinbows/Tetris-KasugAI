//! ネットワークの推論(ONNX Runtime・CUDA)。
//!
//! ONNX Runtime の DLL は環境変数 `KASUGAI_ORT_DLL` の場所から実行時に読む(リンクしない)。
//! CUDA・cuDNN の DLL は PATH に置く。`KASUGAI_AZ_CPU=1` なら GPU を使わない。

use std::sync::OnceLock;

use ort::ep;
use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;

use crate::{Features, H, PLANES, VEC, W};

static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

fn environment() -> Result<&'static Environment, String> {
    ENV.get_or_init(|| {
        let dll = std::env::var("KASUGAI_ORT_DLL").map_err(|_| "環境変数 KASUGAI_ORT_DLL に onnxruntime.dll の場所を入れる".to_string())?;
        ort::init_from(&dll).map_err(|e| format!("{dll} を読めない: {e}"))?.build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// 1局面の推論の結果
#[derive(Clone, Debug)]
pub struct Output {
    /// [勝つ確率の logit, 先30手の(攻撃 − 受けたおじゃま)/10, 30手以内に負ける確率の logit]
    pub value: [f32; 3],
    /// 手ごとの点(`Features::moves` と同じ順)
    pub policy: Vec<f32>,
}

pub struct Model {
    session: Session,
}

impl Model {
    pub fn load(path: &str) -> Result<Model, String> {
        let env = environment()?;
        let b = Session::builder(env).map_err(|e| e.to_string())?;
        let b = b.with_optimization_level(GraphOptimizationLevel::Level3).map_err(|e| e.to_string())?;
        let mut b = if std::env::var("KASUGAI_AZ_CPU").is_ok_and(|v| v == "1") {
            b.with_intra_threads(1).map_err(|e| e.to_string())?
        } else {
            b.with_execution_providers([ep::CUDA::default().with_tf32(true).build().error_on_failure()]).map_err(|e| e.to_string())?
        };
        let session = b.commit_from_file(path).map_err(|e| format!("{path}: {e}"))?;
        Ok(Model { session })
    }

    /// まとめて推論する
    pub fn run(&mut self, batch: &[&Features]) -> Result<Vec<Output>, String> {
        let n = batch.len();
        let m = batch.iter().map(|f| f.moves.len()).max().unwrap_or(0).max(1);
        let mut board = Vec::with_capacity(n * PLANES * H * W);
        let mut vec = Vec::with_capacity(n * VEC);
        let mut cells = vec![0i64; n * m * 4];
        let mut kinds = vec![0i64; n * m];
        for (i, f) in batch.iter().enumerate() {
            board.extend(f.board.iter().map(|&x| x as f32));
            vec.extend_from_slice(&f.vec);
            for (j, &c) in f.cells.iter().enumerate() {
                cells[i * m * 4 + j] = c as i64;
            }
            for (j, &k) in f.kinds.iter().enumerate() {
                kinds[i * m + j] = k as i64;
            }
        }
        let e = |e: ort::Error| e.to_string();
        let out = self
            .session
            .run(ort::inputs![
                "board" => Tensor::from_array(([n, PLANES, H, W], board)).map_err(e)?,
                "vec" => Tensor::from_array(([n, VEC], vec)).map_err(e)?,
                "cells" => Tensor::from_array(([n, m, 4], cells)).map_err(e)?,
                "kinds" => Tensor::from_array(([n, m], kinds)).map_err(e)?,
            ])
            .map_err(e)?;
        let (_, value) = out["value"].try_extract_tensor::<f32>().map_err(e)?;
        let (_, policy) = out["policy"].try_extract_tensor::<f32>().map_err(e)?;
        Ok(batch
            .iter()
            .enumerate()
            .map(|(i, f)| Output {
                value: [value[i * 3], value[i * 3 + 1], value[i * 3 + 2]],
                policy: policy[i * m..i * m + f.moves.len()].to_vec(),
            })
            .collect())
    }
}
