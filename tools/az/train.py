"""M1 の蒸留: az_record の記録から、今の探索(Rydia)の手と局の行方をまねて学ぶ。

使い方: python train.py --data a.bin [b.bin ...] --out model.pt [--epochs 4] [--blocks 6] [--ch 64]
         [--onnx model.onnx]
最後の 5% の局面(記録の後ろ)を確かめ用に取っておき、方策の一致率と価値の当たり具合を出す。
"""
import argparse
import json
import math
import time

import numpy as np
import torch
import torch.nn.functional as F

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import data  # noqa: E402
from net import Net  # noqa: E402

# 探索の点を確率に直す温度(1位と2位の点の差は中央値で約 2.8)
TEMPERATURE = 3.0
# 方策の目標: 選んだ手を (1 − SOFT)、残りは探索の点の softmax で SOFT を分ける
SOFT = 0.3


def to_tensors(rec, dev):
    n = torch.from_numpy(rec["n"].astype(np.int64)).to(dev)
    m = int(n.max())
    board = torch.from_numpy(rec["board"].astype(np.float32)).to(dev)
    vec = torch.from_numpy(np.ascontiguousarray(rec["vec"])).to(dev)
    cells = torch.from_numpy(rec["cells"][:, :m].astype(np.int64)).to(dev)
    kinds = torch.from_numpy(rec["kinds"][:, :m].astype(np.int64)).to(dev)
    scores = torch.from_numpy(np.ascontiguousarray(rec["scores"][:, :m])).to(dev)
    chosen = torch.from_numpy(rec["chosen"].astype(np.int64)).to(dev)
    legal = torch.arange(m, device=dev)[None, :] < n[:, None]
    # 目標の分布
    soft = torch.softmax(torch.where(torch.isfinite(scores), scores / TEMPERATURE, torch.full_like(scores, -1e9)), 1)
    target = soft * SOFT
    target[torch.arange(len(chosen), device=dev), chosen] += 1 - SOFT
    vt = torch.stack([
        torch.from_numpy(rec["result"].astype(np.float32)),
        torch.from_numpy(((rec["attack"] - rec["received"]) / 10.0).astype(np.float32)),
        torch.from_numpy(rec["topout"].astype(np.float32)),
    ], 1).float().to(dev)
    return (board, vec, cells, kinds), legal, target, chosen, vt


def losses(net, batch):
    x, legal, target, chosen, vt = batch
    value, logits = net(*x)
    logits = logits.masked_fill(~legal, -1e9)
    logp = torch.log_softmax(logits, 1)
    lp = -(target * logp).sum(1).mean()
    lw = F.binary_cross_entropy_with_logits(value[:, 0], vt[:, 0])
    lf = F.mse_loss(value[:, 1], vt[:, 1])
    lt = F.binary_cross_entropy_with_logits(value[:, 2], vt[:, 2])
    top1 = (logits.argmax(1) == chosen).float().mean()
    return lp, lw, lf, lt, top1


def evaluate(net, recs, dev, bs=1024):
    net.eval()
    sums = np.zeros(5)
    n = 0
    with torch.no_grad():
        for i in range(0, len(recs), bs):
            r = recs[i:i + bs]
            out = losses(net, to_tensors(r, dev))
            sums += np.array([float(o) for o in out]) * len(r)
            n += len(r)
    net.train()
    return sums / n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", nargs="+", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--onnx")
    ap.add_argument("--epochs", type=int, default=4)
    ap.add_argument("--blocks", type=int, default=6)
    ap.add_argument("--ch", type=int, default=64)
    ap.add_argument("--bs", type=int, default=512)
    ap.add_argument("--lr", type=float, default=2e-3)
    ap.add_argument("--pw", type=float, default=1.0, help="方策の損失の重み")
    ap.add_argument("--vw", type=float, default=1.0, help="価値の損失(3つ)の重み")
    ap.add_argument("--dropout", type=float, default=0.0, help="価値の頭の全結合の前の dropout")
    a = ap.parse_args()

    dev = "cuda"
    recs = np.concatenate([np.asarray(data.load(p)) for p in a.data])
    split = int(len(recs) * 0.95)
    train, valid = recs[:split], recs[split:]
    print(f"局面 学習 {len(train):,} / 確かめ {len(valid):,}")

    torch.manual_seed(0)
    net = Net(a.blocks, a.ch, a.dropout).to(dev)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=1e-4)
    steps = a.epochs * math.ceil(len(train) / a.bs)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=a.lr, total_steps=steps, pct_start=0.1)
    rng = np.random.default_rng(0)
    names = ["方策", "勝敗", "火力の差", "負け", "一致率"]
    log = []
    best = None
    started = time.time()
    for ep in range(a.epochs):
        order = rng.permutation(len(train))
        for i in range(0, len(order), a.bs):
            idx = np.sort(order[i:i + a.bs])
            lp, lw, lf, lt, _ = losses(net, to_tensors(train[idx], dev))
            loss = a.pw * lp + a.vw * (lw + lf + lt)
            opt.zero_grad()
            loss.backward()
            opt.step()
            sched.step()
        v = evaluate(net, valid, dev)
        row = {"epoch": ep + 1, "sec": round(time.time() - started), **{k: round(float(x), 4) for k, x in zip(names, v)}}
        log.append(row)
        print(json.dumps(row, ensure_ascii=False))
        # 価値の頭は覚え込みやすいので、確かめ用の「火力の差」の損失が一番低い周回を残す
        if best is None or v[2] < best[0]:
            best = (v[2], ep + 1, {k: t.detach().clone() for k, t in net.state_dict().items()})
    print(f"残す周回: {best[1]}(火力の差 {best[0]:.4f})")
    net.load_state_dict(best[2])
    torch.save({"blocks": a.blocks, "ch": a.ch, "dropout": a.dropout, "state": net.state_dict(), "log": log, "best_epoch": best[1]}, a.out)
    if a.onnx:
        net.eval().cpu()
        m = 8
        args = (torch.zeros(2, 4, 24, 10), torch.zeros(2, 96), torch.zeros(2, m, 4, dtype=torch.long), torch.zeros(2, m, dtype=torch.long))
        torch.onnx.export(net, args, a.onnx, input_names=["board", "vec", "cells", "kinds"], output_names=["value", "policy"],
                          dynamic_axes={k: {0: "b", 1: "m"} if k in ("cells", "kinds") else {0: "b"} for k in ["board", "vec", "cells", "kinds"]},
                          opset_version=17, dynamo=False)
        print("ONNX:", a.onnx)


if __name__ == "__main__":
    main()
