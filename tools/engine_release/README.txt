KasugAI {version}「{codename}」
UED(Universal Engine Dock)に登録して使う、ぷよぷよテトリス2 のテトリス対戦用の思考エンジンです。

中身(kasugai フォルダ)
  tetrisai-bot.exe   KasugAI 本体(Tetris Bot Protocol 対応、Windows 64ビット)
  alice.toml         評価の重み Alice(おすすめ。開幕は TDテンプレで使う)
  fenrir.toml        評価の重み Fenrir(ひとつ前の版のおすすめ。開幕は TDテンプレで使う)
  garruk.toml        評価の重み Garruk(ふたつ前の版のおすすめ。開幕は TDテンプレで使う)
  birds.toml         評価の重み Birds(みっつ前の版のおすすめ。開幕は開幕C4W か TDテンプレで使う)
  noel.toml          評価の重み Noel(よっつ前の版のおすすめ)
  edge.toml          評価の重み Edge(いつつ前の版のおすすめ)
  rocbouquet.toml    評価の重み Rocbouquet(むっつ前の版のおすすめ)
  kain.toml          評価の重み Kain(ななつ前の版のおすすめ)
  rydia.toml         評価の重み Rydia(やっつ前の版のおすすめ)
  styles.toml        打ち方の名前と重みのファイルの対応
  weights.json       重みの名前・版・説明の一覧(対応した版の UED が、重みを選ぶ画面に出す。無くても動く)
  LICENSE            ライセンス(MIT)

入れ方(同梱の KasugAI を差し替える。おすすめ)
  1. この zip を展開し、kasugai フォルダを好きな場所に置きます。
  2. UED のメイン画面で「エンジンの登録…」を押し、ゲーム種別「テトリス」を選びます。
  3. 一覧の「KasugAI」を選んで「変更…」を押し、次のように答えます。
     - 実行ファイル: kasugai フォルダの tetrisai-bot.exe
     - 評価の重み: 「はい」を選び、kasugai フォルダの alice.toml
  4. 「Save」を押します。
  名前が「KasugAI」のままなので、UED の KasugAI だけの開幕の指定も、そのまま使えます。
  配布物の KasugAI に戻す時は、一覧で選んで「同梱に戻す」を押します。

別の名前で足す時
  「エンジンの登録…」の「追加…」で、実行ファイルに tetrisai-bot.exe、評価の重みに alice.toml を選びます。
  この時は KasugAI だけの開幕の指定が使えないので、起動引数に「--opening td」のように書きます。

打ち方を切り替える
  bot の --opening に「style=名前」を混ぜると、styles.toml で引いた重みを使います
  (例: --opening td+style=alice、--opening td+style=garruk)。名前は alice・fenrir・garruk・birds・noel・edge・rocbouquet・kain・rydia です。
  v1.3.0 まで入っていた「B2B 重視」(b2b)と「標準」(standard)は、v1.3.1 で外しました。
  styles.toml は、登録した重み(--config)と同じフォルダのものを読みます。重みは kasugai フォルダの中のものを選んでください。

強さの目安(対戦シミュレーター、Cold Clear 2 の思考 100ms)
  Alice、開幕 TDテンプレ: 198局で 93.9%。Cold Clear 2 より手ごわい lemon-tea-2 には 264局で 89.8%(次の Fenrir と同じ条件)
  Fenrir、開幕 TDテンプレ: 66局で 93.9%。Cold Clear 2 より手ごわい lemon-tea-2 には 132局で 84.8%(どちらかが倒れるまで打つ条件。
    1手 0.1秒で、NEXT を実機と同じ順番で渡す。シミュレーターの規則も実機に合わせ直したので、下の数字とは直接は比べられません)
  Garruk、開幕 TDテンプレ: 512局で 82.4%(どちらかが倒れるまで打つ条件。同じ条件の Birds は 256局で 82.8%)
  Birds、開幕C4W: 300局で 89.3%、開幕 TDテンプレ: 100局で 85.0%(どちらかが倒れるまで打つ条件。Cold Clear 2 が置けない手を出して
    負けになった局を除くと 82.2% と 77.9%。下の数字とは測る条件が違うので、直接は比べられません)
  Noel、開幕 TDテンプレ: 学習室で 1000局 66.2%(引き分けは0.5点。打てるテトリスの先延ばしの減点を足す前の重み。足した後は測っていません)
  Edge、開幕 TDテンプレ: 500局で 70.0%(引き分けを除く。同じ条件で TST をすぐ撃つ縛りを外すと 71.0%。強さは同じ)
  Rocbouquet、開幕 TDテンプレ: 1000局で 74.9%(引き分けを除く。同じ条件の Kain は 74.8%。強さは同じで、TSD が1割増える)
  Kain、開幕 TDテンプレ: 1000局で 74.4%(引き分けを除く。同じ条件の Rydia は 70.9%で、差は揺れの範囲)
  Rydia、開幕 TDテンプレ: 学習室で 1000局 65.5%(引き分けは0.5点)
  実機(ぷよテト2、UED の全自動)では、Rydia が Cold Clear 2 に5勝1敗(6局)、Noel の先延ばしの減点を足す前の重みが5勝2敗(7局)、Birds が開幕C4W で2勝0敗(2局)、
    Garruk の元の重み(C4W を組む間の、相手のパフェへの警戒を足す前)が開幕 TDテンプレで10勝2敗(12局)でした。
    Fenrir は開幕 TDテンプレで lemon-tea-2 に10勝1敗(11局)です。その前に、UED の全自動の不具合を直す前の12局では6勝6敗でした。
    Alice の元の重み(Tスピンミニの直しを足す前)は、開幕 TDテンプレで lemon-tea-2 に20勝2敗(22局)です。

動作環境: Windows 10/11(64ビット)、エンジンの登録がある UED
ソース: https://github.com/fiss-vinbows/Tetris-KasugAI
