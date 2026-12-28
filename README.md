# KasugAI(鎹)

![KasugAI のロゴ: 鎹と C-spin](docs/images/kasugai-cspin-brackets-v1.png)

ぷよぷよテトリス2 のテトリス対戦を対象にした、Rust 製の自作テトリスAIです。

支援ツール [UED(Universal Engine Dock)](https://github.com/fiss-vinbows/Universal_Engine_Dock) の思考エンジンとして使っています。Tetris Bot Protocol(TBP)に対応しています。

最新版は **v1.3.1「Alice」**(2026-12-28)です。[Releases](https://github.com/fiss-vinbows/Tetris-KasugAI/releases) からダウンロードできます。

## 特徴

- **手作りの評価関数 + 自動調整**: ビーム探索で先を読み、置いた後の盤面に点を付けます。評価の重みは、対戦シミュレーターの対局の結果から自動で調整します
- **見えていない NEXT の予測**: 最後の NEXT が見える前に、来うるミノごとの答えを用意しておき、見えた瞬間に切り替えます。その先に来るミノも2手先まで予測します
- **C4W(中あけ REN)**: 中央4列をあけて積み、REN を切らさずに撃ちます。開幕だけでなく、中盤でも自分の盤面が低ければ組み直します
- **Tスピン**: TSD・TST の溝や、TST→TSD につながる C-spin の形を評価できます。どれだけ狙うかは重みで変わります(Alice は C-spin の形には加点していません)
- **開幕の作戦**(`--opening`):
  - TD系テンプレ(テトリス堂の図。TST→TSD→パフェまで続けます)
  - 開幕TSD・種3C4W
  - 開幕パフェ(最初の10ミノで4段を消す。見えていないミノの来方も試して、パフェできる見込みが一番高い置き方を選びます)
- **相手を見た作戦**: 相手が C4W を組み始めたら、自分も C4W で対抗するか、火力をためて迎え撃つかを選びます。相手がパフェを狙える時は、自分の盤面を低く保ちます
- **実機に合わせた対戦シミュレーター**: 壁に止められる手、キー入力・ソフトドロップ・消去の演出にかかる時間、攻撃の行数と届くまでの時間、
  おじゃまの穴の列の変わり方、NEXT が見える順番を再現できます

## 強さ

v1.3.1(Alice)の成績です。開幕はどれも TDテンプレ(`td`)です。

| 測った場所 | 相手 | 局数 | 成績 | 95%信頼区間 |
|---|---|---:|---:|---:|
| 対戦シミュレーター | [lemon-tea-2](https://github.com/citrus610/lemon-tea-2) | 264 | **89.8%** | 86〜93% |
| 対戦シミュレーター | [Cold Clear 2](https://github.com/MinusKelvin/cold-clear-2) | 198 | **93.9%** | 90〜96% |
| 実機(ぷよテト2、UED の全自動)※ | lemon-tea-2 | 22 | **20勝2敗** | 71〜99% |

- 対戦シミュレーターは、1手 0.1秒で、NEXT を実機と同じ順番で渡し、どちらかが倒れるまで打ちました。同じ条件で打つ方法は「[対戦シミュレーター](#対戦シミュレーター)」にあります
- ※ 実機は、Tスピンミニの直しを足す前の重みで打ちました(2026-12-25)。置きミスは 0回(6,789手)です。直しを足した後の実機の対局は、まだありません

残っている弱点は2つです。

- T を TSD に使わず、置くだけにする割合が、まだ lemon-tea-2 より多い(C4W の間を除いて 38% 対 22%)
- C4W を組めるのは相手のマスが奇数の時だけなので、v1.3.0 より1局が長くなりやすい

### v1.3.1 で変えた所

`alice` は、Fenrir(v1.3.0)の C4W の組み方と中盤の重みを直し、Tスピンミニを使いすぎる癖をなくした重みです。

- **C4W は相手がパフェを取れない時だけ組む**: 相手のマスの数が奇数の間は、相手はパフェを取れません。その間だけ C4W を組みます(`c4w_odd_only`)。実機の22局では、C4W を組んでいる間に受けたパフェが 0回になりました
- **弱い消去を減らす**: 中盤の重みを、対局の記録から求めた「その後の攻撃」の値を目安に選び直しました。REN の始まりのただの1〜2段消しは、実機で 100手あたり 2.0回から 1.1回に減り、lemon-tea-2(1.2回)と同じくらいになりました
- **Tスピンミニを使いすぎない**: ミニは B2B をつなぎますが、1回に約1.4秒かかる割に、攻撃は B2B の1行だけです。点を下げて、ほかに良い手が無い時だけ使うようにしました。高く積んで危ない時(予告と合わせて14段以上)は、1段でも早く消す方が先なので、点は下げていません
- **評価の項目**: その後の攻撃につながる形の点を4つ足しました(`t_near`・`well_ready`・`col_transitions`・`ready_rows`)

打ち方の一覧から、「標準」(`standard`)と「B2B 重視」(`b2b`)を外しました。重みのファイルはリポジトリに残しています。

### これまでの版

くわしい説明は、版の番号のリンク先(各版のリリースページ)にあります。シミュレーターの規則と測る条件は版ごとに違うので、**勝率は版どうしで比べられません**。

| 版 | 重み | 主に変えた所 | シミュレーターの勝率(対 Cold Clear 2) | 実機(対 Cold Clear 2) |
|---|---|---|---|---|
| [v1.3.0](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.3.0) | Fenrir | まだ見えていない NEXT を予測して読む。探索を約2倍に速くした | 93.9%(66局)※4 | lemon-tea-2 に10勝1敗 ※4 |
| [v1.2.4](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.2.4) | Garruk | 長い REN を途中で切らない。空中で止める手を使わない | 82.4%(512局) | 10勝2敗 ※1 |
| [v1.2.3](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.2.3) | Birds | 中盤でも C4W を組み直す。REN を撃ち切る | 種3C4W 89.3%(300局)・TDテンプレ 85.0%(100局)※2 | 2勝0敗(種3C4W) |
| [v1.2.2](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.2.2) | Noel | C4W を安全度で狙う。打てるテトリスを先延ばししない | 66.2%(1000局)※1 ※3 | 5勝2敗 ※1 |
| [v1.2.1](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.2.1) | Edge | TST を撃てる時はすぐ撃つ | 70.0%(500局) | — |
| [v1.2.0](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.2.0) | Rocbouquet | テトリスの井戸を端から3〜5列目に寄せる | 74.9%(1000局) | — |
| [v1.1.0](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.1.0) | Kain | C-spin(TST→TSD)の屋根を作る読み | 74.4%(1000局) | — |
| [v1.0.0](https://github.com/fiss-vinbows/Tetris-KasugAI/releases/tag/v1.0.0) | Rydia | 自己対戦(SPSA)で B2B 重視の重みから調整 | 65.5%(1000局)※3 | 5勝1敗 |

開幕は、書いていない所は TDテンプレです。「—」は、リリースした時点で実機の対局が無かった版です。

- ※1 配布した重みに最後の調整(Garruk は相手のパフェへの警戒、Noel はテトリスの先延ばしの減点)を足す前の成績です
- ※2 Cold Clear 2 が置けない手を出して負けになった局を除くと、82.2% と 77.9% です
- ※3 引き分けを0.5点と数えた値です
- ※4 lemon-tea-2 には、シミュレーターで 84.8%(132局)です。実機では、全自動の不具合を直す前の12局は6勝6敗でした

## 名前の由来

鎹(かすがい)は、両端が尖った「コ」の字型の金属製の釘です。逆向きにするとテトリスの **C-spin** の形によく似ています。C-spin は TST→TSD を組むための技術思想そのもので、このAIにも積極的に採用してもらう意図を込めました。

末尾を大文字にした(Kasugai ではなく **KasugAI**)のは、AI であることを主張するためです。

## 使い方

### UED で使う

UED には KasugAI が同梱されていますが、同梱の版はここの最新版より古いことがあります。最新版にするには、[Releases](https://github.com/fiss-vinbows/Tetris-KasugAI/releases) の zip を使います。

1. zip を展開し、`kasugai` フォルダを好きな場所に置きます
2. UED のメイン画面で「エンジンの登録…」を押し、ゲーム種別「テトリス」を選びます
3. 一覧の「KasugAI」を選んで「変更…」を押し、実行ファイルに `kasugai\tetrisai-bot.exe`、評価の重みに「はい」→ `kasugai\alice.toml` を選びます
4. 「Save」を押します

開幕は TDテンプレで使います。別の名前で登録する方法などは、zip の中の README.txt にあります。

重みの項目は版ごとに増えるので、古い `tetrisai-bot.exe` では新しい重みを読めずにエラーになります。exe と重みは、同じ zip のものを組み合わせてください。

### ソースからビルドする

Rust のツールチェインが必要です。

```bash
cargo build --release -p tetrisai-bot
```

`target/release/tetrisai-bot.exe` ができます。標準入出力で TBP を話すので、TBP に対応したクライアントから起動します。

```bash
target/release/tetrisai-bot.exe --config config/weights/alice.toml --opening td
```

| オプション | 内容 |
|---|---|
| `--config <ファイル>` | 評価の重み(TOML)。Cold Clear 2 の設定(JSON)も読めます |
| `--opening <指定>` | 開幕の作戦と打ち方(下の表) |
| `--max-width <数>` | 探索の幅の上限(既定 1024) |
| `--threads <数>` | 1局面の読みを分担するスレッドの数(既定 1)。選ぶ手は変わらず、同じ時間で深く読めます |
| `--speculate` | 見えているミノの先を予測して読みます。Fenrir と Alice は重みの側で有効にしているので、付けなくても働きます |
| `--no-opening` | 開幕の作戦を使いません |

くわしい説明と TBP の独自の拡張は、`crates/bot/src/main.rs` の先頭にあります。

`--opening` の値は次のとおりです。

| 値 | 開幕 |
|---|---|
| `default` | TDテンプレか素の積みを、対局ごとに半々で選ぶ |
| `td` | TDテンプレ(組めるものが無ければ素の積み)。Alice のおすすめ |
| `tsd` | 開幕TSD |
| `seed3` | 種3C4W(最初から C4W を組む) |
| `pco` | 開幕パフェ(見込みが低ければ、TDテンプレか開幕TSD) |
| `random` | TDテンプレ・開幕TSD・種3C4W から、対局ごとに選ぶ |
| `no_c4w` | TDテンプレ・開幕TSD から、対局ごとに選ぶ |
| `ban_c4w` | 開幕は `no_c4w` と同じで、中盤も C4W を組まない |

- 「`td+tsd+seed3+pco`」のように `+` でつなぐと、その中から対局ごとに均等に選びます(`pco` は、組める見込みがあれば先に狙います)
- `no_mid_c4w` を足すと、中盤も C4W を使いません(開幕C4W を選んだ局を除く)
- `style=名前` を足すと、`--config` と同じフォルダの `styles.toml` で引いた重みを、`--config` の代わりに読みます(例: `--opening td+style=alice`、`--opening td+tsd+no_mid_c4w+style=garruk`)

### 重み

配布物に入れている重みです。ファイルは `config/weights/` にあります。

| 打ち方(`style=`) | ファイル | 内容 |
|---|---|---|
| `alice` | `alice.toml` | **v1.3.1 のおすすめ**。開幕 `td` |
| `fenrir` | `fenrir.toml` | v1.3.0 のおすすめ。開幕 `td` |
| `garruk` | `garruk.toml` | v1.2.4 のおすすめ。開幕 `td` |
| `birds` | `birds.toml` | v1.2.3 のおすすめ。開幕 `seed3` か `td` |
| `noel` | `noel.toml` | v1.2.2 のおすすめ。開幕 `td` |
| `edge` | `edge.toml` | v1.2.1 のおすすめ。開幕 `td` |
| `rocbouquet` | `rocbouquet.toml` | v1.2.0 のおすすめ。開幕 `td` |
| `kain` | `kain.toml` | v1.1.0 のおすすめ。開幕 `td` |
| `rydia` | `rydia.toml` | v1.0.0 のおすすめ。開幕 `td` |

配布物の重みを使うと、bot は TBP の info で「KasugAI_Alice」のように名乗ります。

配布物に入れていない重みもあります。使う時は `--config` でファイルを渡します。

| ファイル | 内容 |
|---|---|
| `run16.toml` | 標準(v1.0.0 より前からの重み。v1.3.0 までは配布物に入れていた) |
| `b2b.toml` | B2B 重視(TSD の点が大きく、相手の C4W には迎え撃つ。v1.3.0 までは配布物に入れていた) |
| `cc2_c4w.toml` | 開幕 `seed3` で Cold Clear 2 と戦う専用(run16 から Cold Clear 2 相手に自動調整) |
| `run17_td.toml` | TDテンプレを前提にした重み(速攻を受けたら TSD の後に C4W へ移る) |
| `run16_rush.toml` | 相手が C4W を目指したら、C4W で対抗せずに攻撃で潰す(早撃ち) |
| `run16_shape.toml` | run16 + テトリスと TSD の両対応の形を良形にする・パフェの後に C4W に向かわない |

ほかの古い重みも、調べた時の記録として残しています。

## 構成

| 場所 | 内容 |
|---|---|
| `crates/core/` | 盤面(ビットボード)・ミノ・SRS・手の生成・ルール(攻撃量・B2B・REN) |
| `crates/engine/` | 評価関数・ビーム探索・開幕と作戦の選択 |
| `crates/bot/` | TBP 互換の実行ファイル `tetrisai-bot.exe` |
| `crates/arena/` | 対戦シミュレーター `tetrisai-arena.exe`、自動調整 `tune`、C4W の集計 `c4w_audit`、学習の記録を作る `az_record` |
| `crates/az/` | AlphaZero 型の思考の実験(ネットワークの入力と学習の記録)。配布物の bot では使っていません |
| `config/rules/ppt2.toml` | ぷよテト2のルールの数値(「暫定」は実機で要確認) |
| `config/weights/` | 評価の重み、打ち方の一覧 `styles.toml`、配る重みの名前と説明の一覧 `weights.json` |
| `docs/ALPHAZERO_DESIGN.md` | AlphaZero 型の設計案 |
| `docs/images/` | README のロゴの画像 |
| `tools/package_engine.py`・`tools/engine_release/` | 配布する zip を作る道具と、zip に入れる説明書き |
| `tools/az/`・`tools/az_m0/` | AlphaZero 型の学習と、速さの測定 |
| `tools/crosscheck-cc2/`・`tools/crosscheck_tba.py`・`tools/tba_harness.py` | Cold Clear 2・TBA との突き合わせ |
| `tools/ppt2_memory_research/` | 全自動のデバッグログを集計する道具 |
| `input/` | TBA のシミュレーターで作った局面の画像(局面テストの元) |

## 開発

```bash
cargo test
```

### 対戦シミュレーター

既定は、このAI 対 Cold Clear 2 です。Cold Clear 2 は、隣のフォルダの `../Tetris/external/cold-clear-2` でビルドしたものを使います(`--b` で別の exe も指定できます)。

```bash
cargo build --release
target/release/tetrisai-arena.exe --games 100 --a-weights config/weights/alice.toml --a-opening td --late-next-ms 5 --max-pieces 3000 --block-margin 1 --timed --adjudicate
```

`--a-weights` は、探索を直接呼び、時間ではなく幅(`--width`、既定 128)で読む量を決めます。「[強さ](#強さ)」の表は、bot の exe に実際に 0.1秒ずつ考えさせて測りました。シミュレーターが exe に渡すのは `--config` だけなので、開幕を選ぶには、次の1行を書いた `target/release/kasugai_alice.cmd` を作って `--a` に渡します。

```bat
@"%~dp0tetrisai-bot.exe" --config "%~dp0..\..\config\weights\alice.toml" --opening td
```

```bash
target/release/tetrisai-arena.exe --games 66 --a target/release/kasugai_alice.cmd --think-ms 100 --late-next-ms 5 --max-pieces 3000 --block-margin 1 --timed --adjudicate
```

lemon-tea-2 と対戦する時は、`--b <lemon-tea-2.exe>` を足します。配布元のままでは正しく動かないことがあるので、UED の標準プラグインの[手順](https://github.com/fiss-vinbows/Universal_Engine_Dock/blob/main/plugins/tbp_engines/lemon-tea-2/README.md)で組み立てたものを使ってください。

重み同士を比べる時は、両側を重みで指定します。少ない局数では偶然の差が出るので、`--seed` を変えても確かめます。

```bash
target/release/tetrisai-arena.exe --games 100 --a-weights config/weights/alice.toml --a-opening td --b-weights config/weights/fenrir.toml --b-opening td --late-next-ms 5 --max-pieces 3000 --block-margin 1 --timed --adjudicate
```

よく使うオプションです。全部の一覧は `crates/arena/src/main.rs` の先頭にあります。

- `--timed`: 実機ログに合わせた時間を数え、遅れている側だけが置きます(ソフトドロップや消去の演出の遅さを再現します)
- `--block-margin 1`: 壁に止められる手を再現します
- `--late-next-ms 5`: 最後の NEXT を、実機と同じく、手を聞く 5ミリ秒前に伝えます。付けないと、実機より早く NEXT が見えます
- `--max-pieces 3000`: 手数の上限を上げて、どちらかが倒れるまで打たせます(既定 500)。`--adjudicate` は、上限に達した局を盤面の危なさで判定します
- `--info <lock|spawn|decided>`: 相手の攻撃と盤面を、いつの時点のもので見せるか(既定の `lock` が実機と同じ)
- `--a-opening` / `--b-opening`: 開幕の作戦(bot の `--opening` と同じ値。`style=` は使えません)
- `--a-time-pct` / `--b-time-pct`: 手の時間の倍率(人の相手の遅さを再現します)
- `--record <ファイル>`: 1局ごとの結果を JSON Lines で書き出します
- 環境変数 `ARENA_TRACE=<種>|all`: 1手ずつの様子を標準エラーに出します

### 評価の重みの自動調整

SPSA で調整します。途中経過は `--out` のフォルダに保存され、続きから再開できます。オプションは `crates/arena/src/bin/tune.rs` の先頭に書いてあります。

```bash
target/release/tune.exe --out records/tune_new --init config/weights/alice.toml --own-opening td --hours 2 --width 64 --games 64 --block-margin 1 --timed
```

`--own-opening` は開幕の作戦です(bot の `--opening` と同じ値。`style=` は使えません)。最後の NEXT は、対戦シミュレーターの `--late-next-ms 5` と同じく、実機の順番で見せます。

### C4W の使い方の集計

発火できた割合や、REN を切った手の数を数えます。オプションは `crates/arena/src/bin/c4w_audit.rs` の先頭に書いてあります。

```bash
target/release/c4w_audit.exe --weights config/weights/alice.toml --opening td --games 200
```

対局は、対戦シミュレーターと同じ進め方(手の時間・攻撃が届くまでの時間・NEXT が見える順番を実機に合わせる)で、どちらかが倒れるまで打ちます。`--opponent <重み>` で相手の重みを変えられます。集計は両側の手を合わせた数です。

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

### 配布物を作る

Releases に置く zip を作ります。コミットしていない変更があると止まります。

```bash
python tools/package_engine.py v1.3.1 Alice
```

## UED・TBA との関係

[UED(Universal Engine Dock)](https://github.com/fiss-vinbows/Universal_Engine_Dock) は、ぷよテト2の盤面を画面から読み取り、選んだ思考エンジンの次の手を表示する別のプロジェクトです。KasugAI の bot と重みを同梱しています。

[TBA(Tetris Beginner Assistance)](https://github.com/fiss-vinbows/Tetris-Beginner-Assistance) は、UED の前に使っていた支援ツールです(更新は終わっています)。開発の道具の一部(`tools/crosscheck_tba.py`・`tools/tba_harness.py`・`tools/ppt2_memory_research/`・`input/`)は、TBA をこのリポジトリの隣のフォルダ(`../Tetris`)に置く前提です。

## ライセンス

[MIT License](LICENSE) です。

ぷよぷよテトリス2 とは関係のない、個人の非公式プロジェクトです。「ぷよぷよテトリス」は株式会社セガの商標です。
Tetris® は The Tetris Company の商標です。オンライン対戦など、ほかの人と対戦する場で自動操作に使わないでください。
