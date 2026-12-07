"""az_record の記録(crates/az の RECORD_BYTES バイト × 局面)を読む。形は crates/az/src/lib.rs と合わせる。"""
import json

import numpy as np

FORMAT_VERSION = 1
PLANES, H, W, VEC, MAX_MOVES = 4, 24, 10, 96, 192

DTYPE = np.dtype([
    ("board", np.uint8, (PLANES, H, W)),
    ("vec", "<f4", (VEC,)),
    ("n", "<u2"),
    ("cells", np.uint8, (MAX_MOVES, 4)),
    ("kinds", np.uint8, (MAX_MOVES,)),
    ("scores", "<f4", (MAX_MOVES,)),
    ("chosen", "<u2"),
    ("attack", "<f4"),
    ("received", "<f4"),
    ("topout", "<f4"),
    ("result", "<f4"),
    ("ply", "<u2"),
])


def load(path):
    """記録を読む(メモリに写すだけで、全部は読み込まない)。"""
    meta = json.load(open(path + ".json", encoding="utf-8"))
    assert meta["format_version"] == FORMAT_VERSION, meta
    assert meta["record_bytes"] == DTYPE.itemsize, (meta["record_bytes"], DTYPE.itemsize)
    return np.memmap(path, dtype=DTYPE, mode="r")
