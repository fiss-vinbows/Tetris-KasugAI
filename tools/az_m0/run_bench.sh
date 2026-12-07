#!/bin/sh
# M0 の測定を動かす。DLL は既にある Python 環境などから読むだけでよい(何もインストールしない)。
#   ORT_DIR  : ONNX Runtime 1.26 以上の GPU 版(onnxruntime.dll・onnxruntime_providers_cuda.dll)のフォルダ
#              例: onnxruntime-gpu を入れた venv の site-packages/onnxruntime/capi
#   CUDA_DIR : CUDA 12.x と cuDNN 9 の DLL のフォルダ(RTX 50 系は CUDA 12.8 以上)
#              例: torch 2.7 以上 +cu128 を入れた venv の site-packages/torch/lib
# 使い方: ORT_DIR=... CUDA_DIR=... sh run_bench.sh <model.onnx> [cuda|trt|trt16|cpu] [スレッド数]
: "${ORT_DIR:?ORT_DIR を指定してください}"
: "${CUDA_DIR:?CUDA_DIR を指定してください}"
export PATH="$CUDA_DIR:$ORT_DIR:$PATH"
exec "$(dirname "$0")/bench/target/release/az_m0_bench.exe" "$(cygpath -w "$ORT_DIR")\\onnxruntime.dll" "$@"
