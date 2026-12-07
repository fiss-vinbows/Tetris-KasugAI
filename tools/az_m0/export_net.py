"""M0: 学習していない試しのネットワークを ONNX に書き出す(docs/ALPHAZERO_DESIGN.md 5章)。

形:
  board  : (B, 4, 24, 10)  自分の埋まり・補助2枚・相手の埋まり
  vec    : (B, 96)         ミノ・自分と相手の状態・序盤
  cells  : (B, M, 4) int64 手ごとに置く4マスの番地(0..239)
  kinds  : (B, M)    int64 手の種類(HOLD・回転・Tスピン・消える行数をまとめた番号 0..63)
出力:
  value  : (B, 3)  勝ち負け・火力の差・あふれる確率
  policy : (B, M)  手ごとの点

使い方: python export_net.py 出力先.onnx ブロック数 チャンネル数 [手の数M] [fp16]
  fp16 を付けると中の計算を半精度にする(入出力は float32 のまま)。
"""
import sys

import torch
import torch.nn as nn

H, W = 24, 10
VEC = 96
KINDS = 64


class Block(nn.Module):
    def __init__(self, c):
        super().__init__()
        self.c1 = nn.Conv2d(c, c, 3, padding=1)
        self.c2 = nn.Conv2d(c, c, 3, padding=1)

    def forward(self, x):
        y = torch.relu(self.c1(x))
        return torch.relu(x + self.c2(y))


class Half(nn.Module):
    """入出力は float32 のまま、中だけ半精度で計算する包み。"""

    def __init__(self, net):
        super().__init__()
        self.net = net.half()

    def forward(self, board, vec, cells, kinds):
        value, policy = self.net(board.half(), vec.half(), cells, kinds)
        return value.float(), policy.float()


class Net(nn.Module):
    def __init__(self, blocks, ch):
        super().__init__()
        self.stem = nn.Conv2d(4, ch, 3, padding=1)
        self.vec = nn.Linear(VEC, ch)
        self.body = nn.Sequential(*[Block(ch) for _ in range(blocks)])
        # 価値の頭
        self.v_conv = nn.Conv2d(ch, 8, 1)
        self.v_fc = nn.Sequential(nn.Linear(8 * H * W + ch, 128), nn.ReLU(), nn.Linear(128, 3))
        # 方策の頭(手ごとに4マスの特徴を集める)
        self.kind = nn.Embedding(KINDS, ch)
        self.p_fc = nn.Sequential(nn.Linear(ch, ch), nn.ReLU(), nn.Linear(ch, 1))

    def forward(self, board, vec, cells, kinds):
        b = board.shape[0]
        v = torch.relu(self.vec(vec))
        x = torch.relu(self.stem(board) + v[:, :, None, None])
        x = self.body(x)
        # 価値
        vv = torch.relu(self.v_conv(x)).flatten(1)
        value = self.v_fc(torch.cat([vv, v], 1))
        # 方策: (B, C, 240) から手ごとの4マスを集めて足す
        feat = x.flatten(2).transpose(1, 2)  # (B, 240, C)
        m = cells.shape[1]
        idx = cells.reshape(b, m * 4, 1).expand(-1, -1, feat.shape[2])
        g = torch.gather(feat, 1, idx).reshape(b, m, 4, -1).sum(2)  # (B, M, C)
        g = g + self.kind(kinds)
        policy = self.p_fc(g).squeeze(-1)
        return value, policy


def main():
    out, blocks, ch = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    m = int(sys.argv[4]) if len(sys.argv) > 4 else 64
    fp16 = "fp16" in sys.argv[5:]
    torch.manual_seed(0)
    net = Net(blocks, ch).eval()
    params = sum(p.numel() for p in net.parameters())
    if fp16:
        net = Half(net).eval()
    b = 2
    args = (
        torch.rand(b, 4, H, W),
        torch.rand(b, VEC),
        torch.randint(0, H * W, (b, m, 4)),
        torch.randint(0, KINDS, (b, m)),
    )
    torch.onnx.export(
        net,
        args,
        out,
        input_names=["board", "vec", "cells", "kinds"],
        output_names=["value", "policy"],
        dynamic_axes={"board": {0: "b"}, "vec": {0: "b"}, "cells": {0: "b", 1: "m"}, "kinds": {0: "b", 1: "m"}},
        opset_version=17,
        dynamo=False,
    )
    # 1局面あたりの畳み込みの計算量(掛け算と足し算を2と数える)
    conv = (4 * ch + blocks * 2 * ch * ch) * 9 * H * W * 2
    print(f"{out}: blocks={blocks} ch={ch} fp16={fp16} params={params:,} conv_flops/局面={conv / 1e6:.0f}M")


if __name__ == "__main__":
    main()
