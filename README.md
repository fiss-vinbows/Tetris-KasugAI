# KasugAI(鎹)

![KasugAI のロゴ: 鎹と C-spin](docs/images/kasugai-cspin-brackets-v1.png)

ぷよぷよテトリス2 のテトリス対戦を対象にした、Rust 製の自作テトリスAIです。

支援ツール [UED(Universal Engine Dock)](https://github.com/fiss-vinbows/Universal_Engine_Dock) の思考エンジンとして使っています。Tetris Bot Protocol(TBP)に対応しています。

## 特徴

- **手作りの評価関数 + 自動調整**: ビーム探索の評価の重みを、自己対戦(SPSA)で調整します
- **C4W(中あけ REN)**: 中央4列をあけて積み、REN を切らさずに発火します
- **Tスピン**: TSD・TST・C-spin の形や、テトリスと TSD のどちらでも撃てる形を評価します
- **開幕の作戦**(`--opening`):
  - TD系テンプレ(テトリス堂の図。TST→TSD→パフェまで続けます)
  - 開幕TSD・種3C4W
  - 開幕パフェ(最初の10ミノで4段を消す。見えていないミノの来方も試して、パフェできる見込みが一番高い置き方を選びます)
- **相手を見た作戦**: 相手の盤面と予告から、C4W で対抗するか早撃ちするかを選びます。TDテンプレの途中で速攻を受けたら、
  TSD の後に C4W へ移ります
- **実機に合わせた対戦シミュレーター**: 壁に止められる手、キー入力・ソフトドロップ・消去の演出にかかる時間、
  実機に合わせたおじゃまの穴の列の変わり方を再現できます

## 強さ

2026-11-28 に、対戦シミュレーターの規則を実機に合わせて直しました。

- 両者に別のミノ列を配る(以前は両者が同じミノ列で、同じ開幕テンプレートだと同じ手を打っていた)
- REN の攻撃は、消すたびに相手へ送る(以前は REN が終わってからまとめて送っていた。実機は1REN ごとにせり上がりが増える)
- 時間ありの対局で、両者が同じ瞬間に置いて同時に詰まることをなくした

新しい規則での Cold Clear 2 との対戦です(CC2 の思考 100 ms、`--timed`、壁に止められる再現あり、256局ずつ)。
勝率は引き分けを除いて数えています。引き分けは、手数の上限まで決着しなかった局です。

| 開幕 | 打ち方(重み) | 局数 | 勝ち / 負け / 引き分け | 勝率 | 95%信頼区間 | 以前の規則(同じ条件) |
|---|---|---:|---:|---:|---:|---:|
| TDテンプレ(`td`) | B2B 重視(`b2b`) | 256 | 142 / 95 / 19 | **59.9%** | 53.6〜65.9% | 51.0% |
| 種3C4W(`seed3`) | 標準(`run16`) | 256 | 156 / 76 / 24 | **67.2%** | 61.0〜73.0% | 75.1% |

規則を直すと、C4W(種3)は下がり、TDテンプレで打つ B2B 重視は上がりました。以前の規則では、REN の攻撃がまとめて届くこと
と、両者が同じミノを引くことが、C4W に有利に働いていました。

```bash
target/release/tetrisai-arena.exe --games 256 --a-weights config/weights/b2b.toml --a-opening td --block-margin 1 --timed --threads 12
```

### Fenrir

`fenrir` は、Garruk から学習し直し、まだ見えていない NEXT を予測する読みを足した重みです(2026-12-24、v1.3.0)。Cold Clear 2 より手ごわい lemon-tea-2 に勝つことを目標にしました。

- **見えていない NEXT の予測**: 実機では、最後の NEXT は手を決める直前まで見えません。そこで、来うるミノごとの答えを先に用意しておき、見えた瞬間に使います(`next_table`)。その先に来るミノも2手先まで予測します(`speculate`・`speculate_deep`)
- **C4W の組み方**: C4W を組む間の重みを選び直し、その間は探索の幅を32までにしました(`width_cap`)
- **弱い消去を減らす**: ただの1〜2段消しを減らし、T を TSD に使う配分にしました

思考エンジンも直しました。

- 新しい NEXT が届いた時に、深く読んだ手を浅い手で上書きしていた不具合を直しました
- 置き場所の生成と形の判定を速くし、探索全体が約2倍の速さになりました(選ぶ手は同じ)
- 攻撃の行数と届くまでの時間を、実機のログに合わせました(REN の攻撃は 10〜12REN が4行・13REN から5行、パフェは REN と B2B を足さず10行)

成績は次のとおりです(どれも開幕 `td`)。対戦シミュレーターは、どちらかが倒れるまで、1手 0.1秒で、NEXT を実機と同じ順番で渡して打ちました。シミュレーターの規則も実機に合わせ直したので、以前の版の数字とは比べられません。

- 対戦シミュレーター: lemon-tea-2 に132局で **84.8%**(95%信頼区間 78〜90%)、Cold Clear 2 に66局で **93.9%**(同 85〜98%)
- 実機(ぷよテト2、UED の全自動、相手は lemon-tea-2): 10勝1敗、置きミス 0回(2,569手)。その前の12局は6勝6敗でした。ラインを消した後の手を、最後の NEXT が見える前に決めてしまう全自動の不具合があり、直した後が10勝1敗です

ただの1〜2段消しは、まだ lemon-tea-2 より多く(100手あたり 2.0回 対 1.3回)、C4W を高く積んだ所で相手のパフェを受けると負けやすい弱点も残っています。

開幕は `td` で使います(`--opening td+style=fenrir`)。

### Garruk

`garruk` は、Birds に、実機で見つかった癖の直しを足した重みです(2026-12-20、v1.2.4)。

- **長い REN を切らない**: 7回以上続いている REN を、まだ消せる手があるうちに切る手を減点します(`ren_cut_on`)
- **空中で止める手を使わない**: ソフトドロップの途中で止めて横へ入れる手は、実機で置きミスになったことがあるので使いません(`mid_air_stop`)
- **C4W の組み方**: C4W を組む間の重みに、低い時の弱い消去の減点(`low_clear`)、壁の穴の減点(`side_hole`)、相手がパフェを狙える時の警戒(`pc_guard`)を足しました

対戦シミュレーター(開幕 `td`、相手は Cold Clear 2 の思考 100ms、どちらかが倒れるまで打つ条件)では 512局で 82.4% で、Birds(256局で 82.8%)とほぼ同じでした。実機(ぷよテト2、UED の全自動、開幕 `td`、相手は Cold Clear 2)では、`pc_guard` を足す前の重みで 10勝2敗、置きミス 0回(2,775手)でした。

開幕は `td` で使います(`--opening td+style=garruk`)。

### Birds

`birds` は、Noel に次の評価を足した重みです(2026-12-19、v1.2.3)。

- **中盤の C4W**: 開幕だけでなく中盤でも、自分が4段以下で予告が無ければ、C4W 専用の重みに切り替えて組み直します(`c4w_mid_height = 4` と `[c4w_open]`)
- **REN を撃ち切る**: C4W を撃っている途中で REN を切る手と、すぐ切れる REN に弱い消去を使う手を減点します
- **中盤の TST**: T を発火以外に使わないと組めない溝を減点します
- **相手のパフェへの警戒**: 相手がパフェを狙える時は、自分の盤面を低く保ちます
- **とどめ**: 1回の消去で届く攻撃で倒せるかを見ます(届かない TSD を相殺に使わないようにするため)

成績は次のとおりです(相手は Cold Clear 2)。対戦シミュレーターは、どちらかが倒れるまで打つ条件(両者の合計で3000手まで)で測りました。以前の版の数字とは測る条件が違うので、直接は比べられません。

- 対戦シミュレーター(開幕 `seed3`・300局): **89.3%**。Cold Clear 2 が置けない手を出して負けになった126局を除くと 82.2%
- 対戦シミュレーター(開幕 `td`・100局): **85.0%**。同じく32局を除くと 77.9%
- 実機(ぷよテト2、UED の全自動、開幕 `seed3`): 2勝0敗、置きミス 0回(554手)

開幕は `seed3` か `td` で使います(`--opening seed3+style=birds`、`--opening td+style=birds`)。

### Noel

`noel` は、Edge に次の評価を足し、対戦学習室で学習した重みです(2026-12-16、v1.2.2)。

- **C4W**: 高さだけでなく組み切るまでの安全度で狙い、危ない時は早めに REN を撃ち始めます
- **T字のくぼみ**: 手数をかけて埋めてテトリスにするより、TSD に使います
- **開幕の TDテンプレ**: 2巡目以降の手を、TSD・パフェまで届く見込みで選びます(1人で組ませた400局で、パフェが 52.5% → 60.2%)
- **高い盤面での井戸**: 深すぎる井戸に点を付けず、I を待って積み上がる形を減らします
- **テトリスの先延ばし**: 高さ8段以上では、I を持っていて打てるテトリスを打たない1手ごとに減点します(`tetris_wait = -2`)。実機で見送った高い場面128個のうち、すぐ打つ数が 43 → 106 に増えました

成績は次のとおりです。どちらも、最後の「テトリスの先延ばし」の減点を足す前の重みで測っています。足した後の Cold Clear 2 との対局はまだです。

- 学習室の判定(開幕 `td`・1000局・引き分けは0.5点): 66.2%
- 実機(ぷよテト2、UED の全自動): Cold Clear 2 に5勝2敗、置きミス 0回(確認できた3056手)

開幕は `td` で使います(`--opening td+style=noel`)。

### Edge

`edge` は、Rocbouquet に「TST を撃てる時はすぐ撃つ」(`tst_fire_now = true`)を足した重みです(2026-12-13、v1.2.1)。
今のミノか HOLD の T で TST を撃てる時は、1手目に必ず TST を撃ちます(序盤のテンプレの間を除く)。
それまでの重みは、予告が来ていて相手が高いと、相殺を外して TST を後の手に回していました。TST の溝を残したままにすると、せり上がった時に危なくなり、テトリスとも両立しません。

- 対戦シミュレーター(開幕 `td`・Cold Clear 2 の思考 100ms・同じミノ列で500局ずつ): Edge 70.0%・縛りなし(Rocbouquet と同じ動き)71.0%(引き分けを除く。差は揺れの範囲で、強さは同じ)
- シミュレーターでは TST の多くが開幕テンプレの中で撃たれるので、この縛りが効く場面は少なく、TST・TSD・テトリスの数もほぼ同じです
- 重みにコードネーム(`codename = "Edge"`)を書くと、bot は TBP の info で「KasugAI_Edge」と名乗ります(UED のネームプレートに出ます。Rydia・Kain・Rocbouquet も同じ)

開幕は `td` で使います(`--opening td+style=edge`)。

### Rocbouquet

`rocbouquet` は、Kain にテトリスの井戸の列の位置の減点を足した重みです(2026-12-09、v1.2.0)。
井戸が端の列だと、井戸の上に T の溝を作る TSD ドネイトが組めません。端から2列目だと、外側の1列が幅1の溝になり、テトリスに使う I と取り合います。
そこで、井戸(一番低い列)が端の列なら `well_edge = -1`、端から2列目なら `well_second = -0.5` を、井戸の深さ1段ごと(4段まで)に付け、井戸を端から3〜5列目に寄せています。

- 対戦シミュレーター(開幕 `td`・Cold Clear 2 の思考 100ms・同じミノ列で1000局): Rocbouquet 74.9%・Kain 74.8%(引き分けを除く。強さは同じ)
- TSD は1局あたり 3.35 → 3.68 回に増え、テトリスは 4.41 → 4.22 回に減ります
- 減点を倍(`-2`・`-1`)にすると、同時に測った Kain より 2.1点低く出ました(70.3%・72.4%)

開幕は `td` で使います(`--opening td+style=rocbouquet`)。

### Kain

`kain` は、Rydia に C-Spin(TST→TSD)の屋根を作る読み(`c_spin_roof = 1`)を足した重みです(2026-12-08、v1.1.0)。
5〜6手の探索では C-Spin が完成しないので、屋根まで置いてあり残りを3つまでのミノで埋め切れる骨組みに点を付け、屋根の下の T の空きを穴として数えないようにしています。

- 対戦シミュレーター(開幕 `td`・Cold Clear 2 の思考 100ms・同じミノ列で1000局): Kain 74.4%・Rydia 70.9%(引き分けを除く。差は揺れの範囲で、同程度の強さ)
- TST は1局あたり 1.0 → 1.1 回に増えます

開幕は `td` で使います(`--opening td+style=kain`)。

### Rydia

`rydia` は、B2B 重視(`b2b`)から始めて、新しい規則で KasugAI どうしの自己対戦(SPSA)で調整した重みです(2026-12-01)。
自己対戦で強くなった向きが Cold Clear 2 にも効くかを、10世代ごとに Cold Clear 2 と打って確かめながら育てました。

- 対戦シミュレーター(探索幅 64・開幕 `td`)で、Cold Clear 2 と固定のミノ列で1000局打って 65.5%(引き分けは0.5点)
- 実機(ぷよテト2、UED の全自動、開幕 `td`)で、Cold Clear 2 に5勝1敗(6局)。置きミスは確かめられた2,695手で0回

開幕は学習と同じ `td` で使います(`--opening td+style=rydia`)。

### 以前の規則での記録

以下は、規則を直す前(2026-11-14〜15、2e494d4 以降の探索)の記録です。上の表とは比べられません。

| 開幕 | 打ち方(重み) | CC2 の思考 | 局数 | 勝ち / 負け / 引き分け | 勝率 | 95%信頼区間 |
|---|---|---:|---:|---:|---:|---:|
| 既定 | 標準(`run16`) | 100 ms | 600 | 294 / 303 / 3 | 49.2% | 45.3〜53.2% |
| 既定 | B2B 重視(`b2b`) | 100 ms | 300 | 169 / 130 / 1 | 56.5% | 50.9〜62.0% |
| 種3C4W(`seed3`) | 標準(`run16`) | 100 ms | 1380 | 1065 / 315 / 0 | 77.2% | 74.9〜79.3% |
| 種3C4W(`seed3`) | CC2 専用(`cc2_c4w`) | 100 ms | 600 | 480 / 120 / 0 | **80.0%** | 76.6〜83.0% |
| 種3C4W(`seed3`) | 標準(`run16`) | 300 ms | 540 | 402 / 138 / 0 | 74.4% | 70.6〜77.9% |
| 種3C4W(`seed3`) | CC2 専用(`cc2_c4w`) | 300 ms | 300 | 238 / 62 / 0 | 79.3% | 74.4〜83.5% |

開幕を種3C4W(最初から C4W を組む)にすると、Cold Clear 2 には大きく勝ち越します。勝った局のほとんどは
REN 8 以上を撃っています。Cold Clear 2 の負けの1割ほどは、壁に止められて届かない手を返した「反則」です。

- 既定の開幕(TDテンプレか素の積み)では、標準の重みは互角、B2B 重視の重み(TSD の点を大きくし、相手の C4W には
  迎え撃つ)は勝ち越しています。打ち方は bot の `--opening` の `style=` で選べます(`config/weights/styles.toml`)。
- `cc2_c4w` は run16 から、開幕 seed3 で Cold Clear 2 と戦う局だけで自動調整した重みです(`tune --vs-cc2`)。
  同じミノ列で比べると run16 より勝ちますが、既定の開幕では run16 より下がる向き(43.7% 対 47.3%、300局)なので、
  seed3 で Cold Clear 2 と戦う時の専用です。`styles.toml` の打ち方には入れていません。
- 開幕に開幕パフェを混ぜる(`seed3+pco`)と 58.3%、TD・TSD・種3 から選ぶ(`random`)と 54.6% に下がりました(240局ずつ)。

次のコマンドで同じ対戦ができます(重みと開幕を表に合わせて変えます。CC2 の思考は `--think-ms 300`)。

```bash
target/release/tetrisai-arena.exe --games 600 --a-weights config/weights/run16.toml --block-margin 1 --timed --adjudicate
```

```bash
target/release/tetrisai-arena.exe --games 600 --a-weights config/weights/cc2_c4w.toml --a-opening seed3 --block-margin 1 --timed --adjudicate --seed 3001
```

対戦シミュレーターの規則を実機に合わせて直したため(REN 中もせり上がる・おじゃまの穴の列が行ごとに変わる)、以前の
「77.1%」(`run11_cut20`、v0.1.0 の頃の規則)とは比べられません。

シミュレーターの結果で、実機(ぷよテト2)での勝率ではありません。

## 名前の由来

鎹(かすがい)は、両端が尖った「コ」の字型の金属製の釘です。逆向きにするとテトリスの **C-spin** の形によく似ています。C-spin は TST→TSD を組むための技術思想そのもので、このAIにも積極的に採用してもらう意図を込めました。

末尾を大文字にした(Kasugai ではなく **KasugAI**)のは、AI であることを主張するためです。

## 使い方

Rust のツールチェインが必要です。

```bash
cargo build --release -p tetrisai-bot
```

`target/release/tetrisai-bot.exe` ができます。標準入出力で TBP を話すので、TBP に対応したクライアントから起動します。重みは `--config` で渡します。

```bash
target/release/tetrisai-bot.exe --config config/weights/run16.toml --opening no_c4w
```

`--opening` の値は `default`・`random`・`no_c4w`(開幕C4Wを除く)・`td`・`tsd`・`seed3`・`pco`(開幕パフェ)・`ban_c4w`(開幕も中盤も C4W を組まない。相手の C4W には早撃ちで答える)です。

細かく選ぶ時は「`td+tsd+seed3+pco`」のように開幕を `+` でつなぎます(対局ごとに均等に選ぶ。`pco` は組める見込みがあれば先に狙う。何も選ばない時は `plain`)。`no_mid_c4w` を足すと中盤も C4W を使いません(開幕C4W を選んだ局を除く)。`style=名前` を足すと、`--config` と同じフォルダの `styles.toml` で引いた重み(`standard` は run16、`b2b` は B2B 重視、`rydia` は Rydia、`kain` は Kain、`rocbouquet` は Rocbouquet、`edge` は Edge、`noel` は Noel、`birds` は Birds、`garruk` は Garruk、`fenrir` は Fenrir)を `--config` の代わりに読みます(例: `--opening td+tsd+no_mid_c4w+style=b2b`)。ほかのオプションは `crates/bot/src/main.rs` の先頭に書いてあります。

[UED](https://github.com/fiss-vinbows/Universal_Engine_Dock) には KasugAI の bot と重みが同梱されています。新しい版は [Releases](https://github.com/fiss-vinbows/Tetris-KasugAI/releases) に、UED に登録して使う思考エンジンとして置いています(v1.0.0 から。それより前は TBA のプラグインでした)。zip の中の README.txt の手順で、UED の「エンジンの登録…」から同梱の KasugAI を差し替えます。配布物は `python tools/package_engine.py <版> <コードネーム>` で作ります。

### 重み

| ファイル | 内容 |
|---|---|
| `config/weights/run16.toml` | 標準([UED](https://github.com/fiss-vinbows/Universal_Engine_Dock) に同梱している重み) |
| `config/weights/run16_shape.toml` | run16 + テトリスと TSD の両対応の形を良形にする・パフェの後に C4W に向かわない |
| `config/weights/run17_td.toml` | TDテンプレを前提にした重み(`--opening td` で使う。速攻を受けたら TSD の後に C4W へ) |
| `config/weights/run16_rush.toml` | 相手が C4W を目指したら、C4W で対抗せずに攻撃で潰す(早撃ち) |
| `config/weights/cc2_c4w.toml` | 開幕 `seed3` で Cold Clear 2 と戦う専用(run16 から CC2 相手に自動調整) |
| `config/weights/rydia.toml` | Rydia(b2b から新しい規則の自己対戦で調整。開幕 `td` で使う) |
| `config/weights/kain.toml` | Kain(Rydia + C-Spin の屋根の読み。開幕 `td` で使う。v1.1.0 のおすすめ) |
| `config/weights/rocbouquet.toml` | Rocbouquet(Kain + 井戸の列の位置の減点。開幕 `td` で使う。v1.2.0 のおすすめ) |
| `config/weights/edge.toml` | Edge(Rocbouquet + TST を撃てる時はすぐ撃つ。開幕 `td` で使う。v1.2.1 のおすすめ) |
| `config/weights/noel.toml` | Noel(Edge に C4W の安全度・開幕の見通し・井戸とテトリスの先延ばしの評価を足して学習。開幕 `td` で使う。v1.2.2 のおすすめ) |
| `config/weights/birds.toml` | Birds(Noel に中盤でも C4W を組み直す仕組みなどを足したもの。開幕 `seed3` か `td` で使う。v1.2.3 のおすすめ) |
| `config/weights/garruk.toml` | Garruk(Birds に、長い REN を切らないなど、実機で見つかった癖の直しを足したもの。開幕 `td` で使う。v1.2.4 のおすすめ) |
| `config/weights/fenrir.toml` | Fenrir(Garruk から学習し直し、まだ見えていない NEXT の予測を足したもの。開幕 `td` で使う。v1.3.0 のおすすめ) |

古い重みも、調べた時の記録として残しています。どれが何かは各ファイルの先頭にあります。

## 構成

| 場所 | 内容 |
|---|---|
| `crates/core/` | 盤面(ビットボード)・ミノ・SRS・手の生成・ルール(攻撃量・B2B・REN) |
| `crates/engine/` | 評価関数・ビーム探索・開幕と作戦の選択 |
| `crates/bot/` | TBP 互換の実行ファイル `tetrisai-bot.exe` |
| `crates/arena/` | 対戦シミュレーター `tetrisai-arena.exe`、自動調整 `tune`、C4W の集計 `c4w_audit` |
| `config/rules/ppt2.toml` | ぷよテト2のルールの数値(「暫定」は実機で要確認) |
| `config/weights/` | 評価の重み |
| `tools/` | Cold Clear 2・TBA との突き合わせなどの道具 |
| `input/` | TBA のシミュレーターで作った局面の画像(局面テストの元) |
| `docs/images/` | README のロゴの画像 |

## 開発

```bash
cargo test
```

### 対戦シミュレーター

既定は、このAI 対 Cold Clear 2 です。オプションは `crates/arena/src/main.rs` の先頭に書いてあります。

```bash
cargo build --release
target/release/tetrisai-arena.exe --games 300 --a-weights config/weights/run16.toml --block-margin 1 --timed --adjudicate
```

- `--block-margin 1`: 壁に止められる手を再現します
- `--a-opening` / `--b-opening`: 序盤の作戦(bot の `--opening` と同じ値)
- `--a-time-pct` / `--b-time-pct`: 手の時間の倍率(人の相手の遅さを再現します)
- `--b-incoming-lag`: 予告に気づくまでの遅れ(手の数)
- 環境変数 `ARENA_TRACE=<種>|all`: 1手ずつの様子を標準エラーに出します
- `--timed`: 実機ログに合わせた時間を数え、遅れている側だけが置きます(ソフトドロップや消去の演出の遅さを再現します)
- 重み同士を比べる時は `--b target/release/tetrisai-bot.exe --b-weights <TOML>` を足します。少ない局数では偶然の差が出るので、`--seed` を変えても確かめます

Cold Clear 2 と対戦するには、隣のフォルダに `../Tetris/external/cold-clear-2` が必要です(`--b` で別の場所も指定できます)。

### 評価の重みの自動調整

SPSA で調整します。途中経過は `--out` のフォルダに保存され、続きから再開できます。オプションは `crates/arena/src/bin/tune.rs` の先頭に書いてあります。

```bash
target/release/tune.exe --out records/tune_new --init config/weights/run16.toml --hours 2 --width 128 --games 64 --block-margin 1
```

### C4W の使い方の集計

発火できた割合や、REN を切った手の数を数えます。オプションは `crates/arena/src/bin/c4w_audit.rs` の先頭に書いてあります。

```bash
target/release/c4w_audit.exe --weights config/weights/run16.toml --games 200 --block-margin 1
```

### 突き合わせ

手の生成を Cold Clear 2 と比べます(`../Tetris/external/cold-clear-2` が必要です)。

```bash
cargo run --release --manifest-path tools/crosscheck-cc2/Cargo.toml -- 3000 1 tall
```

SRS の到達判定を TBA と比べます(TBA の venv の Python で実行します)。

```bash
../Tetris/venv/Scripts/python.exe tools/crosscheck_tba.py 400 1
```

TBA のクライアントのテストを bot で実行します(TBA のコードは書き換えません)。

```bash
../Tetris/venv/Scripts/python.exe tools/tba_harness.py test
```

TBA の自己対戦を Cold Clear 2 と bot で並べて比べます。

```bash
../Tetris/venv/Scripts/python.exe tools/tba_harness.py selfplay --seeds 5 --max-moves 100 --think-seconds 0.3
```

手の生成の速さを測ります。

```bash
cargo run --release --example bench_movegen
```

## UED との関係

[UED(Universal Engine Dock)](https://github.com/fiss-vinbows/Universal_Engine_Dock) は、ぷよテト2の盤面を画面から読み取り、選んだ思考エンジンの次の手を表示する別のプロジェクトです。KasugAI の bot と重みを同梱しています。bot を作り直す時は、UED が古い exe を使っていないか確かめてください。古い exe は新しい重みの項目を読めずにエラーになります。

開発の道具の一部(`tools/crosscheck_tba.py`・`tools/tba_harness.py`・`input/`)は、前に使っていた [TBA(Tetris Beginner Assistance)](https://github.com/fiss-vinbows/Tetris-Beginner-Assistance) を、このリポジトリの隣のフォルダ(`../Tetris`)に置く前提です。

## ライセンス

[MIT License](LICENSE) です。

ぷよぷよテトリス2 とは関係のない、個人の非公式プロジェクトです。「ぷよぷよテトリス」は株式会社セガの商標です。
Tetris® は The Tetris Company の商標です。オンライン対戦など、ほかの人と対戦する場で自動操作に使わないでください。
