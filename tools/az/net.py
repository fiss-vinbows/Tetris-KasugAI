"""AlphaZero 型のネットワーク(docs/ALPHAZERO_DESIGN.md 5章)。入力の形は crates/az/src/lib.rs と合わせる。

入力:
  board : (B, 4, 24, 10)  自分の埋まり・自分の穴・せり上がりうる行・相手の埋まり
  vec   : (B, 96)         ミノ・自分と相手の状態・作戦・序盤
  cells : (B, M, 4) int64 手ごとに置く4マスの番地(y*10+x)
  kinds : (B, M)    int64 手の種類(ミノ・Tスピンの種類・HOLD を使うか)
出力:
  value  : (B, 3)  [勝つ確率の logit, 先30手の(攻撃 − 受けたおじゃま)/10, 30手以内に負ける確率の logit]
  policy : (B, M)  手ごとの点(合法でない手の扱いは呼ぶ側で)
"""
import torch
import torch.nn as nn

H, W = 24, 10
PLANES = 4
VEC = 96
KINDS = 64


class Block(nn.Module):
    def __init__(self, c):
        super().__init__()
        self.c1 = nn.Conv2d(c, c, 3, padding=1, bias=False)
        self.b1 = nn.BatchNorm2d(c)
        self.c2 = nn.Conv2d(c, c, 3, padding=1, bias=False)
        self.b2 = nn.BatchNorm2d(c)

    def forward(self, x):
        y = torch.relu(self.b1(self.c1(x)))
        return torch.relu(x + self.b2(self.c2(y)))


class Net(nn.Module):
    def __init__(self, blocks=6, ch=64, dropout=0.0):
        super().__init__()
        self.blocks, self.ch = blocks, ch
        self.stem = nn.Conv2d(PLANES, ch, 3, padding=1)
        self.vec = nn.Sequential(nn.Linear(VEC, 128), nn.ReLU(), nn.Linear(128, ch))
        self.body = nn.Sequential(*[Block(ch) for _ in range(blocks)])
        self.v_conv = nn.Conv2d(ch, 8, 1)
        self.v_fc = nn.Sequential(nn.Dropout(dropout), nn.Linear(8 * H * W + ch, 256), nn.ReLU(), nn.Dropout(dropout), nn.Linear(256, 3))
        self.kind = nn.Embedding(KINDS, ch)
        # 手の点: 4マスの特徴の和 + 手の種類 + 局面全体(平均)
        self.p_fc = nn.Sequential(nn.Linear(2 * ch, 128), nn.ReLU(), nn.Linear(128, 1))

    def forward(self, board, vec, cells, kinds):
        b = board.shape[0]
        v = self.vec(vec)
        x = torch.relu(self.stem(board) + v[:, :, None, None])
        x = self.body(x)
        vv = torch.relu(self.v_conv(x)).flatten(1)
        value = self.v_fc(torch.cat([vv, v], 1))
        feat = x.flatten(2).transpose(1, 2)  # (B, 240, C)
        m = cells.shape[1]
        idx = cells.reshape(b, m * 4, 1).expand(-1, -1, feat.shape[2])
        g = torch.gather(feat, 1, idx).reshape(b, m, 4, -1).sum(2) + self.kind(kinds)
        ctx = x.mean((2, 3))[:, None, :].expand(-1, m, -1)
        policy = self.p_fc(torch.cat([g, ctx], 2)).squeeze(-1)
        return value, policy
