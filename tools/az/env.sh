# AlphaZero 型の道具を動かす前に読む: . tools/az/env.sh
# ORT_DIR・CUDA_DIR は tools/az_m0/run_bench.sh と同じ(ONNX Runtime 1.26 以上の GPU 版と、CUDA 12.8・cuDNN 9 の DLL)
: "${ORT_DIR:?ORT_DIR を指定してください}"
: "${CUDA_DIR:?CUDA_DIR を指定してください}"
export PATH="$CUDA_DIR:$ORT_DIR:$PATH"
export KASUGAI_ORT_DLL="$(cygpath -w "$ORT_DIR")\onnxruntime.dll"
