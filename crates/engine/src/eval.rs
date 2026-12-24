//! 評価関数。
//!
//! 局面の点数 = これまでの手で得た「報酬」の合計 + 最後の盤面の「評価」。
//! - 報酬(reward): その手で起きたこと(ライン消去の種類・B2B・REN・パフェ・Tの無駄使い・操作の難しさ)
//! - 評価(eval): 盤面の形の良し悪し(穴・高さ・凸凹・井戸・T溝・B2B を保っているか)
//!
//! 項目名と既定値は Cold Clear 2 の default.json に合わせてある。CC2 用の設定 JSON
//! (TBA の config/cold_clear_beginner.json など)の `freestyle_weights` をそのまま読める。
//! 独自の項目(`soft_drop_section` など)は CC2 の設定には無いので既定値を使う。
//!
//! 知らない項目はエラーにする(2026-11-01)。黙って無視すると、古い実行ファイルに新しい項目入りの重みを
//! 渡しても気づけない(TBA の bot が M5 より前のままで、中あけの重みが効いていなかった)。書き間違いも同じ。

use serde::{Deserialize, Serialize};
use tetrisai_core::board::WIDTH;

use crate::shape;
use crate::strategy::Strategy;
use tetrisai_core::{Board, ClearResult, Move, Piece, PieceLocation, Rotation, Rules, Spin};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Weights {
    // ---- 盤面の評価 ----
    /// 穴の上に被さっているマスの数(穴ごとに `max_cell_covered_height` まで数える)
    pub cell_coveredness: f32,
    pub max_cell_covered_height: u32,
    pub holes: f32,
    /// 横方向に「埋まり↔空き」が切り替わる回数(凸凹の目安)
    pub row_transitions: f32,
    pub height: f32,
    /// 10段を超えた分
    pub height_upper_half: f32,
    /// 15段を超えた分
    pub height_upper_quarter: f32,
    /// 一番低い列を井戸とみなしたときの、テトリスで消せる深さ
    pub tetris_well_depth: f32,
    /// 盤面(せり上がりを含む)がこの段数を超えたら、深すぎるテトリスの井戸を評価しない(0 なら使わない)。4段かけて徐々に効かせる。
    /// 【2026-12-15・ユーザー「直す」】実機で、井戸を7〜8段まで深くして I を待つ間に14段まで積み、おじゃまで埋まって2局負けた。
    /// 井戸の点は1段ごとに付き上限が無いので、高さの減点と打ち消し合っていた
    pub high_well_height: u32,
    /// `high_well_height` を超えた時、井戸のうちこの段数までは `tetris_well_depth` の点を付ける
    pub high_well_rows: u32,
    /// `high_well_height` を超えた時の、`high_well_rows` より深い1段ごとの点
    pub high_well_extra: f32,
    /// `high_well_height` を超えた時に、B2B を切って1〜3列を消した手に足す点(井戸の口をふさいで上だけ消し、低くする手)
    pub high_skim: f32,
    /// 盤面(せり上がり・予告を含む)が `tetris_wait_height` 以上の時に、I を持っていて打てるテトリスを打たなかった1手ごとの点(負で減点)。
    /// I をほかの所に置いた手は、次の I まで打てなくなるので2倍にする。Tスピンダブル以上とパフェには付けない。
    /// 【2026-12-16・ユーザー「直す」】実機(debug_log_20261216_181336 の5局目)で、5段の井戸があるのに I を横に立て、次の I も
    /// HOLD に入れたまま高さ12まで積み、10行のおじゃまで埋まった。先延ばしにしても点が減らないのが原因だった
    pub tetris_wait: f32,
    pub tetris_wait_height: u32,
    /// T溝に T を入れたときに消える行数(0〜3)ごとの点
    pub tslot: [f32; 4],
    pub has_back_to_back: f32,

    // ---- 手の報酬 ----
    /// T を TSD/TST 以外で使った
    pub wasted_t: f32,
    /// CC2 の「ソフトドロップのマス数」への減点。こちらでは使わない(読み込めるように残している)
    pub softdrop: f32,
    /// 消した行数(0〜4)ごとの点(Tスピンでない場合)
    pub normal_clears: [f32; 5],
    pub mini_spin_clears: [f32; 3],
    pub spin_clears: [f32; 4],
    pub back_to_back_clear: f32,
    /// 続いていた B2B を普通の消去で切った手の点(2026-11-05・利用者「単発消しで B2B を切りすぎ」)
    pub back_to_back_broken: f32,
    /// REN の攻撃量(ルール設定の REN 表)1行あたりの点
    pub combo_attack: f32,
    pub perfect_clear: f32,
    /// パフェのときは消し方の点を数えない
    pub perfect_clear_override: bool,
    /// true なら、今のミノか HOLD で TST を撃てる時は、1手目に必ず撃つ(序盤のテンプレの間を除く)。
    /// 【2026-12-13・ユーザー「TSTドネイトはできたらすぐ発火したほうがいい。残したままにするとせり上がったときに危険になるのと
    /// テトリス消しを両立しないから」】相殺外しで TST を後の手に回すと、せり上がりで危なくなり、溝を残すとテトリスも組めない。
    /// 書かなければ既定値(false。それまでの版の重みの動きを変えない)。Edge(v1.2.1)の重みで true にした
    pub tst_fire_now: bool,
    /// この重みのコードネーム(Rydia・Kain など。無ければ空)。bot は TBP の info の名前を「KasugAI_コードネーム」にし、
    /// UED はそれをネームプレートに出す(2026-12-13・ユーザー「KasugAIの後ろに_コードネーム名としたい」)。探索には使わない
    pub codename: String,

    // ---- 独自の項目 ----
    /// ソフトドロップの区間数1つあたり(TBA の難度 ◎○△ と同じ数え方)
    pub soft_drop_section: f32,
    /// ソフトドロップを接地前に止める回数1つあたり
    pub mid_air_stop: f32,
    /// まだ残っている予告1行あたり
    pub pending_garbage: f32,
    /// 予告をすべて受けたときに20段を超える分(1段あたり)
    pub overflow: f32,

    // ---- 対戦の駆け引き(M4。相手の情報があるときだけ効く。`attack_sent` は常に効く) ----
    /// 相手に届く攻撃(相殺に使った分を除く)1行あたり
    pub attack_sent: f32,
    /// 相手に届く攻撃1行あたり × 相手の危なさ(相手の高さ + 相手への予告、20段で1)
    pub attack_sent_danger: f32,
    /// true なら、自分への予告を打ち消した(相殺した)攻撃1行にも、`attack_sent_danger` × 自分の危なさ(探索の最初の盤面の高さ
    /// + 予告の行数、20段で1)の点を付ける。届けるか相殺するかを、相手と自分のどちらが危ないかで比べる。
    /// 【2026-11-15・ユーザー「以前提案した相殺外しの概念は活用されていますか？」】届けた行にだけ相手の危なさの点が付くと、
    /// 相手が低くても予告を受けてから撃って多く届ける手が得になり、相手を見ずにいつも相殺を外していた(run16・b2b)
    #[serde(default)]
    pub cancel_danger: bool,
    /// true なら、`height` が正の時に、予告(受けるおじゃま)の分の高さには `height` の点を付けない
    #[serde(default)]
    pub garbage_height_no_bonus: bool,
    /// 届く攻撃(攻撃ゲージを含む)が相手の残りの余裕(20段 − 相手の危なさ)以上になる(とどめ)
    pub lethal: f32,
    /// 自分の高さ(予告を含む)+ 相手が次に撃てる攻撃の見積もり が20段を超える分(1段あたり)
    pub threat_overflow: f32,

    // ---- 中盤の作戦(M5。既定値はすべて0で効かない。試験用の重みは config/weights/experimental_m5.toml) ----
    //
    // 【2026-11-01・ユーザー】中あけ専用の作戦(「低ければ中あけ積み、何段で撃つ」の切り替え)はやめ、どの局面でも
    // 同じ評価で比べる。中あけを選ぶかどうか・いつ撃つかは、貯めた REN の火力(`ren_potential`)と、高さ・予告・
    // 相手の攻撃の準備による危なさ(既存の項目)のつり合いで決まる。
    /// 中あけの行(左右3列ずつが埋まり中央4列が空いた行)1行あたり
    pub center_well_rows: f32,
    /// 中あけの左右の高さの差1段あたり(中あけの行があるときだけ数える)
    pub center_well_side_diff: f32,
    /// 中あけの上(空中)に TSD の溝がある
    pub air_tsd_slot: f32,
    /// 手を探す時の出現位置を、実機よりこの行数だけ低く見る(出せない時は本来の位置)。
    /// 【2026-11-07・実機 debug_log_20261106_213612】列ずれ13手はすべて高い盤面で起きていた。壁の上すれすれを横切る手は、
    /// 入力の間に1段落ちたりせり上がったりすると壁に止められ、中央へ落ちて C4W が崩れる。読みの段階で通らない手として扱う。
    pub spawn_margin: u32,
    /// 中あけが残っている(`shape::ren_rows` の見積もりが2行以上)のに、続いていた REN を消さない手で切った
    /// (2026-11-07。少しだけ消して積み直すのを減らす)
    pub ren_cut: f32,
    /// C4W を撃っている途中(続けて3回以上消していて、中あけが見積もりで3行以上残っている)で REN を切った手の点。0 なら使わない。
    /// `ren_cut_calm` で減点しない時にも付ける(`ren_cut` も効く時は、きついほうだけ)。
    /// 【2026-12-19・ユーザー「C4Wをすぐに中断してしまう」】実機の2局目 2588手目で、中あけが4行残っているのに4回で REN を切った。
    /// 相手がおとなしいと `ren_cut_calm` で切る手の減点が無くなり、後の TSD のほうが高く見えていた
    #[serde(default)]
    pub ren_cut_c4w: f32,
    /// まだ消せる手があるのに、`ren_cut_on_min` 回以上続いた REN を切った手の、切らなければ送れた REN の攻撃1行あたりの点(負の数)。0 なら使わない。
    /// 中あけが残っているかは見ない(`ren_cut`・`ren_cut_c4w` は中あけの行が残っている間だけ効く)。
    /// 【2026-12-20・ユーザー「C4Wを消化した後もRENがつながるはずなのにRENを切ったような挙動が見られました」】実機の71手目で、12回続けて
    /// 消した後、I を窪みへ落とせば5行送れたのに Z を置いて切った。C4W を撃ち終えた後の掘る REN には切る減点が無かった
    #[serde(default)]
    pub ren_cut_on: f32,
    /// `ren_cut_on` で数える、続けて消した回数の下限(0 なら 7)
    #[serde(default)]
    pub ren_cut_on_min: u32,
    /// 自分の盤面が `even_low_height` 段以下の時、予告を受け終えた後のマスの数が奇数になる局面の点(負の数)。0 なら使わない。
    /// パフェはマスが偶数の時だけ取れ、マスの偶奇はミノやライン消去では変わらず、奇数行のおじゃまを受けた時だけ変わる(1行9マス)。
    /// 奇数なら奇数行を受けて偶数にし、偶数なら奇数行を受けないように打ち消す手を選ばせる。
    /// 【2026-12-19・ユーザー「6段以下のとき自分のテトリミノは偶数であることを高く評価させたい。奇数であればわざと受けて偶数に
    /// なるような挙動としたい」】
    /// 1人打ち(約4万7千手)で、−25 なら6段以下で奇数の割合が 41 → 27%、パフェが 48 → 77回、火力は −3%
    #[serde(default)]
    pub even_low: f32,
    /// `even_low` を使う自分の盤面の高さの上限(0 なら 6)
    #[serde(default)]
    pub even_low_height: u32,
    /// `ren_cut` を、追撃が来そうな時だけ効かせる(`ren_pressure`)。
    /// 【2026-12-02・ユーザー「相手の攻撃が来たとき相殺をするのはいいけれどそのまま REN を続ける癖がある。相手の追撃が来ない
    /// 場合は組みなおす。すぐ来る見込みがある場合は現状にするか C4W をやめて通常形に戻す」】実機(12/01、Rydia 対 CC2)で、
    /// 予告があって始めた REN 72回のうち50回は、打ち消しきった後も2手以上続けていた。`ren_cut` が予告の有無にかかわらず
    /// REN を切る手を減点していたため
    /// 中あけの行(下からつながった `shape::center_well_rows_connected`)が `c4w_fill_rows` 行以上ある時に、消さない手でその行を
    /// 減らした(真ん中を埋めた)1行あたり。
    /// 【2026-12-13・ユーザー「せっかく十分な高さのC4Wの積み込みができていたのに真ん中を埋めてテトリス消しに変更するのはどうかと
    /// 思います」】実機(debug_log_20261213_193353、Edge 対 CC2)の557手目で9段の C4W を組んだのに、真ん中を埋めてテトリスと
    /// TSD に作り替えていた。558手目の局面を読ませると、探索の幅や予告にかかわらず埋める筋を選んだ(B2B の攻撃の点が REN を上回る)
    #[serde(default)]
    pub c4w_fill: f32,
    /// `c4w_fill` を効かせる、置く前の中あけの行数(0 なら 4)
    #[serde(default)]
    pub c4w_fill_rows: u32,
    /// C4W を組むか・撃つかを「組み切るまでの安全度」で決める(`c4w_safe`)。true なら `c4w_max_height`・`c4w_max_garbage` の
    /// 決まった線の代わりに使い、`c4w_fill`・`c4w_early_fire` も安全な時だけ効かせる。
    /// 【2026-12-14・ユーザー「C4Wを狙う上で重要なのは高さもあるが組み切るまでの安全度で判断するようにしたい」】
    /// 実機(debug_log_20261214_191756、c4w_fill −2 の試し)で、せり上がった直後に高さの足りない C4W を撃ち始めていた。
    /// c4w_fill が、危ない時に別の形へ移る手まで減点していたため
    #[serde(default)]
    pub c4w_safety: bool,
    /// 組み切るまでの安全度の余裕(段)。高さ + 予告 + 相手がすぐ撃てる攻撃 + 組み切るまでに積む行数 + この値が 20 以下なら安全
    #[serde(default)]
    pub c4w_safety_margin: u32,
    /// 「組み切った」とみなす中あけの行数(0 なら 8)
    #[serde(default)]
    pub c4w_target_rows: u32,
    /// 安全度(`c4w_safety`)で、これから積む行数として数える上限。0 なら目標(`c4w_target_rows`)までの残りをすべて数える。
    /// 【2026-12-15・ユーザー「ゆるめる」】目標8行を全部積む前提だと、相手が4行撃てる時は高さ6段以下でしか組み始めず、
    /// 実機で C4W をほとんど組まなくなった。撃ち始めの目標(`c4w_early_fire`)は変えずに、安全度だけをゆるめる
    pub c4w_safety_rows: u32,
    /// `c4w_safety` の天井の段数(0 なら 20)。ミノが出るのは中央4列なので、中あけの盤面は壁が20段に届いてもすぐには負けない
    /// 【2026-12-19・ユーザー「7段まで積んだところで相手の4行が届き、危なくなって撃ち始めました。本当に危ないのでしょうか？」】
    /// その局面からの打ち直し(320回)では、28段にすると負けは変わらず(0.6% と 1.2%)、続けて届けた攻撃が 6.6 → 13.7行に増えた。
    /// しかし開幕C4W・Cold Clear 2 相手の対局全体(100局)では 83.0% → 74.0%(差 −9.0±5.3点)だったので、今は使わない
    #[serde(default)]
    pub c4w_safety_limit: u32,
    /// 組み切る前に、安全なのに REN を撃ち始めた手の、足りない行1行あたり(`c4w_safety` の時だけ)
    #[serde(default)]
    pub c4w_early_fire: f32,
    /// 危ない時(`c4w_safe` でない時)に、組んだ C4W の REN で消した手1回ごとの点(`c4w_safety` の時だけ)。
    /// 1回ごとに付けるので、読みの中で早く撃ち始めるほど点が増える。
    /// 【2026-12-15・ユーザー「直しを入れる」】実機(debug_log_20261215_191852)で、危なくなってから撃ち始めるまで5〜6手かかり、
    /// 高さ17〜19段で撃っていた。危ない時は C4W の点が消えるだけで、撃つ後押しが無かったため
    pub c4w_danger_fire: f32,
    /// `c4w_danger_fire` を付け始める中あけの行数の下限(0 なら 4)。撃ち始めた後の続きの REN には下限が無い
    pub c4w_danger_fire_rows: u32,
    /// `c4w_danger_fire` の安全度で見る、相手がすぐ撃てる攻撃の下限。相手の攻撃の見積もりは1手ごとに 0 と 4 を行き来し、
    /// 高さ16段でも 0 の時だけ「安全」になって撃ち始めをやめるので、撃つ判断では下限を置く
    pub c4w_danger_threat: u32,
    /// C4W の中の TSD ドネイト(`shape::c4w_donate`)がある形。true の `c4w_donate_rows` と合わせて使う。
    /// 【2026-12-14・ユーザー「C4Wを組む上での理想形は真ん中の2列のどちらかが空いている種3です。この形ならSまたはZミノを置くと
    /// Tスピンのドネイトが作れます。相手の攻撃に相殺を当てることでC4W積み込みを継続できる可能性が上がります」】
    #[serde(default)]
    pub c4w_donate: f32,
    /// true なら、ドネイトがある時の中あけの行・REN の火力・種を、TSD を撃った後の盤面で数える(ドネイトのミノで中あけが
    /// 減ったように見えて C4W の点が下がるのを防ぐ)。`c4w_fill`・`c4w_early_fire` の行数も同じ
    #[serde(default)]
    pub c4w_donate_rows: bool,
    /// `c4w_donate` を付ける、相手がすぐ撃てる攻撃の見積もり(`opponent_threat`)の下限(0 なら 4)。
    /// 【2026-12-14・ユーザー「相手がすぐ撃てる時だけ」】ドネイトは C4W の行を使うので、相殺が要りそうな時だけ作る
    #[serde(default)]
    pub c4w_donate_threat: u32,
    /// 予告が無いのに、C4W の中の TSD ドネイトを撃った手(ドネイトは相殺のために予告が来るまで取っておく)
    #[serde(default)]
    pub c4w_donate_early: f32,
    /// 種3の空きが真ん中2列にある形(`shape::c4w_seed_mid`。S・Z を置けばドネイトが作れる)
    #[serde(default)]
    pub c4w_seed_mid: f32,
    /// 相殺を外して受けてから撃つのが得になる、相手の危なさ(相手の高さ + 相手への予告)の下限。これより低い時は、
    /// 相殺した攻撃1行にも、届けた攻撃と同じ `attack_sent_danger` の点を付ける(受けてから撃っても得にならない)。0 なら使わない。
    /// 【2026-12-13・ユーザー「相殺外しは相手の高さが15段以上になってテトリス用井戸がないときに役に立ちます。相手のTSDに相殺せず
    /// カウンターで打ち込むと窒息しうる構想です」】実機で、せり上がりを受けた直後に2行以上消した54回のうち51回は相手が15段未満だった
    #[serde(default)]
    pub dodge_min_height: u32,
    /// true なら、相手にテトリス用の井戸(`shape::tetris_well_rows` が4行以上)がある時も、相殺外しを得にしない
    /// (相手は届いたおじゃまをテトリスで掘って返せるので、窒息させにくい)
    #[serde(default)]
    pub dodge_needs_no_well: bool,
    /// true なら、とどめ(`lethal`)を「1回の消去で届く攻撃(相手の REN の相殺の見込みを引く)が相手の残りの余裕以上」の時だけにする。
    /// false なら、それまでに届いた攻撃の合計で見る(相殺に使った後の1行・2行消しや REN の合計でも、とどめと数える)。
    /// ぷよテト2 は REN の攻撃も1回ごとに送るので、REN の合計ではなく1回の消去で見る。
    /// 【2026-12-18・ユーザー「テトリスパフェで相手を窮地に追い込んだ時に、相手がなけなしのTSDを相殺で返したのが悪手。
    /// あのTSDこそ相殺外しをするとき」】実機で相手17段・5行が2手後に届く時、合計で見ると TSD で相殺しても後の小さな消去3行で
    /// とどめになる計算になり、受けてからまとめて撃つ手(相殺外し)が得にならなかった
    /// 【2026-12-19】倒すまで打つ条件(合計3000手)・Cold Clear 2 相手・200局で、これだけ入れると出発点との差 −0.5±4.6点(下がらない)
    #[serde(default)]
    pub lethal_chunk: bool,
    /// 相手を仕留められる TSD(1回で相手の残りの余裕以上を届ける)の溝と T を持っている局面の点。0 なら使わない。
    /// 相殺外し(予告を受けてから撃つ)の途中の局面が、探索の幅が狭い時に候補から落ちないようにする。相殺外しが役に立たない相手
    /// (`dodge_min_height`・`dodge_needs_no_well`)では付けない。
    /// 【2026-12-18】実機 3909手目: 相手17段・5行が2手後に届く局面で、幅64では「受けてから TSD」が途中で落ち、幅256以上なら選んだ
    /// 【2026-12-19】同じ条件の200局で、lethal 20 と合わせると lethal_ready 10 で −4.2±4.5点・20 で −12.0±4.7点。今は使わない
    #[serde(default)]
    pub lethal_ready: f32,
    #[serde(default)]
    pub ren_cut_calm: bool,
    /// `ren_cut_calm` で「追撃が来そう」とみなす、相手が次に撃てる攻撃の見積もり(`opponent_threat`)の行数(0 なら 4)
    #[serde(default)]
    pub ren_cut_threat: u32,
    /// 中盤の TST で、T を発火以外に使った手1つあたり(負の数。`tst_t_value`)。
    /// 【2026-12-17・ユーザー「中盤のTSTは発火以外にTミノを使わないようにしたい。使わざるを得ない状況であるならばTST自体を避けて
    /// ください」】実機5回の中盤 21,993手で TST の溝は60回でき、38回はできるまでの7手以内に T を発火以外に置いていた
    /// (T 自身で溝を作ったのが12回)。撃てたのは33回
    /// 溝ができる6手前の57場面×16の1人打ちでは、−4・`tst_t_roof` で T を使った溝が 0.144→0.077 個、溝がある時の無駄が 0.014→0、
    /// 毎秒の火力は −0.008±0.010(中盤の300場面×4 では +0.001±0.005)。−8 では溝の前の場面の火力が落ちた(−0.054±0.012)
    #[serde(default)]
    pub tst_t_only: f32,
    /// true なら、ラインを消した手(演出)とソフトドロップの手が使う時間を手数に直して数え、飛んでいる予告がその間に届いて
    /// せり上がることを読みに入れる(`search::hand_ticks`)。false なら、どの手も同じ1手の時間とみなす(以前の動き)。
    /// 【2026-12-23】実機60ログの両側では、せり上がりの46%(24,211行のうち11,114行)が消した手で起き、その約半分は
    /// 演出(0.6〜0.77秒)の間に届いた分だった。読みはこれを知らず「次の手で相殺できる」と見ていた
    #[serde(default)]
    pub clear_clock: bool,
    /// 消去の演出・ソフトドロップで余分に使った時間の点(1手分 = 約0.25秒あたり、負の数)。`clear_clock` の時だけ効く。0 なら使わない
    #[serde(default)]
    pub tick_cost: f32,
    /// true なら、屋根まで置いた C-spin の骨組み(`shape::c_spin_roof`)も TST の溝と同じに扱う
    #[serde(default)]
    pub tst_t_roof: bool,
    /// 相手がパフェを打ってきそうな時(`shape::pc_threat`)の、自分の高さ(予告の分を含む)が `pc_guard_height` を超えた1段あたり。
    /// 【2026-12-16】実機(debug_log_20261216_214352)の負けは2局とも、高さ10〜11段の時に相手のパフェの10行が来たのが決め手だった。
    /// 攻撃は打たれてから約1秒で届くので、打たれる前に下げておく
    #[serde(default)]
    pub pc_guard: f32,
    /// `pc_guard` で保つ高さ(0 なら 9。10行を受けても19段で残る)。相手がパフェを狙えた200場面×4の1人打ちでは、−4・7段で、5手後に
    /// 10行が来た時の負けが 6.9→4.4%(−2.5±0.8)、来なかった時の火力は変わらなかった(+0.08±0.14)
    #[serde(default)]
    pub pc_guard_height: u32,
    /// 見えているツモの途中で切れる REN(2回以上続く消去)の、弱い消去(Tスピンでもパフェでもない1〜3列消し)1回あたり。
    /// REN が切れた手でまとめて付けるので、見えているツモを全部使って続く REN には付かない。
    /// 1人打ちの比較(短い REN を始めた161場面×3)では −2・14段で短い REN が約1割減り、毎秒の火力が約1%増えた。−4 以上は火力が落ちた。
    /// 穴を減らす消去を数えない案も試したが、良くならなかった
    /// 【2026-12-16・ユーザー「見えているツモをすべてRENとして繋げられない場合、なるべくREN消化をやめて火力重視となりませんか？」】
    /// 実機2回(debug_log_20261216_190933・201145)の2〜6回で切れた REN は消した1行あたりの攻撃が約1.0で、7回以上の REN(1.64)や
    /// 1回だけの消去(1.41)より弱く、テトリスや TSD の材料を減らしていた
    #[serde(default)]
    pub ren_short: f32,
    /// `ren_short` で数える、消す前の高さ(せり上がりを含む)の上限。これより高い時は下げるのを優先して数えない。0 なら制限しない
    #[serde(default)]
    pub ren_short_height: u32,
    /// C4W の積み込み中(中あけ2行以上)に、中央4列へ TST の溝を作った手。序盤のテンプレの間は使わない。
    /// 【2026-12-16・ユーザー「C4Wを積み込む時にTSTドネイトを作ろうとする癖がありました」】実機(debug_log_20261216_201145 の4287手目)で、
    /// 中あけを4行組んだ底へ T と J を入れて TST の溝に変えていた。溝が中あけの種をふさぎ、REN も火力も失う
    #[serde(default)]
    pub c4w_tst: f32,
    /// 自分の高さ + 相手の C4W の火力が天井を超えた1行あたり(2026-11-07。相手の貯めた REN を受け切れる高さに保つ)
    pub ren_threat_overflow: f32,
    /// 序盤の作戦の途中でも、相手の C4W の行数がこの値以上なら序盤を切り上げる(0 なら切り上げない)
    pub pivot_opening_rows: u32,
    /// 相手の C4W への答え方を固定する。0: 育ち具合で選ぶ、1: 必ず C4W で対抗、2: 必ず早撃ち
    pub c4w_response: u32,
    /// 重ねた TSD の溝(ダブルダガーなど)の2つ目以降1つあたり。【2026-11-07・ユーザー】盤面が低い時は TSD のソフトドロップに
    /// 時間がかかるので、すぐ撃たずに溝をためて、相手の攻撃を受けてからカウンターする
    pub tsd_stock: f32,
    /// 屋根がまだ無い T字のくぼみ(`shape::t_notches`)がある形。
    /// 【2026-12-15・ユーザー「T字のくぼみをTSDドネイトでなくテトリスにしようとする癖が見られました。まあまあな手数をかけて
    /// テトリスにするぐらいならダブルダガーなど合理的な組み方があると思います」】屋根のある溝にしか点が無く、くぼみを S・Z で埋めていた
    pub t_notch: f32,
    /// T字のくぼみ(`shape::t_notches`)を、消さずに埋めて減らした手の、減ったくぼみ1つあたり(負の数)。
    /// 形の点(`t_notch`)だけでは、TSD でもテトリスでも最後にはくぼみが無くなるので差が付かなかった(実機の192場面)
    pub t_notch_fill: f32,
    /// T字のくぼみ・TSD の溝(`shape::t_notches`)を、Tスピン以外の1〜3列消しで壊した手の、減った1つあたり(負の数)。
    /// T を下向きに入れて1列だけ消した手にも、1つ分を付ける。予告がある時(相殺が要る時)は付けない。0 なら使わない。
    /// 【2026-12-20・ユーザー「TSTを打ったあと少ないRENをつなげるためにTSDドネイトを切り崩すのはやめてください。火力が下がる上に
    /// 消去の時間を取られます」「せっかくT字の地形があるのにTSDではなく単純に2段消しに使うのはどうかと思います」】
    /// 実機(debug_log_20261220_080409 の2局目)の21手目で、TSD を撃てる溝に T を1列消しで使い、5回の REN(攻撃5行)にしていた。
    /// `t_notch_fill` は消さない手だけを見るので、消しながら壊す手には減点が無かった
    #[serde(default)]
    pub t_notch_clear: f32,
    /// 見えているミノに T がある時に、あと少しで TSD になる溝(`shape::near_notches`。T の行に余分な空きが2マスまである形と、
    /// できあがったくぼみ)を、TSD・TST・テトリス・パフェ以外の手で減らした1つあたり(負の数)。0 なら使わない。
    /// 中あけの REN を撃てる形(`shape::ren_rows` が2行以上)の時と、T 以外のミノで相殺が要る時(予告がある時)は付けない。
    /// 【2026-12-20・ユーザー「せり上がっているとはいえTSDにしなかったのはなぜ？」「TSDドネイトを数手かけてテトリス井戸にする
    /// 意味とは？」「TSTを打ったあとのTSDを切り崩している」】実機(debug_log_20261220_083225)の1局目 412手目は、Z で屋根をかければ
    /// 次の T で TSD を撃てる形に、T を2列消しで使った。2局目の105手目・235手目は、T の行にあと1マス空きがある形だったので、
    /// `t_notches` では溝と数えず、Z・S で埋めていた
    #[serde(default)]
    pub t_near_fill: f32,
    /// 高さ + 予告が `triple_clear_height` 段以下の時に、I で3列だけ消した手1回あたり(負の数)。0 なら使わない。
    /// `low_clear` と違い、予告がある時(相殺)にも付ける。長い REN の途中と中あけの発火(`low_clear_exempt`)には付けない。
    /// 【2026-12-20・ユーザー「Iミノで3段消しをしているが最善であるか？」「少ないRENをつなげるためだけにテトリス消しをせずに
    /// 3段消しをしている」】実機(debug_log_20261220_090259)の4局目650手目は、あと1行そろえればテトリスになる井戸に、3REN 目を
    /// つなぐために I を入れた。どのミノの3列消しにも付けると、代わりに1〜2列の弱い消去が増えた
    #[serde(default)]
    pub triple_clear: f32,
    /// `triple_clear` を付ける、高さ + 予告の上限
    #[serde(default)]
    pub triple_clear_height: u32,
    /// 重なった T字のくぼみ(ダブルダガー)の2つ目以降1つあたり。`tsd_stock` と違い、屋根がまだ無くても数える
    pub t_dagger: f32,
    /// 予告が無く、盤面が `tsd_hold_height` 以下の時に TSD を撃った手
    pub tsd_low_fire: f32,
    /// 予告があるのに TSD・TST を撃った手(受けてからのカウンター)
    pub tsd_counter: f32,
    /// `tsd_low_fire` で「低い」とみなす高さ
    pub tsd_hold_height: u32,
    /// 盤面が低い(`low_clear_height` 以下)・予告が無い時の、Tスピンでない1〜3列消し1回あたり(掘り REN・単発の消去)。0 なら使わない。
    /// 【2026-11-14・ユーザー「たいして火力が出るわけでもないのに掘りRENをしたがる癖があります。盤面が低い時は発火よりも火力を
    /// 用意することを優先したい」】テトリス・Tスピン・パフェは含めない
    #[serde(default)]
    pub low_clear: f32,
    /// `low_clear` で「低い」とみなす高さ(せり上がりを含む)
    #[serde(default)]
    pub low_clear_height: u32,
    /// 0 でなければ、REN がこの回数以上続いている時と、中あけの REN を撃てる形(`shape::ren_rows` が2行以上)の時は、`low_clear` を
    /// 付けない。`low_clear` を強めても、C4W の発火や長い REN の終わりを止めないようにする。
    /// 【2026-12-20・ユーザー「盤面が低いときに整地を気にしすぎです」「30手あたりでRENにする意味が見いだせません。100手あたりも
    /// 5RENを打ちましたが控えてください」】
    #[serde(default)]
    pub low_clear_keep: u32,
    /// 読み始めの自分の高さが `low_tidy_height` 段以下の時に、穴・穴の上のブロック・行の切り替わりの点に掛ける倍率。0 なら使わない(1倍)。
    /// 低い時に、盤面をきれいにするだけの消去や置き方を選びにくくする(2026-12-20)
    #[serde(default)]
    pub low_tidy: f32,
    /// `low_tidy` で「低い」とみなす高さ
    #[serde(default)]
    pub low_tidy_height: u32,
    /// 盤面がとても低い(`low_single_height` 以下)・予告が無い時の、Tスピンでない単発消し1回あたり(`low_clear` に足す)。0 なら使わない。
    /// 【2026-11-14・ユーザー「パフェ後に単発消しを入れているのを修正して」】パフェの後の低い盤面で、TSD の形を作るために単発を挟んでいた
    #[serde(default)]
    pub low_single: f32,
    /// `low_single` で「とても低い」とみなす高さ(せり上がりを含む)
    #[serde(default)]
    pub low_single_height: u32,
    /// 迎え撃ちで、TSD・TST・テトリス(4段前後の攻撃)を撃つのは、予告がこの行数以上ある時だけにする。0 なら使わない。
    /// 【2026-11-14・ユーザー「C4W迎撃は相手の攻撃火力に合わせて相殺する形が望ましいです。TSDは4段分なので相手のRENが1段攻撃の場合は
    /// 操作せずに受け入れて攻撃力が上がってから相殺する構想です」】
    #[serde(default)]
    pub counter_fire_min: u32,
    /// `counter_fire_min` より少ない予告で TSD・TST・テトリスを撃つ手の点(ためておく)
    #[serde(default)]
    pub counter_fire_early: f32,
    /// 中央4列の底に種3(中央4列の3マス)がある(2026-11-01。左右が埋まる前の、対局の始めにしか作れない。
    /// 中あけの火力はその4〜5手先まで見えないので、種を置いておく価値をここで付ける)
    pub center_well_seed: f32,
    /// 中あけに貯めた REN の火力(今の REN の続きから、`shape::ren_rows` の行数だけ REN を続けたときの、
    /// REN 表による攻撃の合計)1行あたり。実際に撃った攻撃(`combo_attack` など)と同じ物差しで比べる
    pub ren_potential: f32,
    /// TSD の溝(空中のものを含む、一般的な形)1つあたり(2つまで)。`tslot` は CC2 と同じ単純な形しか見ない
    pub tsd_slot_any: f32,
    /// 中盤のパフェの見込みがある形(埋まりマスが偶数・穴なし・4段以内でそろえられる)
    pub pc_chance: f32,
    /// テトリスと TSD のどちらでも撃てる形(`shape::tetris_tsd_flex`、2つまで)1つあたり。
    /// 【2026-11-09・ユーザー「テトリスとTSDのどちらでも対応できる形を良形として考えてほしい」】
    pub tetris_tsd_flex: f32,
    /// テンプレか開幕パフェでパフェまで撃った後、次のテンプレが組めなければ、最初に撃つまで TSD を狙う(C4W に向かわない)。
    /// 【2026-11-09・ユーザー「TDパフェを取った後にC4Wに向かっているのがよくない。火力の種を早々に作ることの方が大事」】
    pub after_pc_seed: bool,
    /// パフェまで撃った後は、その局の終わりまで「C4W で対抗」を使わない(相手が C4W を目指していても、ふつうの作戦)
    pub after_pc_no_rival: bool,
    /// 相手が C4W の局で、テンプレ(か開幕パフェ)でパフェまで撃った後は、次のテンプレ(TDTD)も C4W も使わず、
    /// TSD・テトリス中心の素の打ち方にする(その局の終わりまで)。
    /// 【2026-11-14・ユーザー「C4W相手にTDパフェを達成したが勝ち切れないときにTDTDやC4Wを組むのをやめてTSDドネイトや
    /// テトリス消しを中心にした方針として」】
    #[serde(default)]
    pub after_pc_vs_c4w_plain: bool,
    /// TSD の後(TST→パフェのテンプレは TST の後)のパフェの段で、見えているミノでパフェまで届く見込みが無ければテンプレを終える。
    /// 【2026-11-14・ユーザー「パフェが取れないツモだったのでS→Zで単発消しをしているが行動としては極めて弱いのでやらないようにして」】
    #[serde(default)]
    pub td_pc_check: bool,
    /// TDテンプレを、固定の順ではなく、見えているツモから見積もった TSD・パフェの見込みで選ぶ時の標本数(0 なら固定の順)。
    /// 【2026-12-15・ユーザー「固定で順位をつけるのではなくツモに応じてふさわしいものを選ぶようにしたい」】
    /// 【2026-12-15】1人で組ませて比べると固定の順より下がった(500局で火力 −0.57±0.23行/局・パフェ 54.4→46.8%)ので使っていない。
    pub td_pick: u32,
    /// TDテンプレの途中の手を、TSD・パフェまで届く見込みで選ぶ時の標本数(0 なら、4個先まで図に置き続けられるかで選ぶ)。
    /// 【2026-12-15・ユーザー「2巡目以降を直す」】
    pub td_plan: u32,
    /// TDテンプレで TSD を撃った後、図に無い置き方も含めて、パフェまで届く見込みが一番高い手を選ぶか(`td_pc_check` と合わせて使う)。
    /// 【2026-12-15・ユーザー「2巡目以降を直す」】
    pub td_free_pc: bool,
    /// TDテンプレの途中で攻撃されたら(速攻の相手)、T を待ちながら C4W の形も作り、TSD まで撃ったらテンプレを終える
    /// (`OpeningTracker::with_attacked_well`。2026-11-10・ユーザー)
    pub td_attacked_well: bool,
    /// テンプレで何回消すまでに攻撃されたら速攻とみなすか(1 = TST の後まで)
    pub td_attacked_clears: u32,
    /// ソフトドロップで落とした段数1段あたり(低い盤面での Tスピンは落とす時間が長く効率が悪い)
    pub soft_drop_rows: f32,
    /// Tスピン(TSS・TSD・TST)以外の手のソフトドロップの区間1つあたり(`soft_drop_section` に足す)。
    /// 【2026-11-03・ユーザー(実機の全自動)】「Tスピン以外のソフトドロップを控えられませんか」。全自動では落とす時間が
    /// そのまま遅れになり、S・Z・O・I の差し込みや回さずに横へ滑り込ませる T でも使っていた(1局 約9手、全体の約5%)
    pub soft_drop_non_spin: f32,
    /// 左右移動・回転のキー1回あたり(`Move::inputs`)。【2026-11-08・ユーザー「移動速度を早くする学習」】全自動ではキー1回が
    /// 約33ms(フレームに合わせて送る)かかるので、同じくらいの形なら少ないキーで置ける手を選ばせる。自動調整で決める
    #[serde(default)]
    pub input_keys: f32,

    // ---- C-spin(暫定。既定値は0で効かない。試験用の重みは config/weights/experimental_cspin.toml) ----
    /// TST の溝(縦向きの T を入れると3行消える形)1つあたり(2つまで)
    pub tst_slot: f32,
    /// C-spin(TST の溝に T を入れて3行消した後に TSD の溝ができる形)1つあたり(1つまで)。
    /// 名前の由来(鎹を逆向きにした形)どおり、TST → TSD を組む形を積極的に目指させる
    pub c_spin: f32,
    /// インペリアルクロス(十字の穴に T を下向きに入れて TSD。`shape::imperial_crosses`)がある盤面
    /// 【2026-12-02・ユーザー「TST の多用や STSD、インペリアルクロスなどを試すことで新たな発見があるかもしれない」】対戦学習室の実験用
    #[serde(default)]
    pub imperial_cross: f32,
    /// 穴・被さり・行の切り替わりを、TST の溝と十字の穴(T を回して入れられるもの)に T を置いた盤面で数える(`shape::fill_spin_slots`)。
    /// 溝の出っ張りは屋根の下の空きなので穴として減点され、溝を作る手が損になっていた(TST の点を上げても中盤に組みにいかない)。
    /// 【2026-12-03・ユーザー「組みにいく仕組みから」】
    #[serde(default)]
    pub slot_relief: bool,
    /// true なら、穴・被さり・行の切り替わりを、撃てる TSD の溝(`tslot` で見つかるもの)に T を入れて消した後の盤面で数える。
    /// false だと、溝の屋根の下が穴として減点され、溝を作る手が損になる(実機では T が来た時に溝がある割合が
    /// KasugAI 2割・CC2 と lemon-tea-2 は6〜7割。2026-12-21)
    #[serde(default)]
    pub tslot_fired: bool,
    /// 屋根まで置いた C-spin の骨組み(あとは上から埋めるだけで TST → TSD が入る形。`shape::c_spin_roof`)がある盤面。
    /// 0 でなければ、骨組みの T を入れる空き(屋根の下)を穴として数えない。
    /// 【2026-12-07・ユーザー「TST→TSD の C-Spin まで読めるようにして。屋根を作る読みだけを入れた方がいいかもしれません」】
    #[serde(default)]
    pub c_spin_roof: f32,
    /// テトリスの井戸(一番低い列)が端の列にある時、井戸の深さ1段あたり(4段まで)。
    /// 【2026-12-08・ユーザー「端に I を入れてテトリス消しをするのは積みやすいが TSD ドネイトを作れない。
    /// テトリス消しと TSD を両立するのにふさわしい場所は端から3列目〜5列目」】T の軸は端の列に置けない
    #[serde(default)]
    pub well_edge: f32,
    /// テトリスの井戸が端から2列目にある時、井戸の深さ1段あたり(4段まで)。外側の1列が幅1の溝になり、
    /// テトリスに使う I とその1列を埋める I を取り合う
    #[serde(default)]
    pub well_second: f32,

    // ---- 序盤(2026-11-01。opening.rs) ----
    /// 序盤にテンプレを選んだとき、図どおりの手(図のマスへ図と同じミノを置く)1手あたり。
    /// 自動調整はしない(序盤の作戦はランダムに選ぶので、勝敗から重みを決めにくい)。8 にすると、テンプレを選んだ対局の
    /// 約84%でテンプレの Tスピンを撃てる(4 では約74%、12 でも8と同じ。設計書 8.10)
    pub template_piece: f32,
    /// 開幕TSD の序盤で TSD を撃つ手の加点(2026-11-05)
    pub opening_tsd: f32,
    /// true なら、テンプレの最初の消去までも図どおりの手に加点するだけにする(以前の動き。比べるため)。既定の false では、
    /// 図どおりの手があれば図に無い手を選ばない(2026-11-08・ユーザー「はちみつ砲の2巡目を早々にあきらめた。組み切って」)
    #[serde(default)]
    pub template_bonus_only: bool,
    /// 盤面が低い時(10段以下)の TST の溝の追加の点(2026-11-05・ユーザー「盤面が低い時は TST を多用したい」)
    #[serde(default)]
    pub tst_slot_low: f32,
    /// 中あけの下のおじゃまの穴の列(左右の列)を、同じ側のほかの列と中あけの行より高く積んだ1段あたり
    /// (`shape::garbage_hole_overstack`)。【2026-11-08・ユーザー「C4W を積み込んでいる時におじゃまがせり上がったら、
    /// 穴がある列を高く積まないで。運が良ければせり上がった部分から REN がつながる」】
    #[serde(default)]
    pub garbage_hole_overstack: f32,
    /// 中あけがある時、左右の壁の列にある一番近いおじゃまの穴の上のブロック1つあたり(`shape::garbage_hole_cover`。序盤の間は使わない)。
    /// 【2026-11-22・ユーザー「せり上がりの穴のうち最も近いところの段の列を高く積んでいつまでも掘ることができない」】
    #[serde(default)]
    pub garbage_hole_cover: f32,
    /// 中あけの一番下の行より上で、左右の壁の、上にマスがある空きマス1つあたり(`shape::c4w_wall_holes`)。
    /// 【2026-11-15・ユーザー「C4Wを積み込む際に穴をあけて積み込むのはやめてください」】
    #[serde(default)]
    pub c4w_wall_hole: f32,
    /// おじゃまより上の、左右の壁の列(0〜2・7〜9列)の穴(上にブロックがある空きマス)1つあたり。`c4w_wall_hole` と違い、
    /// 中あけの行がまだ無い(片側だけ積んでいる)時も数える。C4W 用の重み(`c4w_open`)に入れて使う。0 なら使わない。
    /// 【2026-12-20・ユーザー「300手あたり右端に穴が空いたC4Wを組むのはやめてください。繋がらなくなります」】
    /// 実機(debug_log_20261220_080409 の1局目)の300手目で、反対側の壁を積む前に右端の穴をふさいでいた
    #[serde(default)]
    pub side_hole: f32,
    /// 左右どちらかの3列を、ほかの7列より高く積んだ1段あたり(`shape::side_lead`。`side_lead_cap` 段まで)。C4W を使える時で、
    /// まだ中あけが無い時だけ。【2026-11-15・ユーザー「左右どちらかを3列高く積んで、自分と相手の盤面に応じて C4W に移行するか
    /// 通常の火力構築かを選べるのが勝ちパターン」】
    #[serde(default)]
    pub side_lead: f32,
    /// `side_lead` を数える上限の段数(0 なら 3)
    #[serde(default)]
    pub side_lead_cap: u32,
    /// 盤面の高さ(せり上がり・予告を含む)がこれを超えたら、中あけ(C4W)の評価を使わない。0 なら制限しない。
    /// 【2026-11-14・ユーザー「C4Wを積み込む際、高いところで出っ張りを作ったせいで負けになっている」「高い時はC4Wを組まない」】
    /// 15〜16段まで積んだ C4W の壁の上や井戸の端に出っ張りを作り、攻撃で押し上げられて負けていた(debug_log_20261114_150809 の1P)
    #[serde(default)]
    pub c4w_max_height: u32,
    /// せり上がったおじゃまの段数(盤面の下から続く9マスの行 + 予告・読みの中でせり上がった分)がこれ以上なら、中あけ(C4W)の評価を
    /// 使わない。0 なら制限しない。【2026-11-14・ユーザー「せり上がりが8段以上でC4Wを目指すのはやめてほしい」】
    #[serde(default)]
    pub c4w_max_garbage: u32,
    /// true なら、`c4w_max_garbage` で数えるおじゃまから、上から掘って REN にできる行(穴が中央4列で上から続く行)を除く
    /// (`shape::garbage_rows_walled`)。【2026-11-23・ユーザー「十分に余裕があるのに限界まで積み込まない」】
    #[serde(default)]
    pub c4w_garbage_dig_free: bool,

    // ---- 作戦層(2026-11-03。strategy.rs。全自動で相手の情報があるときだけ効く。既定値は0) ----
    /// 「C4W で対抗」のとき、貯めた REN の火力1行あたりに足す点
    pub rival_ren: f32,
    /// 「C4W で対抗」のとき、相手より少ない中あけの行数1行あたり(2026-11-07・ユーザー「積み込み量が不足して押し切られる」)
    pub rival_deficit: f32,
    /// 「C4W で対抗」のとき、相手より少ない行数のまま撃ち始めた手(盤面が `rival_fire_height` を超えていれば減点しない)
    pub rival_early_fire: f32,
    /// `rival_early_fire` を使う高さの上限
    pub rival_fire_height: u32,
    /// 相手の REN(続けて消した回数)がこちらよりこの数以上多ければ、C4W で張り合わず迎え撃ち(早撃ち)にする。0 なら使わない。
    /// 【2026-11-14・ユーザー「C4Wにおいて相手より5RENの差(例えば自分が1REN目の時に相手が6REN目)がついていると押し切られるので
    /// 別な方針で迎撃してください」】
    #[serde(default)]
    pub rival_ren_gap: u32,
    /// 「早撃ち」のとき、相手に届く攻撃1行あたりに足す点(C4W は組まない)
    pub rush_attack: f32,

    // ---- 早撃ちの詰め(2026-11-09・ユーザー「相手が開幕 C4W の時の対策を、C4W で対抗する以外の方法で」) ----
    // C4W の相手は、一番高い列(15段ほど)ではなく、中あけの底が出現位置(20段)に届いた時に倒れる(出現位置がふさがる)。
    // 実機でも C4W の盤面は29〜34段まで押し上げられて REN を続けていた(TBA の debug_log の「天井より上」)
    /// 相手が C4W のとき、相手の危なさを出現位置の列(中央4列)の高さで見る(`shape::spawn_height`)。false なら一番高い列
    pub c4w_spawn_danger: bool,
    /// 「早撃ち」のとき、相手に届く攻撃1行あたり × 相手の危なさ(出現位置の列の高さ + 予告)/ 20
    pub rush_pressure: f32,
    /// 「早撃ち」のとき、1回にまとめて届く攻撃(相手の REN の1手分の相殺を引く)で相手の出現位置をふさげる手
    /// (2026-11-09 に、まとめて届く量と相手の相殺を見るように直した。小分けに送ると相手の REN の攻撃に1手ずつ打ち消される)
    pub rush_lethal: f32,
    /// 「早撃ち」のとき、自分の盤面の高さ(予告を上乗せ)1段あたり
    pub rush_height: f32,
    /// 「早撃ち」のとき、自分の高さ + 相手の C4W の火力が20段を超えた1段あたり
    pub rush_ren_overflow: f32,
    /// 「早撃ち」のとき、相手の出現位置の余裕が8段以下なら、1回にまとめて届く攻撃(相殺を引く)が余裕を埋める割合(0〜1)
    /// 【2026-11-09】C4W の相手を17〜19段まで押し上げても、あと数行が届かずに負けた局が約3割あった
    #[serde(default)]
    pub rush_finish: f32,
    /// 早撃ちの間だけ使う重み一式(C4W 相手専用。設定ファイルの [rush] の表)。無ければこの重みのまま
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rush: Option<Box<Weights>>,

    // ---- 迎え撃ち(2026-11-14・strategy.rs の `Strategy::Counter`。既定値は0) ----
    /// 「迎え撃ち」のとき、自分への予告を打ち消した攻撃1行あたり
    #[serde(default)]
    pub counter_cancel: f32,
    /// 「迎え撃ち」のとき、相手に届いた攻撃(打ち消しに使わなかった分)1行あたり(負なら、予告が来るまで撃たずにためる)
    #[serde(default)]
    pub counter_sent: f32,
    /// 迎え撃ちの間だけ使う重み一式(設定ファイルの [counter] の表)。あれば、相手の C4W に間に合わない時に早撃ちの代わりに使う
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counter: Option<Box<Weights>>,
    /// 開幕C4W(種3)を選んだ局で、最初の C4W を撃ち終えるまで使う重み一式(設定ファイルの [c4w_open] の表。`Root::c4w_open`)。
    /// 【2026-12-19・ユーザー「開幕C4Wの設定が反映されない」】TDテンプレで学習した Noel の重みは種3の点が小さく、開幕C4W を選んでも
    /// 30手以内に種3の形になるのが半分で、C4W を組まなかった
    /// Noel に cc2_c4w.toml の重みをこの表として足すと、開幕C4W・Cold Clear 2 相手(倒すまで打つ)で 55.5% → 81.5%(100局)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c4w_open: Option<Box<Weights>>,
    /// 高くて危ない時だけ使う重み一式(設定ファイルの [danger] の表)。自分の高さ + 予告が `danger_height` 段以上で、
    /// C4W を組んでいない(中あけが4行より少ない)時に使う。
    /// 【2026-12-24】lemon-tea-2 との実時間150局で、負けた33局のうち22局は、C4W ではなくふつうの積みで高さ16〜21段に長くとどまって
    /// 負けていた。ふだんの組み方と、高い時の掘り方を別々に調整できるようにする
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub danger: Option<Box<Weights>>,
    /// `danger` を使い始める高さ(予告を含む)
    #[serde(default)]
    pub danger_height: u32,
    /// 中盤でも、自分の盤面がこの段数以下で予告が無ければ `c4w_open` の重みに切り替えて C4W を組み始める(0 なら切り替えない)。
    /// 撃ち終えるか、組めないまま高くなったら元の重みに戻る。`OpeningTracker::with_c4w_mid`
    /// 【2026-12-19・ユーザー「中盤の C4W を増やす」】実機の第1局は開幕の後の約680手で C4W が0回で、決着まで長引いた
    /// Cold Clear 2 相手(倒すまで打つ)で 4 段にすると、開幕C4W 78.8% → 91.5%(200局)・TD の開幕 49.5% → 77.5%(100局)。6段は開幕C4W で上がらなかった
    #[serde(default)]
    pub c4w_mid_height: u32,
    /// 中盤の C4W を組み始める、相手の高さの下限(0 なら制限しない)。相手の盤面が分からない時は制限しない。`OpeningTracker::with_c4w_mid_opponent`
    /// 【2026-12-20・ユーザー「負け方を調べる」】実機59局で中盤に C4W を組んだ117回のうち、60手以内の勝ちは相手が7段以下でも8段以上でも
    /// 約25%だったが、負けは7段以下で53回中6回・8段以上で64回中1回だった。低い相手はすぐ TSD やパフェを撃て、こちらが積んで高い間に受ける
    #[serde(default)]
    pub c4w_mid_opponent: u32,
    /// true なら、相手の埋まりマスが偶数(パフェを狙える)の間は C4W を目指さない。組みかけ(中あけ4行未満)ならやめる。4行以上組めた後と
    /// REN の途中は撃ち切る。相手も C4W を組んでいる時と、開幕C4W には効かない。`OpeningTracker::note_parity`
    /// 【2026-12-23・ユーザー「相手が偶数のときにC4Wを目指さないほうがましだと思います」】直した規則の lemon-tea-2 相手256局で、
    /// 中あけが4行に達した時に相手が偶数だと、12秒以内に相手のパフェを受けたのは 209回中33回(16%)、奇数では 268回中1回(0.4%)
    #[serde(default)]
    pub c4w_odd_only: bool,
    /// あと少しで TSD になる溝(`shape::near_notches`)1つごとの点。`t_notch` と違い、T の行に余分な空きが2マスまで残っていても数える。
    /// 【2026-12-25】ここから `ready_rows` までは、実時間の対局の記録で「その後の攻撃」を盤面の項目に分けて(平均報酬の LSTD)、
    /// 効きがあるのに評価に無かった形。0 なら使わない
    pub t_near: f32,
    /// テトリスの井戸が4段以上そろった盤面の点(I が来れば4段消せる)
    pub well_ready: f32,
    /// 縦に見て「埋まり↔空き」が切り替わる回数ごとの点(負の値)。穴の数(`holes`)と違い、続いた穴は1つに数える。
    /// 【2026-12-25】24案×32局の実験計画で、自分が16段以上でいる時間を一番減らした項目(時間の割合 −1.5±0.2点)
    pub col_transitions: f32,
    /// おじゃまのほかで、空きが1マスだけの行数(`shape::ready_rows`)ごとの点
    pub ready_rows: f32,
    /// REN の始まり(1回目の消去)が、Tスピンでない1〜3列消しだった手の点(0 なら使わない)。`low_clear` と違い、予告や高さによらない。
    /// 続く REN の消去には付けない。
    /// 【2026-12-23・ユーザー「単発の多用と TSD ドネイトをただの2段消しにする悪癖が多い」】実機2局で、REN の始まりのただの1〜2段消しは
    /// 100手あたり 6.4回(lemon-tea-2 は 0.6回)、T を TSD・TST に使った割合は 21%(同 73%)だった。
    /// この項目と `bumpiness`・`fired_board` は lemon-tea-2(citrus610、MIT License)の評価の形を参考にした
    #[serde(default)]
    pub waste_clear: f32,
    /// 井戸(一番低い列)を除いた、隣の列との高さの差1段あたり(0 なら使わない)
    #[serde(default)]
    pub bumpiness: f32,
    /// 同じ高さの差の2乗1あたり(0 なら使わない)
    #[serde(default)]
    pub bumpiness_sq: f32,
    /// true なら、T溝に T を入れて2行以上消えると見込んだ時に、穴・行の切り替わり・井戸・凸凹を、消した後の盤面で数える
    /// (`tslot_fired` は穴だけ)。10段を超えた分の減点は、消す前と後の両方の高さに付ける。溝と屋根を「凸凹」として嫌わないようにする
    #[serde(default)]
    pub fired_board: bool,
    /// true なら、見えているミノの先を1手だけ予測して読む(`SearchOptions::speculate` を重みの側から入れる)。最上位に書けば、
    /// 迎え撃ち(`counter`)や C4W(`c4w_open`)の重みを使っている間も続く。
    /// 【2026-12-24】実機はミノが出てから数ミリ秒後に手を聞くので、最後の NEXT は読みに間に合わない。その順番で lemon-tea-2 と40局ずつ
    /// 打つと 61.5% → 80.0%(幅 64 で固定)、実時間の32局では 62.5% → 68.8% で、毎秒の火力の差は −0.29 → −0.20 だった
    #[serde(default)]
    pub speculate: bool,
    /// まだ見えていない最後の NEXT が何だった時の答えも、来うるミノごとに先に用意しておく時の、残す局面の数(幅64の時。幅に比例して増やす。
    /// 0 なら使わない。最上位に書けば全部の区画に効く)。NEXT が届いた瞬間に `SearchResult::apply_next` で切り替える。
    /// 【2026-12-24】実機の順番(NEXT は手を聞く約5ミリ秒前に届く)で、最後の NEXT を見せて読ませると、264局で勝率が +9.1±3.8点だった。
    /// 読み直す時間は無いので、先に全部の場合を読んでおく
    #[serde(default)]
    pub next_table: u32,
    /// 予測の1手の後、点の高い局面だけ、さらにもう1手先まで予測して読む局面の数(0 なら使わない。最上位に書けば全部の区画に効く)
    /// 【2026-12-24・実験】最後の NEXT が読みに間に合わない実機の順番で、1手の予測が一番効いたので、2手目も試す
    #[serde(default)]
    pub speculate_deep: u32,
    /// `speculate_deep` の2手目へ進める、予測した1手目の置き方の数(来うるミノごと)
    #[serde(default)]
    pub speculate_keep: u32,
    /// `speculate_deep` で、同じ1手目の局面を選ぶ数の上限(0 なら制限しない)。1手目どうしを比べるので、別の1手目にも計算を分ける
    #[serde(default)]
    pub speculate_share: u32,
    /// 読み終えた時に HOLD に残っているミノの点(I・O・T・L・J・S・Z の順。2026-12-24)
    #[serde(default)]
    pub hold_value: [f32; 7],
    /// この重みで考える間の、探索の幅の上限(0 なら無し)。
    /// 【2026-12-24】C4W を組む間は、幅を広げると弱くなった(種3の開幕で、幅32に比べて幅128は約 −6点。中盤は逆に、
    /// 幅32 → 64 で約 +10点)。`c4w_open` の区画に書いて使う
    #[serde(default)]
    pub width_cap: u32,
}

/// 盤面の評価に渡す、局面ごとの値。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EvalContext {
    /// 今後使える T の目安(T溝の評価を何回まで重ねるか)
    pub t_available: usize,
    /// 予告の影響(高さに上乗せする)
    pub garbage: Garbage,
    /// この局面の REN の状態(続けて消した回数。0 なら REN 中でない)
    pub consecutive_clears: u32,
    /// 相手の中あけの行数(相手の情報が無ければ 0)
    pub opponent_rows: u32,
    /// 序盤(テンプレか素の状態)か。序盤は中あけ REN を組まない(中あけの項目を使わない)
    pub opening: bool,
    /// 作戦層の作戦(strategy.rs)
    pub strategy: Strategy,
    /// C4W を使わない(中あけの項目を使わない。`Root::no_c4w`。2026-11-13)
    pub no_c4w: bool,
    /// 相手が次に撃てる攻撃の見積もり(`BattleContext::opponent_threat`。`c4w_safe` で使う。2026-12-14)
    pub opponent_threat: u32,
    /// 読み始めの自分の盤面が低いか(`Weights::low_tidy` を掛ける。2026-12-20)
    pub low: bool,
}

/// 相手の情報から作る、評価に使う値(探索の最初に1回だけ計算する)。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BattleContext {
    /// 相手の危なさ(相手の盤面の高さ + 相手への予告の行数)。相手の情報が無ければ None
    pub opponent_danger: Option<u32>,
    /// 相手の出現位置の列(中央4列)の高さ + 相手への予告の行数(`shape::spawn_height`。2026-11-09)
    pub opponent_spawn_danger: Option<u32>,
    /// 相手が近いうちにパフェを打ってきそうか(`shape::pc_threat`。`pc_guard` を使う時だけ調べる)
    pub opponent_pc: bool,
    /// 相手が次に撃てる攻撃の見積もり(行数)
    pub opponent_threat: u32,
    /// 相手が貯めた C4W を撃った時の火力の見積もり(行数)
    pub opponent_ren: u32,
    /// 相手の中あけの行数
    pub opponent_rows: u32,
    /// 自分の攻撃ゲージ(REN 中にためている攻撃。次にラインを消さない手を置くと相手へ送られる)
    pub gauge: u32,
    /// 作戦層の作戦(strategy.rs)
    pub strategy: Strategy,
    /// 相手が REN 中なら、相手の次の1手が打ち消す行数の見積もり(`opponent_cancel`。2026-11-09)
    pub opponent_cancel: u32,
    /// 自分の危なさ(探索の最初の盤面の高さ + 予告の行数。`Weights::cancel_danger` で使う。2026-11-15)
    pub own_danger: u32,
    /// 相手にテトリス用の井戸がある(`shape::tetris_well_rows` が4行以上。`Weights::dodge_needs_no_well` で使う。2026-12-13)
    pub opponent_tetris_well: bool,
}

/// 相手の次の1手が、届いた攻撃を打ち消す行数の見積もり。相手の攻撃ゲージ(REN の攻撃の合計)から REN 数を逆算し、
/// 次の REN の攻撃を返す。ゲージが 0 なら 0(REN の始めは攻撃が 0〜1 行なので小さい)。
/// 【2026-11-09】相手の REN 中に届いた攻撃は、相手が消した手の攻撃でその分だけ先に打ち消され、残りがせり上がる
pub fn opponent_cancel(rules: &Rules, gauge: u32) -> u32 {
    if gauge == 0 {
        return 0;
    }
    let mut sum = 0;
    for ren in 0..40 {
        if sum >= gauge {
            return rules.combo_attack(ren);
        }
        sum += rules.combo_attack(ren);
    }
    rules.combo_attack(40)
}

/// 予告の影響(探索の中で計算する)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Garbage {
    /// 盤面の高さに上乗せする行数(せり上がったとみなした分 + まだ残っている予告)
    pub extra_height: u32,
    /// まだ残っている予告の行数
    pub pending: u32,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            cell_coveredness: -0.2,
            max_cell_covered_height: 6,
            holes: -1.5,
            row_transitions: -0.2,
            height: -0.4,
            height_upper_half: -1.5,
            height_upper_quarter: -5.0,
            tetris_well_depth: 0.3,
            high_well_height: 0,
            high_well_rows: 4,
            high_well_extra: 0.0,
            high_skim: 0.0,
            tetris_wait: 0.0,
            tetris_wait_height: 8,
            tslot: [0.1, 1.5, 2.0, 4.0],
            has_back_to_back: 0.5,
            wasted_t: -1.5,
            softdrop: -0.2,
            normal_clears: [0.0, -2.0, -1.5, -1.0, 3.5],
            mini_spin_clears: [0.0, -1.5, -1.0],
            spin_clears: [0.0, 1.0, 4.0, 6.0],
            back_to_back_clear: 1.0,
            back_to_back_broken: 0.0,
            combo_attack: 1.5,
            perfect_clear: 15.0,
            perfect_clear_override: true,
            tst_fire_now: false,
            codename: String::new(),
            soft_drop_section: -0.5,
            mid_air_stop: -1.5,
            pending_garbage: -0.1,
            overflow: -10.0,
            attack_sent: 0.0,
            attack_sent_danger: 0.5,
            cancel_danger: false,
            garbage_height_no_bonus: false,
            lethal: 20.0,
            threat_overflow: -2.0,
            center_well_rows: 0.0,
            center_well_side_diff: 0.0,
            air_tsd_slot: 0.0,
            spawn_margin: 0,
            ren_cut: 0.0,
            ren_cut_c4w: 0.0,
            ren_cut_on: 0.0,
            ren_cut_on_min: 0,
            even_low: 0.0,
            even_low_height: 0,
            ren_cut_calm: false,
            c4w_fill: 0.0,
            c4w_fill_rows: 0,
            c4w_safety: false,
            c4w_safety_margin: 0,
            c4w_target_rows: 0,
            c4w_safety_rows: 0,
            c4w_safety_limit: 0,
            c4w_early_fire: 0.0,
            c4w_danger_fire: 0.0,
            c4w_danger_fire_rows: 0,
            c4w_danger_threat: 0,
            c4w_donate: 0.0,
            c4w_donate_rows: false,
            c4w_donate_threat: 0,
            c4w_donate_early: 0.0,
            c4w_seed_mid: 0.0,
            dodge_min_height: 0,
            dodge_needs_no_well: false,
            lethal_chunk: false,
            lethal_ready: 0.0,
            ren_cut_threat: 0,
            tst_t_only: 0.0,
            clear_clock: false,
            tick_cost: 0.0,
            tst_t_roof: false,
            pc_guard: 0.0,
            pc_guard_height: 0,
            ren_short: 0.0,
            ren_short_height: 0,
            c4w_tst: 0.0,
            ren_threat_overflow: 0.0,
            pivot_opening_rows: 0,
            c4w_response: 0,
            tsd_stock: 0.0,
            t_notch: 0.0,
            t_notch_fill: 0.0,
            t_notch_clear: 0.0,
            t_near_fill: 0.0,
            triple_clear: 0.0,
            triple_clear_height: 0,
            t_dagger: 0.0,
            tsd_low_fire: 0.0,
            tsd_counter: 0.0,
            tsd_hold_height: 8,
            low_clear: 0.0,
            low_clear_height: 0,
            low_clear_keep: 0,
            low_tidy: 0.0,
            low_tidy_height: 0,
            low_single: 0.0,
            low_single_height: 0,
            counter_fire_min: 0,
            counter_fire_early: 0.0,
            center_well_seed: 0.0,
            ren_potential: 0.0,
            tsd_slot_any: 0.0,
            pc_chance: 0.0,
            tetris_tsd_flex: 0.0,
            after_pc_seed: false,
            after_pc_no_rival: false,
            after_pc_vs_c4w_plain: false,
            td_pc_check: false,
            td_pick: 0,
            td_plan: 0,
            td_free_pc: false,
            td_attacked_well: false,
            td_attacked_clears: 1,
            soft_drop_rows: 0.0,
            soft_drop_non_spin: 0.0,
            input_keys: 0.0,
            tst_slot: 0.0,
            c_spin: 0.0,
            imperial_cross: 0.0,
            slot_relief: false,
            tslot_fired: false,
            c_spin_roof: 0.0,
            well_edge: 0.0,
            well_second: 0.0,
            template_piece: 8.0,
            opening_tsd: 12.0,
            template_bonus_only: false,
            tst_slot_low: 0.0,
            garbage_hole_overstack: -1.5,
            garbage_hole_cover: 0.0,
            c4w_wall_hole: 0.0,
            side_hole: 0.0,
            side_lead: 0.0,
            side_lead_cap: 0,
            c4w_max_height: 0,
            c4w_max_garbage: 0,
            c4w_garbage_dig_free: false,
            rival_ren: 0.0,
            rival_deficit: 0.0,
            rival_early_fire: 0.0,
            rival_fire_height: 15,
            rival_ren_gap: 0,
            rush_attack: 0.0,
            c4w_spawn_danger: false,
            rush_pressure: 0.0,
            rush_lethal: 0.0,
            rush_height: 0.0,
            rush_ren_overflow: 0.0,
            rush_finish: 0.0,
            rush: None,
            counter_cancel: 0.0,
            counter_sent: 0.0,
            counter: None,
            c4w_open: None,
            danger: None,
            danger_height: 0,
            c4w_mid_height: 0,
            c4w_mid_opponent: 0,
            c4w_odd_only: false,
            t_near: 0.0,
            well_ready: 0.0,
            col_transitions: 0.0,
            ready_rows: 0.0,
            waste_clear: 0.0,
            bumpiness: 0.0,
            bumpiness_sq: 0.0,
            fired_board: false,
            speculate: false,
            next_table: 0,
            speculate_deep: 0,
            speculate_keep: 0,
            speculate_share: 0,
            width_cap: 0,
            hold_value: [0.0; 7],
        }
    }
}

/// 手の報酬。`mv` は置いた手(操作の難しさを含む)、`result` はその結果。
pub fn reward(w: &Weights, rules: &Rules, mv: &Move, result: &ClearResult) -> f32 {
    let mut r = 0.0;
    if result.perfect_clear {
        r += w.perfect_clear;
    }
    if !result.perfect_clear || !w.perfect_clear_override {
        if result.back_to_back {
            r += w.back_to_back_clear;
        }
        if result.back_to_back_broken {
            r += w.back_to_back_broken;
        }
        let lines = result.lines as usize;
        r += match result.spin {
            Spin::None => w.normal_clears[lines.min(4)],
            Spin::Mini => w.mini_spin_clears[lines.min(2)],
            Spin::Full => w.spin_clears[lines.min(3)],
        };
        if result.lines > 0 {
            r += w.combo_attack * rules.combo_attack(result.ren) as f32;
        }
        if result.ren == 0 && result.spin == Spin::None && (1..=3).contains(&lines) {
            r += w.waste_clear;
        }
    }
    // TST を撃つと C-spin の骨組みの点(`c_spin_roof`)が消えるので、その分を返す(組んだ骨組みを撃たずに抱えないように)
    if result.spin == Spin::Full && result.lines == 3 {
        r += w.c_spin_roof;
    }
    if mv.placement.location.piece == Piece::T && (result.lines < 2 || result.spin != Spin::Full) {
        r += w.wasted_t;
    }
    r += w.soft_drop_section * mv.soft_drop_sections as f32;
    if result.spin != Spin::Full {
        r += w.soft_drop_non_spin * mv.soft_drop_sections as f32;
    }
    r += w.mid_air_stop * mv.mid_air_stops as f32;
    r += w.input_keys * mv.inputs as f32;
    if mv.soft_drop_sections > 0 {
        // ソフトドロップで落とした段数の目安: 出現位置の高さから置いた位置まで
        let rows = (rules.spawn().y - mv.placement.location.y).max(0);
        r += w.soft_drop_rows * rows as f32;
    }
    r
}

/// 盤面の高さ `top` が `Weights::high_well_height` をどれだけ超えたか(0〜1。4段超えたら1)。
fn high_ratio(w: &Weights, top: u32) -> f32 {
    if w.high_well_height == 0 { 0.0 } else { (top.saturating_sub(w.high_well_height) as f32 / 4.0).min(1.0) }
}

/// 高い盤面で、B2B を切って1〜3列を消した手の点(`Weights::high_skim`)。`top` は置く前の高さ(せり上がりを含む)。
pub fn high_skim_value(w: &Weights, result: &ClearResult, top: u32) -> f32 {
    if result.back_to_back_broken && (1..=3).contains(&result.lines) { w.high_skim * high_ratio(w, top) } else { 0.0 }
}

/// テトリスの井戸(一番低い列)の列と、その列だけを残して埋まっている段数。
fn tetris_well(board: &Board) -> (usize, u32, u32) {
    let (x, h) = (0..WIDTH).map(|x| (x, board.column_height(x))).min_by_key(|&(_, h)| h).unwrap();
    let full = board.cols.iter().enumerate().filter(|&(k, _)| k != x).fold(!0u64, |acc, (_, &c)| acc & c);
    (x, h, (full >> h).trailing_ones())
}

/// 高い盤面で、打てるテトリスを打たなかった手の点(`Weights::tetris_wait`)。`has_i` は操作ミノか HOLD が I か、
/// `top` は置く前の高さ(せり上がり・予告を含む)。
pub fn tetris_wait_value(w: &Weights, before: &Board, has_i: bool, placed: Piece, result: &ClearResult, top: u32) -> f32 {
    if w.tetris_wait == 0.0
        || !has_i
        || top < w.tetris_wait_height
        || result.lines == 4
        || result.perfect_clear
        || (result.spin == Spin::Full && result.lines >= 2)
        || tetris_well(before).2 < 4
    {
        return 0.0;
    }
    w.tetris_wait * if placed == Piece::I { 2.0 } else { 1.0 }
}

/// 盤面の評価。
pub fn evaluate(w: &Weights, rules: &Rules, board: &Board, back_to_back: bool, ctx: &EvalContext) -> f32 {
    let (t_available, garbage) = (ctx.t_available, ctx.garbage);
    let mut e = 0.0;
    if back_to_back {
        e += w.has_back_to_back;
    }

    // 中盤の作戦(M5)
    if w.tsd_slot_any != 0.0 {
        e += w.tsd_slot_any * shape::tsd_slots(board).len().min(2) as f32;
    }
    if w.tetris_tsd_flex != 0.0 {
        e += w.tetris_tsd_flex * shape::tetris_tsd_flex(board).min(2) as f32;
    }
    // 【2026-11-01・ユーザー】いきなり REN を組むのは対策されると弱いので、序盤は中あけの項目を使わない
    // 【2026-11-03・ユーザー】作戦層の「早撃ち」では C4W を組まない
    // 【2026-11-13・ユーザー「C4Wを禁止するモードを設けたい」】C4W を使わないモードでも組まない
    // 【2026-11-14・ユーザー「高い時はC4Wを組まない」】盤面が高い時(c4w_max_height を超えた時)も組まない
    let too_high = w.c4w_max_height > 0 && board.max_height() + garbage.extra_height > w.c4w_max_height;
    // 【2026-11-14・ユーザー「せり上がりが8段以上でC4Wを目指すのはやめてほしい」】おじゃまが多くせり上がった時も組まない
    let garbage_rows = || if w.c4w_garbage_dig_free { shape::garbage_rows_walled(board) } else { shape::garbage_rows(board) };
    let too_high = too_high || (w.c4w_max_garbage > 0 && !w.c4w_safety && garbage_rows() + garbage.extra_height >= w.c4w_max_garbage);
    // 【2026-12-14・ユーザー】決まった線の代わりに、組み切るまでの安全度で決める
    let too_high = if w.c4w_safety { !c4w_safe(w, board, garbage.extra_height, ctx.opponent_threat) } else { too_high };
    // 壁の穴は、高さやおじゃまの上限で C4W の評価を切った後も減点する(高い盤面で撃つ REN が壁の欠けで切れないように)
    if w.c4w_wall_hole != 0.0 && !ctx.opening && !ctx.no_c4w && !ctx.strategy.avoids_c4w() {
        e += w.c4w_wall_hole * shape::c4w_wall_holes(board) as f32;
    }
    if w.side_hole != 0.0 && !ctx.opening && !ctx.no_c4w && !ctx.strategy.avoids_c4w() {
        e += w.side_hole * shape::side_holes(board) as f32;
    }
    if !ctx.opening && !ctx.no_c4w && !ctx.strategy.avoids_c4w() && !too_high {
        if w.side_lead != 0.0 && shape::center_well_rows_connected(board) == 0 {
            let cap = if w.side_lead_cap == 0 { 3 } else { w.side_lead_cap };
            e += w.side_lead * shape::side_lead(board).min(cap) as f32;
        }
        e += center_well_value(w, rules, board, ctx);
        if ctx.strategy == Strategy::C4WRival && w.rival_ren != 0.0 {
            e += w.rival_ren * ren_potential(rules, board, ctx.consecutive_clears) as f32;
        }
        if ctx.strategy == Strategy::C4WRival && w.rival_deficit != 0.0 {
            e += w.rival_deficit * ctx.opponent_rows.saturating_sub(shape::ren_rows(board)) as f32;
        }
    }
    if w.garbage_hole_cover != 0.0 && !ctx.opening {
        e += w.garbage_hole_cover * shape::garbage_hole_cover(board) as f32;
    }
    if w.pc_chance != 0.0 && shape::pc_possible(board) {
        e += w.pc_chance;
    }
    if w.tst_slot != 0.0 {
        e += w.tst_slot * shape::tst_slots(board).len().min(2) as f32;
    }
    if w.tst_slot_low != 0.0 && board.max_height() <= 10 {
        e += w.tst_slot_low * shape::tst_slots(board).len().min(2) as f32;
    }
    if w.c_spin != 0.0 {
        e += w.c_spin * shape::c_spins(board).min(1) as f32;
    }
    if w.imperial_cross != 0.0 {
        e += w.imperial_cross * shape::imperial_crosses(board).min(1) as f32;
    }
    if w.t_notch != 0.0 || w.t_dagger != 0.0 {
        let (open, chain) = shape::t_notches(board);
        if open {
            e += w.t_notch;
        }
        e += w.t_dagger * chain.saturating_sub(1) as f32;
    }
    if w.tsd_stock != 0.0 {
        e += w.tsd_stock * tsd_chain(board).saturating_sub(1) as f32;
    }

    // T溝: 見つかった溝に T を入れたと仮定し、消える行数で点を付ける(2行以上消えるなら消して次を探す)
    let mut b = *board;
    let mut fired = false;
    for _ in 0..t_available {
        let Some(loc) = tslot_left(&b).or_else(|| tslot_right(&b)) else { break };
        let mut filled = b;
        filled.place(&loc);
        let lines = filled.full_lines().count_ones() as usize;
        e += w.tslot[lines.min(3)];
        if lines > 1 {
            filled.remove_lines(filled.full_lines());
            b = filled;
            fired = true;
        }
    }
    let fired_board = fired && w.fired_board;
    let fired = fired && (w.tslot_fired || w.fired_board);
    let base = if fired { &b } else { board };

    // 穴と、穴の上に被さったマス(slot_relief なら、回して入れられる溝に T を置いた盤面で数える)
    let mut relieved = if w.slot_relief { shape::fill_spin_slots(base, rules.spawn()) } else { *base };
    // C-spin の骨組みの点と、屋根の下の T の空きを穴として数えない盤面
    if w.c_spin_roof != 0.0 {
        if let Some(roof) = shape::c_spin_roof(board, rules.spawn()) {
            e += w.c_spin_roof;
            // TSD を撃った後の盤面で数える時は、行がずれるので空きの分は引かない
            for (x, y) in roof.open {
                if !fired && board.column_height(x as usize) as i8 > y + 1 {
                    relieved.cols[x as usize] |= 1 << y;
                }
            }
        }
    }
    let mut holes = 0;
    let mut coveredness = 0;
    for &c in &relieved.cols {
        let height = 64 - c.leading_zeros();
        let mut h = !c & ((1u64 << height) - 1);
        holes += h.count_ones();
        while h != 0 {
            let y = h.trailing_zeros();
            coveredness += (height - y).min(w.max_cell_covered_height);
            h &= h - 1;
        }
    }
    // 低い時は整地の点を弱める(2026-12-20)
    let tidy = if ctx.low && w.low_tidy != 0.0 { w.low_tidy } else { 1.0 };
    e += tidy * w.holes * holes as f32;
    e += tidy * w.cell_coveredness * coveredness as f32;

    // テトリスの井戸の深さ
    let (well_x, _, depth) = tetris_well(if fired_board { base } else { board });
    if w.bumpiness != 0.0 || w.bumpiness_sq != 0.0 {
        let (sum, sq) = bumpiness(base, well_x);
        e += w.bumpiness * sum as f32 + w.bumpiness_sq * sq as f32;
    }
    // 高い時は、深すぎる分の点を `high_well_extra` に寄せていく
    let deep = if w.high_well_height > 0 { depth.saturating_sub(w.high_well_rows) as f32 } else { 0.0 };
    let high = high_ratio(w, board.max_height() + garbage.extra_height);
    e += w.tetris_well_depth * depth as f32 + high * (w.high_well_extra - w.tetris_well_depth) * deep;
    // 井戸の列の位置(端の列・端から2列目は TSD ドネイトと両立しにくい)
    if depth > 0 {
        let d = depth.min(4) as f32;
        match well_x.min(WIDTH - 1 - well_x) {
            0 => e += w.well_edge * d,
            1 => e += w.well_second * d,
            _ => {}
        }
    }

    // 高さ(予告の分を上乗せ)
    e += w.pending_garbage * garbage.pending as f32;
    let top = board.max_height() + garbage.extra_height;
    if top > 20 {
        e += w.overflow * (top - 20) as f32;
    }
    // 【2026-11-15】高さの点が正(C4W の壁を高く積む向き)でも、受けるおじゃまの分には付けない(付けると、低い時は
    // 予告を相殺せずに受ける方が得になり、相手を見ずに相殺を外していた: run16 の height は +0.30)
    e += if w.garbage_height_no_bonus && w.height > 0.0 {
        w.height * board.max_height() as f32
    } else {
        w.height * top as f32
    };
    if top > 10 {
        e += w.height_upper_half * (top - 10) as f32;
    }
    if w.fired_board {
        e += w.height_upper_half * (base.max_height() + garbage.extra_height).saturating_sub(10) as f32;
    }
    if top > 15 {
        e += w.height_upper_quarter * (top - 15) as f32;
    }

    // 行方向の切り替わり(左右の壁は埋まり扱い)
    let full = (1u64 << tetrisai_core::board::HEIGHT) - 1;
    let mut transitions = (full ^ relieved.cols[0]).count_ones() + (full ^ relieved.cols[WIDTH - 1]).count_ones();
    for pair in relieved.cols.windows(2) {
        transitions += (pair[0] ^ pair[1]).count_ones();
    }
    e += tidy * w.row_transitions * transitions as f32;

    e + potential_value(w, board, depth)
}

/// その後の攻撃につながる形の点(`Weights::t_near` から `Weights::ready_rows` まで)。`depth` はテトリスの井戸の深さ。
fn potential_value(w: &Weights, board: &Board, depth: u32) -> f32 {
    let mut e = 0.0;
    if w.t_near != 0.0 {
        e += w.t_near * shape::near_notches(board) as f32;
    }
    if w.well_ready != 0.0 && depth >= 4 {
        e += w.well_ready;
    }
    if w.col_transitions != 0.0 {
        e += w.col_transitions * board.cols.iter().map(|&c| (c ^ (c << 1 | 1)).count_ones()).sum::<u32>() as f32;
    }
    if w.ready_rows != 0.0 {
        e += w.ready_rows * shape::ready_rows(board) as f32;
    }
    e
}

/// 井戸の列 `well` を除いた、隣の列との高さの差の合計と、差の2乗の合計。
fn bumpiness(board: &Board, well: usize) -> (u32, u32) {
    let heights = (0..WIDTH).filter(|&x| x != well).map(|x| board.column_height(x));
    heights.clone().zip(heights.skip(1)).fold((0, 0), |(sum, sq), (a, b)| {
        let d = a.abs_diff(b);
        (sum + d, sq + d * d)
    })
}

/// 中あけの項目(中あけの行・左右の差・空中TSD・種3・貯めた REN の火力)。
fn center_well_value(w: &Weights, rules: &Rules, board: &Board, ctx: &EvalContext) -> f32 {
    let mut e = 0.0;
    // 【2026-12-14・ユーザー】C4W の中の TSD ドネイトは、撃った後の盤面で中あけを数える
    let donate = if w.c4w_donate != 0.0 || w.c4w_donate_rows { shape::c4w_donate(board) } else { None };
    let threat = if w.c4w_donate_threat == 0 { 4 } else { w.c4w_donate_threat };
    // 予告が来た(せり上がった)後は付けない。付けると、相殺に撃つよりドネイトを残す手が得になってしまう
    if donate.is_some() && ctx.opponent_threat >= threat && ctx.garbage.extra_height == 0 {
        e += w.c4w_donate;
    }
    if w.c4w_seed_mid != 0.0 && shape::c4w_seed_mid(board) {
        e += w.c4w_seed_mid;
    }
    let board = match donate {
        Some(ref after) if w.c4w_donate_rows => after,
        _ => board,
    };
    if w.center_well_rows != 0.0 || w.center_well_side_diff != 0.0 {
        // 【2026-11-14・ユーザー「C4Wを積む際に穴をあけて積み上げたため途中でRENがつながらなくなることがある」】
        // 穴のある壁の行より上の中あけは REN でつながらないので数えない
        let rows = shape::center_well_rows_connected(board);
        if rows > 0 {
            e += w.center_well_rows * rows as f32;
            e += w.center_well_side_diff * shape::center_well_side_diff(board) as f32;
        }
    }
    if w.air_tsd_slot != 0.0 {
        e += w.air_tsd_slot * shape::has_air_tsd(board).min(1) as f32;
    }
    if w.center_well_seed != 0.0 && shape::center_well_seed(board) == 3 {
        e += w.center_well_seed;
    }
    if w.garbage_hole_overstack != 0.0 {
        e += w.garbage_hole_overstack * shape::garbage_hole_overstack(board) as f32;
    }
    if w.ren_potential != 0.0 {
        e += w.ren_potential * ren_potential(rules, board, ctx.consecutive_clears) as f32;
    }
    e
}

/// 対抗の時に、相手より少ない行数のまま撃ち始めた手の点。相手が撃ち始めて行数が減れば、減点は無くなる。
pub fn rival_fire_value(w: &Weights, strategy: Strategy, prior: u32, lines: u32, board_before: &Board, opponent_rows: u32) -> f32 {
    if w.rival_early_fire == 0.0 || strategy != Strategy::C4WRival || prior > 0 || lines == 0 {
        return 0.0;
    }
    if board_before.max_height() > w.rival_fire_height {
        return 0.0;
    }
    let rows = shape::ren_rows(board_before);
    if rows >= 2 && rows < opponent_rows {
        w.rival_early_fire
    } else {
        0.0
    }
}

/// TSD・TST を撃つタイミングの点。`height` は置く前の盤面の高さ(せり上がった分を含む)、`pending` は置く前の予告の行数。
pub fn tsd_fire_value(w: &Weights, result: &ClearResult, height: u32, pending: u32) -> f32 {
    if result.spin != Spin::Full || result.lines < 2 {
        return 0.0;
    }
    if pending > 0 {
        w.tsd_counter
    } else if result.lines == 2 && height <= w.tsd_hold_height {
        w.tsd_low_fire
    } else {
        0.0
    }
}

/// 盤面が低い時の小さな消去(Tスピンでない1〜3列消し)の点(`Weights::low_clear`)。`height` は置く前の盤面の高さ
/// (せり上がった分を含む)、`pending` は置く前の予告の行数。予告がある時(相殺が要る時)は付けない。
pub fn low_clear_value(w: &Weights, result: &ClearResult, height: u32, pending: u32) -> f32 {
    if pending > 0 || result.perfect_clear || result.spin == Spin::Full {
        return 0.0;
    }
    let mut v = 0.0;
    if height <= w.low_clear_height && (1..=3).contains(&result.lines) {
        v += w.low_clear;
    }
    if height <= w.low_single_height && result.lines == 1 {
        v += w.low_single;
    }
    v
}

/// 高くない時に、I で3列だけ消した手の点(`Weights::triple_clear`)。`height` は置く前の高さ、`pending` は残っていた予告の行数。
pub fn triple_clear_value(w: &Weights, result: &ClearResult, piece: Piece, height: u32, pending: u32) -> f32 {
    if piece == Piece::I && result.lines == 3 && !result.perfect_clear && height + pending <= w.triple_clear_height {
        w.triple_clear
    } else {
        0.0
    }
}

/// `low_clear_value` を付けない手か(`Weights::low_clear_keep`)。`prior` はこの手の前に続いていた消去の回数、`before` は置く前の盤面。
pub fn low_clear_exempt(w: &Weights, prior: u32, before: &Board) -> bool {
    w.low_clear_keep > 0 && (prior >= w.low_clear_keep || shape::ren_rows(before) >= 2)
}

/// 迎え撃ちで、大きな攻撃(Tスピン・テトリス)を撃つ時機の点(`Weights::counter_fire_min`)。`pending` は置く前の予告の行数。
/// 予告が `counter_fire_min` 行より少なければ(相手の REN の1回が小さければ)撃たずにためておくよう `counter_fire_early` を付ける。
pub fn counter_fire_value(w: &Weights, result: &ClearResult, pending: u32) -> f32 {
    if w.counter_fire_min == 0 || result.perfect_clear {
        return 0.0;
    }
    // 【2026-11-14・ユーザー「TSSも止めて再比較」】TSD だけを止めると、T を Tスピンシングルで使ってしまった(TSS 0.38→1.09回/局)。
    // T を溝にためたまま受けるため、Tスピン(シングルを含む)とテトリスを、予告が少ない時は撃たない
    let big = (result.spin == Spin::Full && result.lines >= 1) || (result.spin == Spin::None && result.lines == 4);
    if big && pending < w.counter_fire_min {
        w.counter_fire_early
    } else {
        0.0
    }
}

/// T を順に入れていった時に使える TSD の溝の数(3つまで)。
pub fn tsd_chain(board: &Board) -> u32 {
    let mut b = *board;
    for n in 0..3 {
        let Some(loc) = tslot_left(&b).or_else(|| tslot_right(&b)) else { return n };
        b.place(&loc);
        let full = b.full_lines();
        if full.count_ones() != 2 {
            return n;
        }
        b.remove_lines(full);
    }
    3
}

/// 相手を仕留められる TSD を構えている局面の点(`Weights::lethal_ready`)。`t_ready` は T を使える見込みがあるか。
pub fn lethal_ready_value(w: &Weights, rules: &Rules, ctx: &BattleContext, board: &Board, back_to_back: bool, t_ready: bool) -> f32 {
    if w.lethal_ready == 0.0 || !t_ready {
        return 0.0;
    }
    let Some(danger) = ctx.opponent_danger else { return 0.0 };
    if dodge_useless(w, danger, ctx.opponent_tetris_well) {
        return 0.0;
    }
    let attack = rules.line_attack(2, Spin::Full) + if back_to_back { rules.attack.back_to_back_bonus } else { 0 };
    if attack.saturating_sub(ctx.opponent_cancel) < 20u32.saturating_sub(danger) || shape::tsd_slots(board).is_empty() {
        return 0.0;
    }
    w.lethal_ready
}

/// 相殺外し(予告を受けてから撃つ)が役に立たない相手か(`Weights::dodge_min_height`・`dodge_needs_no_well`)。
/// `danger` は相手の危なさ(相手の高さ + 相手への予告)、`tetris_well` は相手にテトリス用の井戸があるか。
pub fn dodge_useless(w: &Weights, danger: u32, tetris_well: bool) -> bool {
    w.dodge_min_height > 0 && (danger < w.dodge_min_height || (w.dodge_needs_no_well && tetris_well))
}

/// 中あけの行数。`c4w_donate_rows` なら、C4W の中の TSD ドネイトを撃った後の盤面で数える。
fn well_rows(w: &Weights, board: &Board) -> u32 {
    if w.c4w_donate_rows { shape::c4w_rows_with_donate(board) } else { shape::center_well_rows_connected(board) }
}

/// 予告が無いのに C4W の中の TSD ドネイトを撃った手の点(`Weights::c4w_donate_early`)。`before` は置く前の盤面、
/// `pending` は置く前に残っていた予告の行数。
pub fn c4w_donate_fire_value(w: &Weights, before: &Board, result: &tetrisai_core::ClearResult, pending: u32) -> f32 {
    if w.c4w_donate_early == 0.0 || pending > 0 || result.lines != 2 || result.spin != tetrisai_core::Spin::Full {
        return 0.0;
    }
    if shape::c4w_donate(before).is_some() { w.c4w_donate_early } else { 0.0 }
}

/// C4W を組み切るまで安全か(`Weights::c4w_safety`)。高さ + 予告の上乗せ(`extra`) + 相手がすぐ撃てる攻撃(`threat`)
/// + 組み切るまでに積む行数(`c4w_safety_rows` まで) + 余裕が、天井の 20 段を超えなければ安全。組み切った後は、積む行数を 0 として持ちこたえられるかを見る。
pub fn c4w_safe(w: &Weights, board: &Board, extra: u32, threat: u32) -> bool {
    let target = if w.c4w_target_rows == 0 { 8 } else { w.c4w_target_rows };
    let mut to_go = target.saturating_sub(well_rows(w, board));
    if w.c4w_safety_rows > 0 {
        to_go = to_go.min(w.c4w_safety_rows);
    }
    let limit = if w.c4w_safety_limit == 0 { 20 } else { w.c4w_safety_limit };
    board.max_height() + extra + threat + to_go + w.c4w_safety_margin <= limit
}

/// 組み切る前に、安全なのに REN を撃ち始めた手の点(`Weights::c4w_early_fire`)。`prior` はこの手の前に続いていた消去の回数。
/// 中あけの行が減った消去を「撃ち始め」とみなし、足りない行の数だけ減点する。
pub fn c4w_early_fire_value(w: &Weights, before: &Board, after: &Board, lines: u32, prior: u32, extra: u32, threat: u32) -> f32 {
    if !w.c4w_safety || w.c4w_early_fire == 0.0 || lines == 0 || prior > 0 {
        return 0.0;
    }
    let rows = well_rows(w, before);
    let target = if w.c4w_target_rows == 0 { 8 } else { w.c4w_target_rows };
    if rows < 2 || rows >= target || well_rows(w, after) >= rows {
        return 0.0;
    }
    if !c4w_safe(w, before, extra, threat) {
        return 0.0;
    }
    w.c4w_early_fire * (target - rows) as f32
}

/// T字のくぼみを、消さずに埋めた手の点(`Weights::t_notch_fill`)。屋根をかけただけなら、くぼみは残っているので付けない。
pub fn t_notch_fill_value(w: &Weights, before: &Board, after: &Board, lines: u32) -> f32 {
    if w.t_notch_fill == 0.0 || lines > 0 {
        return 0.0;
    }
    let had = shape::t_notches(before).1;
    if had == 0 {
        return 0.0;
    }
    w.t_notch_fill * had.saturating_sub(shape::t_notches(after).1) as f32
}

/// T字のくぼみ・TSD の溝を、Tスピン以外の消去で壊した手の点(`Weights::t_notch_clear`)。`pending` は置く前に残っていた予告の行数。
pub fn t_notch_clear_value(w: &Weights, before: &Board, after: &Board, loc: &PieceLocation, result: &ClearResult, pending: u32) -> f32 {
    if w.t_notch_clear == 0.0 || pending > 0 || !(1..=3).contains(&result.lines) || result.spin == Spin::Full || result.perfect_clear {
        return 0.0;
    }
    let had = shape::t_notches(before).1;
    let lost = if had == 0 { 0 } else { had.saturating_sub(shape::t_notches(after).1) };
    // T字の形に T を入れたのに、1列しか消えない手(空きが余分にある形も含む)
    let wasted = loc.piece == Piece::T && loc.rotation == Rotation::South && result.lines == 1;
    w.t_notch_clear * lost.max(wasted as u32) as f32
}

/// あと少しで TSD になる溝を、ほかの手で減らした点(`Weights::t_near_fill`)。`had` は置く前の溝の数(`shape::near_notches`)、
/// `pending` は置く前に残っていた予告の行数。T が見えているか・中あけがあるかは、呼ぶ側で見て `had` を 0 にする。
pub fn t_near_fill_value(w: &Weights, had: u32, after: &Board, piece: Piece, result: &ClearResult, pending: u32) -> f32 {
    if w.t_near_fill == 0.0 || had == 0 || result.perfect_clear || result.lines == 4 || (result.spin == Spin::Full && result.lines >= 2) {
        return 0.0;
    }
    // T を使ってしまう手は、相殺のためでも TSD のほうが多く打ち消せるので減点する
    if pending > 0 && result.lines > 0 && piece != Piece::T {
        return 0.0;
    }
    w.t_near_fill * had.saturating_sub(shape::near_notches(after)) as f32
}

/// 危ない時に、組んだ C4W の REN で消した手の点(`Weights::c4w_danger_fire`)。引数は `c4w_early_fire_value` と同じ。
/// 中あけの行が減った3行以下の消去だけを数える(テトリスや、端の溝だけを消した手には付けない)。
pub fn c4w_danger_fire_value(w: &Weights, before: &Board, after: &Board, lines: u32, prior: u32, extra: u32, threat: u32) -> f32 {
    if !w.c4w_safety || w.c4w_danger_fire == 0.0 || !(1..=3).contains(&lines) {
        return 0.0;
    }
    let rows = well_rows(w, before);
    let min = if prior > 0 { 1 } else if w.c4w_danger_fire_rows == 0 { 4 } else { w.c4w_danger_fire_rows };
    if rows < min || well_rows(w, after) >= rows || c4w_safe(w, before, extra, threat.max(w.c4w_danger_threat)) {
        return 0.0;
    }
    w.c4w_danger_fire
}

/// 消さない手で、中あけの行(下からつながった行)を減らした(真ん中を埋めた)点(`Weights::c4w_fill`)。
/// `before`・`after` は置く前と置いた後の盤面、`lines` はこの手で消した行数。
/// 安全度にかかわらず減点する(安全なら組み続け、危なければ手持ちの REN を撃つ。どちらでも埋めはしない)。
pub fn c4w_fill_value(w: &Weights, before: &Board, after: &Board, lines: u32) -> f32 {
    if w.c4w_fill == 0.0 || lines > 0 {
        return 0.0;
    }
    let rows = well_rows(w, before);
    let min = if w.c4w_fill_rows == 0 { 4 } else { w.c4w_fill_rows };
    if rows < min {
        return 0.0;
    }
    w.c4w_fill * rows.saturating_sub(well_rows(w, after)) as f32
}

/// 中あけが残っている(`shape::ren_rows` の見積もりが2行以上)のに REN を切った手の点。`prior` はこの手の前に続いていた消去の回数、`board` は置いた後の盤面。
/// `pressure` は追撃が来そうか(`ren_pressure`)。`ren_cut_calm` なら、追撃が来そうな時だけ減点する。
/// `before` は置く前の盤面(`ren_cut_c4w` は、井戸を埋めて壊す切り方も減点するため、置く前の行数で見る)。
pub fn ren_cut_value(w: &Weights, prior: u32, lines: u32, before: &Board, board: &Board, pressure: bool) -> f32 {
    if prior == 0 || lines > 0 || (w.ren_cut == 0.0 && w.ren_cut_c4w == 0.0) {
        return 0.0;
    }
    let cut = if shape::ren_rows(board) < 2 || (w.ren_cut_calm && !pressure) { 0.0 } else { w.ren_cut };
    // C4W を撃っている途中なら、相手がおとなしくても切らない
    let firing = if w.ren_cut_c4w != 0.0 && prior >= 3 && shape::ren_rows(before) >= 3 { w.ren_cut_c4w } else { 0.0 };
    cut.min(firing)
}

/// 長い REN を切る手の減点(`Weights::ren_cut_on`)を付ける場面か。`prior` は続けて消した回数。
pub fn ren_cut_on_applies(w: &Weights, prior: u32) -> bool {
    w.ren_cut_on != 0.0 && prior >= if w.ren_cut_on_min == 0 { 7 } else { w.ren_cut_on_min }
}

/// 低い時に、自分のマスの数を偶数に保つための点(`Weights::even_low`)。`root_height` は読み始めの自分の高さ、
/// `garbage` は盤面にまだ足していないおじゃまの行数(せり上がったとみなした分 + 残っている予告)。
pub fn even_low_value(w: &Weights, root_height: u32, board: &Board, garbage: u32) -> f32 {
    let limit = if w.even_low_height == 0 { 6 } else { w.even_low_height };
    if w.even_low == 0.0 || root_height > limit {
        return 0.0;
    }
    let cells: u32 = board.cols.iter().map(|c| c.count_ones()).sum();
    if (cells + 9 * garbage) % 2 == 1 { w.even_low } else { 0.0 }
}

/// `ren_short` で数える弱い消去か。`pending` は置く前に残っている予告(相殺に使う消去は数えない)、`top` は置く前の高さ。
pub fn ren_short_weak(w: &Weights, result: &ClearResult, pending: u32, top: u32) -> bool {
    w.ren_short != 0.0
        && (1..=3).contains(&result.lines)
        && result.spin == tetrisai_core::Spin::None
        && !result.perfect_clear
        && pending == 0
        && (w.ren_short_height == 0 || top <= w.ren_short_height)
}

/// T を発火(2行以上の Tスピン・パフェ)に使わなかった手か(`Weights::tst_t_only`)。
pub fn t_not_fired(piece: Piece, result: &ClearResult) -> bool {
    piece == Piece::T && !result.perfect_clear && !(result.spin == Spin::Full && result.lines >= 2)
}

/// 中盤の TST で、T を発火以外に使った手の点(`Weights::tst_t_only`)。
///
/// - TST の溝がある時に、T を発火以外に置いた手
/// - 溝を作った手のうち、T で作った・読みの中でそれまでに T を発火以外に使った(`spent`)・発火用の T が見えていない
///   (`t_left` が false)もの。T を使わないと組めない時は、溝を作ること自体が損になる
pub fn tst_t_value(w: &Weights, rules: &Rules, before: &Board, after: &Board, piece: Piece, result: &ClearResult, spent: bool, t_left: bool) -> f32 {
    if w.tst_t_only == 0.0 || (piece == Piece::T && !t_not_fired(piece, result)) {
        return 0.0;
    }
    let aims = |b: &Board| {
        shape::tst_slots(b).len() + (w.tst_t_roof && shape::c_spin_roof(b, rules.spawn()).is_some()) as usize
    };
    let had = aims(before);
    if piece == Piece::T && had > 0 {
        return w.tst_t_only;
    }
    if (piece == Piece::T || spent || !t_left) && aims(after) > had { w.tst_t_only } else { 0.0 }
}

/// C4W の積み込み中に、中央4列へ TST の溝を作った手の点(`Weights::c4w_tst`)。
pub fn c4w_tst_value(w: &Weights, before: &Board, after: &Board, lines: u32) -> f32 {
    if w.c4w_tst == 0.0 || lines > 0 || shape::center_well_rows(before) < 2 {
        return 0.0;
    }
    let center = |b: &Board| shape::tst_slots(b).iter().filter(|l| (3..=6).contains(&l.x)).count();
    if center(after) > center(before) { w.c4w_tst } else { 0.0 }
}

/// 追撃が来そうか(`ren_cut_calm` で使う)。`pending` はこの手を置く前に残っている予告(まだ打ち消していない行数)。
/// 予告が残っている・相手が次に撃てる攻撃の見積もりが `ren_cut_threat` 行(0 なら 4)以上・相手が REN の途中(`opponent_cancel`)。
pub fn ren_pressure(w: &Weights, pending: u32, battle: &BattleContext) -> bool {
    let threat = if w.ren_cut_threat == 0 { 4 } else { w.ren_cut_threat };
    pending > 0 || battle.opponent_threat >= threat || battle.opponent_cancel > 0
}

/// 中あけに貯めた REN の火力(行数)。今の REN(`consecutive_clears` 回続けて消した)の続きから、
/// `shape::ren_rows` の行数だけ REN を続けたときの、REN 表による攻撃の合計。
pub fn ren_potential(rules: &Rules, board: &Board, consecutive_clears: u32) -> u32 {
    // 次に消す手の REN は consecutive_clears(PlayerState::apply と同じ数え方)
    (0..shape::ren_rows(board)).map(|k| rules.combo_attack(consecutive_clears + k)).sum()
}

/// 対戦の駆け引きの評価。`outgoing` はこの局面までに相手に届く攻撃(相殺に使った分を除く)、
/// `our_top` は自分の盤面の高さ(予告の分を上乗せしたもの)。
/// `chunk` はこの局面までに1回にまとめて届く攻撃の最大(REN 中にためてまとめて送る分。自分への予告の相殺を除く)。
/// `single` はこの局面までに1回の消去で届いた攻撃の最大(相殺を除く。`Weights::lethal_chunk` で使う)。
/// `cancelled` はこの局面までに自分への予告を打ち消した攻撃の行数(迎え撃ちで使う)。
pub fn battle_value(w: &Weights, ctx: &BattleContext, outgoing: u32, chunk: u32, single: u32, our_top: u32, cancelled: u32) -> f32 {
    let mut v = w.attack_sent * outgoing as f32;
    if ctx.strategy == Strategy::Counter {
        v += w.counter_cancel * cancelled as f32 + w.counter_sent * outgoing as f32;
    }
    if ctx.strategy == Strategy::Rush {
        v += w.rush_attack * outgoing as f32;
        v += w.rush_height * our_top as f32;
        if let Some(danger) = ctx.opponent_spawn_danger {
            v += w.rush_pressure * outgoing as f32 * (danger as f32 / 20.0);
            let margin = 20u32.saturating_sub(danger);
            let net = chunk.saturating_sub(ctx.opponent_cancel);
            if chunk > 0 && net >= margin {
                v += w.rush_lethal;
            }
            if margin <= 8 {
                v += w.rush_finish * net.min(margin) as f32 / margin.max(1) as f32;
            }
        }
        let ren_top = our_top + ctx.opponent_ren;
        if ren_top > 20 {
            v += w.rush_ren_overflow * (ren_top - 20) as f32;
        }
    }
    if let Some(danger) = ctx.opponent_danger {
        v += w.attack_sent_danger * outgoing as f32 * (danger as f32 / 20.0);
        if dodge_useless(w, danger, ctx.opponent_tetris_well) {
            // 相殺外しが役に立たない相手には、相殺した行にも届けた行と同じ点を付け、受けてから撃つ手を得にしない
            v += w.attack_sent_danger * cancelled as f32 * (danger as f32 / 20.0);
        } else if w.cancel_danger {
            v += w.attack_sent_danger * cancelled as f32 * (ctx.own_danger as f32 / 20.0);
        }
        let margin = 20u32.saturating_sub(danger);
        let hit = if w.lethal_chunk { single.saturating_sub(ctx.opponent_cancel) } else { ctx.gauge + outgoing };
        if outgoing > 0 && hit >= margin {
            v += w.lethal;
        }
        let threat_top = our_top + ctx.opponent_threat;
        if threat_top > 20 {
            v += w.threat_overflow * (threat_top - 20) as f32;
        }
        if ctx.opponent_pc {
            let keep = if w.pc_guard_height == 0 { 9 } else { w.pc_guard_height };
            v += w.pc_guard * our_top.saturating_sub(keep) as f32;
        }
        let ren_top = our_top + ctx.opponent_ren;
        if ren_top > 20 {
            v += w.ren_threat_overflow * (ren_top - 20) as f32;
        }
    }
    v
}

/// 相手が次に撃てる攻撃の見積もり(行数)。相手の盤面の T溝(TSS/TSD/TST)とテトリスの井戸のうち
/// 大きいほうに、相手の攻撃ゲージと B2B の加算を足す。
pub fn opponent_threat(rules: &Rules, board: &Board, gauge: u32, back_to_back: bool) -> u32 {
    let mut best = 0;
    if let Some(loc) = tslot_left(board).or_else(|| tslot_right(board)) {
        let mut filled = *board;
        filled.place(&loc);
        let lines = filled.full_lines().count_ones();
        best = best.max(rules.line_attack(lines, Spin::Full));
    }
    // テトリスの井戸: 一番低い列以外がそろっている深さが4以上
    let (well_x, well_h) = (0..WIDTH).map(|x| (x, board.column_height(x))).min_by_key(|&(_, h)| h).unwrap();
    let full_except_well =
        board.cols.iter().enumerate().filter(|&(x, _)| x != well_x).fold(!0u64, |acc, (_, &c)| acc & c);
    if (full_except_well >> well_h).trailing_ones() >= 4 {
        best = best.max(rules.line_attack(4, Spin::None));
    }
    if best > 0 && back_to_back {
        best += rules.attack.back_to_back_bonus;
    }
    best + gauge
}

/// 左側に屋根がある T溝(CC2 の well_known_tslot_left と同じ)。
fn tslot_left(board: &Board) -> Option<PieceLocation> {
    for x in 0..WIDTH - 2 {
        let y = board.column_height(x) as i8;
        if board.column_height(x + 1) as i8 >= y {
            continue;
        }
        let x = x as i8;
        if !board.occupied((x + 2, y - 1)) || board.occupied((x + 2, y)) || !board.occupied((x + 2, y + 1)) {
            continue;
        }
        return Some(PieceLocation::new(Piece::T, Rotation::South, x + 1, y));
    }
    None
}

/// 右側に屋根がある T溝(CC2 の well_known_tslot_right と同じ)。
fn tslot_right(board: &Board) -> Option<PieceLocation> {
    for x in 0..WIDTH - 2 {
        let y = board.column_height(x + 2) as i8;
        if board.column_height(x + 1) as i8 >= y {
            continue;
        }
        let x = x as i8;
        if !board.occupied((x, y - 1)) || board.occupied((x, y)) || !board.occupied((x, y + 1)) {
            continue;
        }
        return Some(PieceLocation::new(Piece::T, Rotation::South, x + 1, y));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 高い時は深すぎる井戸の点を付けない() {
        // 【2026-12-15・実機 debug_log_20261215_214854 の負け2局】
        let rules = Rules::ppt2();
        let board = |rows: usize| Board::from_rows(&vec![".#########"; rows]);
        let w = Weights { tetris_well_depth: 2.0, high_well_height: 10, ..Weights::default() };
        let off = Weights { high_well_height: 0, ..w.clone() };
        let diff = |rows: usize| {
            let ctx = EvalContext::default();
            evaluate(&w, &rules, &board(rows), false, &ctx) - evaluate(&off, &rules, &board(rows), false, &ctx)
        };
        assert_eq!(diff(10), 0.0, "10段までは変わらない");
        assert!((diff(12) + 8.0).abs() < 1e-3, "12段は深すぎる8段の分が半分 {}", diff(12));
        assert!((diff(14) + 20.0).abs() < 1e-3, "14段は深すぎる10段の分が無い {}", diff(14));
        let skim = ClearResult { lines: 1, back_to_back_broken: true, ..Default::default() };
        let w = Weights { high_skim: 6.0, ..w };
        assert_eq!(high_skim_value(&w, &skim, 14), 6.0);
        assert_eq!(high_skim_value(&w, &skim, 10), 0.0);
        assert_eq!(high_skim_value(&w, &ClearResult { lines: 1, ..Default::default() }, 14), 0.0, "B2B を切らない消し方には付けない");
    }

    #[test]
    fn 高い時は打てるテトリスの先延ばしを減点する() {
        // 【2026-12-16・実機 debug_log_20261216_181336 の5局目 3388手目の後】
        let ready = Board::from_rows(&[
            "####......", "######.##.", "######.###", "######.###", "######.###", "######.###", "######.###", ".#########", "####.#####",
        ]);
        let none = ClearResult::default();
        let w = Weights { tetris_wait: -3.0, ..Weights::default() };
        assert_eq!(tetris_wait_value(&w, &ready, true, Piece::O, &none, 9), -3.0, "I を HOLD したまま別のミノを置いた");
        assert_eq!(tetris_wait_value(&w, &ready, true, Piece::I, &none, 9), -6.0, "I をほかの所に置いた");
        assert_eq!(tetris_wait_value(&w, &ready, false, Piece::O, &none, 9), 0.0, "I が無い");
        assert_eq!(tetris_wait_value(&w, &ready, true, Piece::O, &none, 7), 0.0, "低い");
        assert_eq!(tetris_wait_value(&w, &ready, true, Piece::I, &ClearResult { lines: 4, ..none }, 9), 0.0, "テトリスを打った");
        let tsd = ClearResult { lines: 2, spin: Spin::Full, ..none };
        assert_eq!(tetris_wait_value(&w, &ready, true, Piece::T, &tsd, 9), 0.0, "TSD は先に撃ってよい");
        assert_eq!(tetris_wait_value(&w, &Board::default(), true, Piece::O, &none, 9), 0.0, "テトリスの形でない");
        assert_eq!(tetris_wait_value(&Weights::default(), &ready, true, Piece::I, &none, 9), 0.0, "既定では効かない");
    }

    fn rules() -> Rules {
        Rules::ppt2()
    }

    #[test]
    fn 低い時は受け終えた後のマスが奇数になる局面を減点する() {
        let w = Weights { even_low: -5.0, ..Weights::default() };
        let even = Board::from_rows(&["####......", "####......"]);
        let odd = Board::from_rows(&["####......", "#########."]);
        assert_eq!(even_low_value(&w, 2, &even, 0), 0.0);
        assert_eq!(even_low_value(&w, 2, &odd, 0), -5.0, "奇数ではパフェが取れない");
        assert_eq!(even_low_value(&w, 2, &odd, 1), 0.0, "奇数行を受けると偶数になる");
        assert_eq!(even_low_value(&w, 2, &odd, 4), -5.0, "偶数行を受けても奇数のまま");
        assert_eq!(even_low_value(&w, 2, &even, 3), -5.0, "偶数の時に奇数行を受けると奇数になる");
        assert_eq!(even_low_value(&w, 7, &odd, 0), 0.0, "6段を超えたら見ない");
    }

    #[test]
    fn c4wを撃っている途中なら相手がおとなしくてもrenを切る手を減点する() {
        let calm = BattleContext::default();
        let w = Weights { ren_cut: -4.0, ren_cut_calm: true, ren_cut_c4w: -12.0, ..Weights::default() };
        // 2026-12-19 実機の2局目 2587手目の後(中あけが4行残っている)
        let well = Board::from_rows(&["###....###", "###....###", "####...###", "#####..###", "#.########"]);
        assert_eq!(ren_cut_value(&w, 4, 0, &well, &well, ren_pressure(&w, 0, &calm)), -12.0);
        let filled = Board::from_rows(&["###....###", "###...####", "####.#####", "######.###", "#.########"]);
        assert_eq!(ren_cut_value(&w, 4, 0, &well, &filled, ren_pressure(&w, 0, &calm)), -12.0, "井戸を埋めて壊す切り方(実機の 2588手目)");
        assert_eq!(ren_cut_value(&w, 4, 1, &well, &well, ren_pressure(&w, 0, &calm)), 0.0, "消した手は切っていない");
        assert_eq!(ren_cut_value(&w, 2, 0, &well, &well, ren_pressure(&w, 0, &calm)), 0.0, "相殺だけの短い REN は今までどおり組み直してよい");
    }

    #[test]
    fn ren_cut_calmなら追撃が来そうな時だけrenを切る手を減点する() {
        // 中あけが6行残った盤面(左右3列ずつ埋まり、中央4列が空いている)
        let well = Board::from_rows(&["###....###"; 6]);
        let calm = BattleContext::default();
        let mut w = Weights { ren_cut: -4.0, ..Weights::default() };
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 0, &calm)), -4.0, "ren_cut_calm でなければ今までどおり");
        w.ren_cut_calm = true;
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 0, &calm)), 0.0, "打ち消しきって追撃も来そうにない");
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 2, &calm)), -4.0, "予告が残っている");
        let threat = BattleContext { opponent_threat: 4, ..BattleContext::default() };
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 0, &threat)), -4.0, "相手が次に4行撃てる");
        let small = BattleContext { opponent_threat: 2, ..BattleContext::default() };
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 0, &small)), 0.0, "相手の次の攻撃が小さい");
        let ren = BattleContext { opponent_cancel: 1, ..BattleContext::default() };
        assert_eq!(ren_cut_value(&w, 3, 0, &well, &well, ren_pressure(&w, 0, &ren)), -4.0, "相手が REN の途中");
    }

    #[test]
    fn 井戸の列の位置で減点する() {
        let w = Weights { well_edge: -2.0, well_second: -1.0, ..Weights::default() };
        let base = Weights::default();
        let ctx = EvalContext::default();
        let diff = |rows: &[&str]| {
            let b = Board::from_rows(rows);
            evaluate(&w, &rules(), &b, false, &ctx) - evaluate(&base, &rules(), &b, false, &ctx)
        };
        assert!((diff(&["#########."; 3]) - -6.0).abs() < 1e-5, "端の列・深さ3");
        assert!((diff(&[".#########"; 5]) - -8.0).abs() < 1e-5, "左の端も同じ。深さは4段まで");
        assert!((diff(&["########.#"; 2]) - -2.0).abs() < 1e-5, "端から2列目・深さ2");
        assert_eq!(diff(&["#######.##"; 4]), 0.0, "端から3列目は減点しない");
        assert_eq!(diff(&["####.#####"; 4]), 0.0, "中央も減点しない");
    }

    #[test]
    fn 穴があると評価が下がる() {
        let w = Weights::default();
        let flat = Board::from_rows(&["#########."]);
        let hole = Board::from_rows(&["#########.", "####.#####"]);
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        assert!(evaluate(&w, &rules(), &hole, false, &ctx) < evaluate(&w, &rules(), &flat, false, &ctx));
    }

    #[test]
    fn t溝を見つける() {
        // 左に屋根のある TSD の溝
        let board = Board::from_rows(&[
            "##........",
            "#...######",
            "##.#######",
        ]);
        let loc = tslot_left(&board).or_else(|| tslot_right(&board));
        assert!(loc.is_some());
        let w = Weights::default();
        let with = evaluate(&w, &rules(), &board, false, &EvalContext { t_available: 1, ..Default::default() });
        let without = evaluate(&w, &rules(), &board, false, &EvalContext::default());
        assert!((with - without - w.tslot[2]).abs() < 1e-5, "TSD の溝は tslot[2] の点");
    }

    #[test]
    fn renの始まりのただの消去だけにwaste_clearを付ける() {
        let rules = Rules::ppt2();
        let zero = Weights { wasted_t: 0.0, ..Weights::default() };
        let w = Weights { waste_clear: -4.0, ..zero.clone() };
        // 右の4列だけが空いた3段の盤面に、I を続けて寝かせて1段ずつ消す(2回目は REN の途中)
        let mut state = tetrisai_core::PlayerState::default();
        for x in 0..6 {
            state.board.cols[x] = 0b111;
        }
        for expected in [-4.0, 0.0] {
            let mv = *tetrisai_core::generate(&state.board, Piece::I, rules.spawn())
                .iter()
                .find(|m| m.soft_drop_sections == 0 && m.placement.location.sorted_cells().iter().all(|c| c.0 >= 6 && c.1 == 0))
                .expect("右の4マスに置ける");
            let result = state.apply(&mv.placement, &rules);
            assert_eq!((result.lines, result.perfect_clear), (1, false));
            assert_eq!(reward(&w, &rules, &mv, &result) - reward(&zero, &rules, &mv, &result), expected);
        }
    }

    #[test]
    fn 凸凹は井戸を除いて数えtsdを撃った後の盤面で見る() {
        // 高さ 2・4・0(井戸)・4・3・3・3・3・3・3: 井戸を飛ばして |2-4| + |4-4| + |4-3| = 3、2乗は 4 + 0 + 1 = 5
        let mut b = Board::new();
        for (x, h) in [2, 4, 0, 4, 3, 3, 3, 3, 3, 3].into_iter().enumerate() {
            b.cols[x] = (1u64 << h) - 1;
        }
        assert_eq!(bumpiness(&b, 2), (3, 5));
    }

    #[test]
    fn tslot_firedならtsdの溝を穴として減点しない() {
        let board = Board::from_rows(&["##........", "#...######", "##.#######"]);
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        // 溝の点と高さを除き、穴・被さり・行の切り替わりだけを比べる
        let zero = Weights { tslot: [0.0; 4], height: 0.0, tetris_well_depth: 0.0, ..Weights::default() };
        let fired = Weights { tslot_fired: true, ..zero.clone() };
        let gain = evaluate(&fired, &rules(), &board, false, &ctx) - evaluate(&zero, &rules(), &board, false, &ctx);
        assert!(gain > -zero.holes, "屋根の下の穴の分より多く戻る: {gain}");
        // T が来ない時は、今までどおり穴として数える
        let none = EvalContext::default();
        assert_eq!(evaluate(&fired, &rules(), &board, false, &none), evaluate(&zero, &rules(), &board, false, &none));
    }

    #[test]
    fn 相手の攻撃の準備を見積もる() {
        let rules = Rules::ppt2();
        // TSD の溝がある盤面
        let tsd = Board::from_rows(&["##........", "#...######", "##.#######"]);
        assert_eq!(opponent_threat(&rules, &tsd, 0, false), 4);
        assert_eq!(opponent_threat(&rules, &tsd, 0, true), 5, "B2B なら +1");
        assert_eq!(opponent_threat(&rules, &tsd, 3, false), 7, "ゲージの分を足す");
        // 4段そろった井戸(テトリス)
        let well = Board::from_rows(&["#########."; 4]);
        assert_eq!(opponent_threat(&rules, &well, 0, false), 4);
        assert_eq!(opponent_threat(&rules, &Board::new(), 0, false), 0);
    }

    #[test]
    fn とどめと相手の危なさ() {
        let w = Weights::default();
        // 相手は17段(余裕3段)。4行届けばとどめ、2行では足りない
        let ctx = BattleContext { opponent_danger: Some(17), ..Default::default() };
        let lethal = battle_value(&w, &ctx, 4, 4, 4, 5, 0);
        let not = battle_value(&w, &ctx, 2, 2, 2, 5, 0);
        assert!(lethal - not > w.lethal * 0.9, "{lethal} {not}");
        // 相手の情報が無ければ、届く攻撃の点(既定 0)だけ
        let none = BattleContext::default();
        assert_eq!(battle_value(&w, &none, 4, 4, 4, 5, 0), 0.0);
    }

    #[test]
    fn 仕留められるtsdを構えた局面の点() {
        let w = Weights { lethal_ready: 7.0, ..Weights::default() };
        let rules = Rules::ppt2();
        let slot = Board::from_rows(&["####......", "###...####", "####.#####"]);
        let flat = Board::from_rows(&["#######..#", "#########."]);
        let high = BattleContext { opponent_danger: Some(17), ..Default::default() };
        assert_eq!(lethal_ready_value(&w, &rules, &high, &slot, false, true), 7.0);
        assert_eq!(lethal_ready_value(&w, &rules, &high, &flat, false, true), 0.0, "溝が無い");
        assert_eq!(lethal_ready_value(&w, &rules, &high, &slot, false, false), 0.0, "T が無い");
        // 相手が12段(余裕8段)なら TSD では届かない
        let low = BattleContext { opponent_danger: Some(12), ..Default::default() };
        assert_eq!(lethal_ready_value(&w, &rules, &low, &slot, true, true), 0.0);
        // 相殺外しが役に立たない相手(テトリスの井戸がある)には付けない
        let well = Weights { dodge_min_height: 15, dodge_needs_no_well: true, ..w.clone() };
        let with_well = BattleContext { opponent_tetris_well: true, ..high };
        assert_eq!(lethal_ready_value(&well, &rules, &with_well, &slot, false, true), 0.0);
    }

    #[test]
    fn とどめは1回の消去で届く攻撃で見る() {
        // 相手は17段(余裕3段)。合計3行でも、1行・2行に分かれて届くならとどめにしない
        let w = Weights { lethal: 10.0, lethal_chunk: true, attack_sent_danger: 0.0, ..Weights::default() };
        let ctx = BattleContext { opponent_danger: Some(17), ..Default::default() };
        assert_eq!(battle_value(&w, &ctx, 3, 2, 2, 5, 0), 0.0);
        // REN で合計3行をまとめて送っても、1回の消去で届くのが2行ならとどめにしない(ぷよテト2 は REN も1回ごとに送る)
        assert_eq!(battle_value(&w, &ctx, 3, 3, 2, 5, 0), 0.0);
        assert_eq!(battle_value(&w, &ctx, 5, 5, 5, 5, 0), 10.0);
        // 相手の REN で打ち消される分を引く
        let ren = BattleContext { opponent_cancel: 3, ..ctx };
        assert_eq!(battle_value(&w, &ren, 5, 5, 5, 5, 0), 0.0);
        // 使わない時は今までどおり合計で見る
        let old = Weights { lethal_chunk: false, ..w.clone() };
        assert_eq!(battle_value(&old, &ctx, 3, 2, 2, 5, 0), 10.0);
    }

    #[test]
    fn 相殺外しは相手が高くテトリスの井戸が無い時だけ得にする() {
        // 【2026-12-13・ユーザー「相殺外しは相手の高さが15段以上になってテトリス用井戸がないときに役に立ちます」】
        let w = Weights { attack_sent_danger: 2.0, dodge_min_height: 15, dodge_needs_no_well: true, ..Weights::default() };
        // 3行を受けてから届ける(届けた3行) と、すぐ相殺する(相殺した3行) の点の差(とどめにならない行数で比べる)
        let diff = |danger: u32, well: bool| {
            let ctx = BattleContext { opponent_danger: Some(danger), opponent_tetris_well: well, ..Default::default() };
            battle_value(&w, &ctx, 3, 3, 3, 0, 0) - battle_value(&w, &ctx, 0, 0, 0, 0, 3)
        };
        assert_eq!(diff(8, false), 0.0, "相手が低ければ、受けてから撃っても得にならない");
        assert!(diff(16, false) > 0.0, "相手が15段以上で井戸が無ければ、受けてから撃つ方が得");
        assert_eq!(diff(16, true), 0.0, "相手にテトリスの井戸があれば得にならない");
        // 0 なら今までどおり(相手が低くても届けた行にだけ点が付く)
        let off = Weights { dodge_min_height: 0, ..w.clone() };
        let ctx = BattleContext { opponent_danger: Some(8), ..Default::default() };
        assert!(battle_value(&off, &ctx, 3, 3, 3, 0, 0) > battle_value(&off, &ctx, 0, 0, 0, 0, 3));
    }

    #[test]
    fn 消さずに中あけを埋めた手を減点する() {
        // 【2026-12-13・ユーザー「せっかく十分な高さのC4Wの積み込みができていたのに真ん中を埋めてテトリス消しに変更するのはどうかと思います」】
        let w = Weights { c4w_fill: -2.0, ..Weights::default() };
        let well = Board::from_rows(&["###....###", "###....###", "###....###", "###....###", "###....###", "####...###"]);
        // 一番下の中あけの行に I を縦に置く(消さない): 下からつながった中あけの行は5 → 1
        let filled = Board::from_rows(&["###....###", "###.#..###", "###.#..###", "###.#..###", "###.#..###", "####...###"]);
        assert_eq!(c4w_fill_value(&w, &well, &filled, 0), -8.0, "4行減らしたので 4 × −2");
        assert_eq!(c4w_fill_value(&w, &well, &filled, 1), 0.0, "消した手(REN)は減点しない");
        let short = Board::from_rows(&["###....###", "###....###", "####...###"]);
        let short_filled = Board::from_rows(&["###....###", "###.#..###", "####...###"]);
        assert_eq!(c4w_fill_value(&w, &short, &short_filled, 0), 0.0, "中あけが4行未満なら減点しない");
        assert_eq!(c4w_fill_value(&Weights::default(), &well, &filled, 0), 0.0, "0 なら使わない");
    }

    #[test]
    fn c4wの中のドネイトは相手がすぐ撃てる時だけ作る() {
        // 【2026-12-14・ユーザー「相手がすぐ撃てる時だけ」】
        let w = Weights { c4w_donate: 30.0, c4w_donate_early: -10.0, ..Weights::default() };
        let donate = Board::from_rows(&["###....###", "####...###", "#####..###", "####...###", "#####.####"]);
        let calm = EvalContext { t_available: 1, ..Default::default() };
        let threat = EvalContext { t_available: 1, opponent_threat: 4, ..Default::default() };
        let pending = EvalContext { t_available: 1, opponent_threat: 4, garbage: Garbage { extra_height: 3, pending: 3 }, ..Default::default() };
        let base = Weights { c4w_donate: 0.0, ..w.clone() };
        let gain = |c: &EvalContext| evaluate(&w, &rules(), &donate, false, c) - evaluate(&base, &rules(), &donate, false, c);
        assert_eq!(gain(&calm), 0.0, "相手がすぐ撃てないなら点を付けない");
        assert_eq!(gain(&threat), 30.0, "相手が4行撃てるなら付ける");
        assert_eq!(gain(&pending), 0.0, "予告が来たら付けない(残すより相殺に撃つ)");
        // 予告が無いのにドネイトの TSD を撃った手は減点し、予告がある時(相殺)は減点しない
        let tsd = ClearResult { lines: 2, spin: Spin::Full, ..Default::default() };
        assert_eq!(c4w_donate_fire_value(&w, &donate, &tsd, 0), -10.0);
        assert_eq!(c4w_donate_fire_value(&w, &donate, &tsd, 3), 0.0);
        let flat = Board::from_rows(&["###....###", "###....###", "#####.####"]);
        assert_eq!(c4w_donate_fire_value(&w, &flat, &tsd, 0), 0.0, "ドネイトでない TSD は減点しない");
    }

    #[test]
    fn c4wは組み切るまでの安全度で決める() {
        // 【2026-12-14・ユーザー「C4Wを狙う上で重要なのは高さもあるが組み切るまでの安全度で判断するようにしたい」】
        let w = Weights { c4w_safety: true, c4w_safety_margin: 2, c4w_fill: -2.0, c4w_early_fire: -1.0, ..Weights::default() };
        // 中あけ5行・高さ6: 組み切るまで3行。6 + 3 + 2 = 11 なので、予告と相手の攻撃が合わせて9行までなら安全
        let well = Board::from_rows(&["###....###", "###....###", "###....###", "###....###", "###....###", "####...###"]);
        assert!(c4w_safe(&w, &well, 4, 5));
        assert!(!c4w_safe(&w, &well, 5, 5), "予告5 + 相手の攻撃5 で天井を超える");
        let filled = Board::from_rows(&["###....###", "###.#..###", "###.#..###", "###.#..###", "###.#..###", "####...###"]);
        // 撃ち始め: 種の行(一番下)を消し、中あけの行が5 → 4
        let fired = Board::from_rows(&["###....###", "###....###", "###....###", "###....###", "####...###"]);
        assert_eq!(c4w_early_fire_value(&w, &well, &fired, 1, 0, 0, 0), -3.0, "安全なのに8行に3行足りないまま撃ち始めた");
        assert_eq!(c4w_early_fire_value(&w, &well, &fired, 1, 0, 10, 4), 0.0, "危ない時は撃ち始めてよい");
        assert_eq!(c4w_early_fire_value(&w, &well, &fired, 1, 1, 0, 0), 0.0, "続けている REN は減点しない");
        // 数える行数に上限を付けると、組み始めはゆるむが、撃ち始めの目標(8行)は変わらない
        let start = Board::from_rows(&["#........."; 9]);
        let loose = Weights { c4w_safety_rows: 3, ..w.clone() };
        assert!(!c4w_safe(&w, &start, 0, 4), "9 + 4 + 8 + 2 = 23");
        assert!(c4w_safe(&loose, &start, 0, 4), "9 + 4 + 3 + 2 = 18");
        assert!(!c4w_safe(&loose, &start, 3, 4), "予告が3行あれば 21 で危ない");
        let high = Weights { c4w_safety_limit: 28, ..loose.clone() };
        assert!(c4w_safe(&high, &start, 10, 4), "天井を28段にすると 9 + 10 + 4 + 3 + 2 = 28 まで安全");
        assert!(!c4w_safe(&high, &start, 11, 4));
        assert_eq!(c4w_early_fire_value(&loose, &well, &fired, 1, 0, 0, 0), -3.0);
        // 危ない時だけ、組んだ C4W の REN に点を付ける
        let danger = Weights { c4w_danger_fire: 3.0, ..w.clone() };
        assert_eq!(c4w_danger_fire_value(&danger, &well, &fired, 1, 0, 10, 4), 3.0, "危ないので撃ち始めを後押しする");
        assert_eq!(c4w_danger_fire_value(&danger, &well, &fired, 1, 0, 0, 0), 0.0, "安全なら付けない");
        assert_eq!(c4w_danger_fire_value(&danger, &well, &filled, 0, 0, 10, 4), 0.0, "消さずに埋めた手には付けない");
        let floor = Weights { c4w_danger_threat: 10, ..danger.clone() };
        assert_eq!(c4w_danger_fire_value(&floor, &well, &fired, 1, 0, 0, 0), 3.0, "相手の攻撃を10行とみて危ない");
        let few = Weights { c4w_danger_fire_rows: 6, ..danger.clone() };
        assert_eq!(c4w_danger_fire_value(&few, &well, &fired, 1, 0, 10, 4), 0.0, "中あけが足りなければ撃ち始めない");
        assert_eq!(c4w_danger_fire_value(&few, &well, &fired, 1, 1, 10, 4), 3.0, "続きの REN には付ける");
        // 決まった線(高さ14)の代わりに使う
        let tall: Vec<&str> = std::iter::repeat("###....###").take(9).chain(std::iter::repeat("#.########").take(6)).collect();
        let tall = Board::from_rows(&tall);
        let fixed = Weights { center_well_rows: 5.0, c4w_max_height: 14, ..Weights::default() };
        let safety = Weights { c4w_safety: true, ..fixed.clone() };
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        let ctx_threat = EvalContext { t_available: 1, opponent_threat: 6, ..Default::default() };
        let base = Weights { center_well_rows: 0.0, ..fixed.clone() };
        let gain = |w: &Weights, c: &EvalContext| evaluate(w, &rules(), &tall, false, c) - evaluate(&Weights { c4w_safety: w.c4w_safety, ..base.clone() }, &rules(), &tall, false, c);
        assert_eq!(gain(&fixed, &ctx), 0.0, "高さ15は決まった線(14)を超えるので C4W の点が無い");
        assert!(gain(&safety, &ctx) > 0.0, "組み切っていて、15段なら持ちこたえられる");
        assert_eq!(gain(&safety, &ctx_threat), 0.0, "相手がすぐ6行撃てるなら持ちこたえられない");
    }

    #[test]
    fn t字のくぼみを埋めた手を減点する() {
        let w = Weights { t_notch_fill: -3.0, ..Weights::default() };
        let notch = Board::from_rows(&["###...####", "####.#####", "####.#####"]);
        let roofed = Board::from_rows(&["####......", "###...####", "####.#####", "####.#####"]);
        let filled = Board::from_rows(&["##........", "####..####", "####.#####", "####.#####"]);
        assert_eq!(t_notch_fill_value(&w, &notch, &filled, 0), -3.0, "S などで埋めた");
        assert_eq!(t_notch_fill_value(&w, &notch, &roofed, 0), 0.0, "屋根をかけただけ");
        assert_eq!(t_notch_fill_value(&w, &notch, &Board::default(), 2), 0.0, "TSD などで消した手には付けない");
        assert_eq!(t_notch_fill_value(&w, &filled, &filled, 0), 0.0, "もともとくぼみが無い");
        assert_eq!(t_notch_fill_value(&Weights::default(), &notch, &filled, 0), 0.0, "既定では効かない");
    }

    #[test]
    fn t字のくぼみを弱い消去で壊した手を減点する() {
        // 【2026-12-20・ユーザー「TSTを打ったあと少ないRENをつなげるためにTSDドネイトを切り崩すのはやめてください」】
        // 実機 debug_log_20261220_080409 の2局目 21手目: TSD の溝に、T を縦に入れて1列だけ消した
        let w = Weights { t_notch_clear: -6.0, ..Weights::default() };
        let slot = Board::from_rows(&["##........", "###..#####", "###...####", "####.#####", "#######.##"]);
        let broken = Board::from_rows(&["##........", "###.######", "#####.####", "#######.##"]);
        let east = PieceLocation { piece: Piece::T, rotation: Rotation::East, x: 4, y: 2 };
        let one = ClearResult { lines: 1, ..Default::default() };
        assert_eq!(t_notch_clear_value(&w, &slot, &broken, &east, &one, 0), -6.0, "1列消しで溝が無くなった");
        assert_eq!(t_notch_clear_value(&w, &slot, &broken, &east, &one, 3), 0.0, "相殺が要る時は付けない");
        let tsd = ClearResult { lines: 2, spin: Spin::Full, ..Default::default() };
        assert_eq!(t_notch_clear_value(&w, &slot, &Board::default(), &east, &tsd, 0), 0.0, "TSD で使った");
        assert_eq!(t_notch_clear_value(&w, &slot, &slot, &east, &one, 0), 0.0, "ほかの行を消しただけで溝は残っている");
        // 同じ局 340手目: 横に余分な空きがある T字の形に T を入れて、1列だけ消した
        let wide = Board::from_rows(&["..#.......", "###...#.##", "####.#####"]);
        let after = Board::from_rows(&["..#.......", "#######.##"]);
        let south = PieceLocation { piece: Piece::T, rotation: Rotation::South, x: 4, y: 1 };
        assert_eq!(t_notch_clear_value(&w, &wide, &after, &south, &one, 0), -6.0, "T を1列消しに使った");
        assert_eq!(t_notch_clear_value(&Weights::default(), &slot, &broken, &east, &one, 0), 0.0, "既定では効かない");
    }

    #[test]
    fn 高くない時にiで3列だけ消した手を減点する() {
        let w = Weights { triple_clear: -8.0, triple_clear_height: 12, ..Weights::default() };
        let clear = |lines, spin| ClearResult { lines, spin, ..Default::default() };
        assert_eq!(triple_clear_value(&w, &clear(3, Spin::None), Piece::I, 9, 0), -8.0);
        assert_eq!(triple_clear_value(&w, &clear(3, Spin::None), Piece::I, 9, 3), -8.0, "相殺でも付ける");
        assert_eq!(triple_clear_value(&w, &clear(3, Spin::None), Piece::I, 9, 4), 0.0, "高い時は付けない");
        assert_eq!(triple_clear_value(&w, &clear(3, Spin::None), Piece::I, 7, 0), -8.0);
        assert_eq!(triple_clear_value(&w, &clear(3, Spin::None), Piece::J, 9, 0), 0.0, "I 以外");
        assert_eq!(triple_clear_value(&w, &clear(4, Spin::None), Piece::I, 7, 0), 0.0, "テトリス");
        assert_eq!(triple_clear_value(&w, &clear(2, Spin::None), Piece::I, 9, 0), 0.0);
        assert_eq!(triple_clear_value(&Weights::default(), &clear(3, Spin::None), Piece::I, 7, 0), 0.0, "既定では効かない");
    }

    #[test]
    fn あと少しでtsdになる溝を埋めた手を減点する() {
        let w = Weights { t_near_fill: -12.0, ..Weights::default() };
        // 実機 debug_log_20261220_083225 の2局目 235手目: TST の後、左端の1マスを埋めれば TSD になる溝を S でふさいだ
        let before = Board::from_rows(&["...####.##", "....######", "##.#######", "####.#####"]);
        let s = Board::from_rows(&[".######.##", "##..######", "##.#######", "####.#####"]);
        let i = Board::from_rows(&["#.........", "#.........", "#..####.##", "#...######", "##.#######", "####.#####"]);
        let none = ClearResult::default();
        assert_eq!(shape::near_notches(&before), 1);
        assert_eq!(t_near_fill_value(&w, 1, &s, Piece::S, &none, 0), -12.0, "S でふさいだ");
        assert_eq!(t_near_fill_value(&w, 1, &i, Piece::I, &none, 0), 0.0, "I で左端を埋めれば溝が残る");
        let tsd = ClearResult { lines: 2, spin: Spin::Full, ..Default::default() };
        assert_eq!(t_near_fill_value(&w, 1, &Board::default(), Piece::T, &tsd, 0), 0.0, "TSD で使った");
        let two = ClearResult { lines: 2, ..Default::default() };
        assert_eq!(t_near_fill_value(&w, 1, &Board::default(), Piece::T, &two, 3), -12.0, "T を2列消しに使った(予告があっても)");
        assert_eq!(t_near_fill_value(&w, 1, &Board::default(), Piece::L, &two, 3), 0.0, "相殺のための消去");
        assert_eq!(t_near_fill_value(&Weights::default(), 1, &s, Piece::S, &none, 0), 0.0, "既定では効かない");
    }

    #[test]
    fn その後の攻撃につながる形に点を付ける() {
        let added = |w: &Weights, rows: &[&str]| {
            let at = |w: &Weights| evaluate(w, &rules(), &Board::from_rows(rows), false, &EvalContext::default());
            at(w) - at(&Weights::default())
        };
        let near = Weights { t_near: 2.0, ..Weights::default() };
        assert!((added(&near, &["...####.##", "....######", "##.#######", "####.#####"]) - 2.0).abs() < 1e-3, "左端の1マスを埋めれば TSD になる溝");
        assert!(added(&near, &["##########", "....######", "##.#######", "####.#####"]).abs() < 1e-3, "上がふさがった溝");
        let well = Weights { well_ready: 3.0, ..Weights::default() };
        assert!((added(&well, &["#########."; 4]) - 3.0).abs() < 1e-3, "I が来ればテトリス");
        assert!(added(&well, &["#########."; 3]).abs() < 1e-3, "3段ではまだ付かない");
        let ready = Weights { ready_rows: -1.0, ..Weights::default() };
        assert!((added(&ready, &["###.######", "########..", "#########."]) + 1.0).abs() < 1e-3, "一番下から続く、空き1つの行はおじゃまとみなす");
        // 列ごとに床から上へ見て、埋まり↔空きの変わり目を数える: 穴のある列は3回、ほかの列は1回ずつ
        let column = Weights { col_transitions: -1.0, ..Weights::default() };
        assert!((added(&column, &["##########", "#.########", "##########"]) + 12.0).abs() < 1e-3);
        assert!((added(&column, &["##########", "#.########", "#.########", "##########"]) + 12.0).abs() < 1e-3, "続いた穴は1つに数える");
    }

    #[test]
    fn 長いrenと中あけの発火には低い時の消去の減点を付けない() {
        let w = Weights { low_clear: -4.0, low_clear_height: 8, low_clear_keep: 5, ..Weights::default() };
        let flat = Board::from_rows(&["########.#", "#####.####"]);
        let well = Board::from_rows(&["###....###", "###....###", "###....###", "###...####"]);
        assert!(!low_clear_exempt(&w, 2, &flat), "短い REN の途中");
        assert!(low_clear_exempt(&w, 5, &flat), "長く続いた REN");
        assert!(low_clear_exempt(&w, 0, &well), "中あけの発火");
        assert!(!low_clear_exempt(&Weights::default(), 9, &well), "既定では今までどおり");
    }

    #[test]
    fn 低い時は整地の点を弱める() {
        let w = Weights { holes: -2.0, cell_coveredness: -1.0, row_transitions: -1.0, low_tidy: 0.5, low_tidy_height: 6, ..Weights::default() };
        let rough = Board::from_rows(&["#.#.#.#...", "##.####.##"]);
        let at = |low| evaluate(&w, &rules(), &rough, false, &EvalContext { low, ..Default::default() });
        assert!(at(true) > at(false), "低い時は穴や段差の減点が軽い");
        let off = Weights { low_tidy: 0.0, ..w.clone() };
        let plain = evaluate(&off, &rules(), &rough, false, &EvalContext { low: true, ..Default::default() });
        assert_eq!(plain, at(false), "0 なら使わない");
    }

    #[test]
    fn 相殺した行にも自分の危なさの点を付ける() {
        // 【2026-11-15】自分は7段(盤面5段 + 予告2行)。2行を相殺すると 2.0 × 2行 × 7/20 = 1.4
        let w = Weights { attack_sent_danger: 2.0, lethal: 0.0, cancel_danger: true, ..Weights::default() };
        let ctx = BattleContext { opponent_danger: Some(4), own_danger: 7, ..Default::default() };
        assert!((battle_value(&w, &ctx, 0, 0, 0, 7, 2) - 1.4).abs() < 1e-5);
        // 相手(4段)が自分より低ければ、2行届けるより2行相殺する方が点が高い
        assert!(battle_value(&w, &ctx, 2, 2, 2, 7, 2) > battle_value(&w, &ctx, 4, 4, 4, 7, 0));
        // 相手が17段なら、受けてから4行届ける方が点が高い
        let high = BattleContext { opponent_danger: Some(17), ..ctx };
        assert!(battle_value(&w, &high, 4, 4, 4, 7, 0) > battle_value(&w, &high, 2, 2, 2, 7, 2));
        // 相手の情報が無ければ付けない(届く攻撃の点と同じ)
        let none = BattleContext { own_danger: 7, ..Default::default() };
        assert_eq!(battle_value(&w, &none, 0, 0, 0, 7, 2), 0.0);
    }

    #[test]
    fn 受けるおじゃまの高さには正の高さの点を付けない() {
        let rules = Rules::ppt2();
        let board = Board::from_rows(&["#########."; 3]);
        let garbage = EvalContext { garbage: Garbage { extra_height: 2, pending: 0 }, ..Default::default() };
        let w = Weights { height: 0.3, ..Weights::default() };
        let fixed = Weights { garbage_height_no_bonus: true, ..w.clone() };
        let gain = |w: &Weights| evaluate(w, &rules, &board, false, &garbage) - evaluate(w, &rules, &board, false, &EvalContext::default());
        assert!((gain(&w) - 0.6).abs() < 1e-5, "今までは2行受けると +0.6");
        assert_eq!(gain(&fixed), 0.0);
        // 高さの点が負なら、今までどおり受ける分も減点する
        let neg = Weights { height: -0.3, garbage_height_no_bonus: true, ..Weights::default() };
        assert!((gain(&neg) + 0.6).abs() < 1e-5);
    }

    #[test]
    fn 迎え撃ちは打ち消した行と届いた行に点を付ける() {
        // 【2026-11-14・ユーザー「火力をため込んで相殺して迎え撃つ」】
        let w = Weights { counter_cancel: 2.0, counter_sent: -0.5, ..Weights::default() };
        let counter = BattleContext { strategy: Strategy::Counter, ..Default::default() };
        assert_eq!(battle_value(&w, &counter, 4, 4, 4, 5, 3), 2.0 * 3.0 - 0.5 * 4.0);
        // ほかの作戦では使わない
        let normal = BattleContext::default();
        assert_eq!(battle_value(&w, &normal, 4, 4, 4, 5, 3), 0.0);
        // 迎え撃ちの重み一式([counter] の表)を読める
        let text = "c4w_response = 0
[counter]
counter_cancel = 1.5
tsd_stock = 1.0
";
        let parsed: Weights = toml::from_str(text).unwrap();
        let table = parsed.counter.expect("[counter] の表");
        assert_eq!((table.counter_cancel, table.tsd_stock), (1.5, 1.0));
    }

    #[test]
    fn 迎え撃ちでは中あけを組まない() {
        let rules = Rules::ppt2();
        let well = Board::from_rows(&["###....###"; 6]);
        let w = Weights { center_well_rows: 5.0, ..Weights::default() };
        let eval = |strategy| evaluate(&w, &rules, &well, false, &EvalContext { strategy, ..Default::default() });
        assert!(eval(Strategy::Normal) > eval(Strategy::Counter), "通常は中あけに加点する");
        assert_eq!(eval(Strategy::Counter), eval(Strategy::Rush), "迎え撃ちは早撃ちと同じく中あけを見ない");
    }

    #[test]
    fn 高い時は中あけを組まない() {
        // 【2026-11-14・ユーザー「C4Wを積み込む際、高いところで出っ張りを作ったせいで負けになっている」「高い時はC4Wを組まない」】
        let rules = Rules::ppt2();
        let w = Weights { center_well_rows: 5.0, ren_potential: 1.0, c4w_max_height: 14, ..Weights::default() };
        let plain = |rows: usize| Board::from_rows(&vec!["###...####"; rows]);
        let well = |rows: usize| Board::from_rows(&vec!["###....###"; rows]);
        let gain = |rows: usize, extra: u32| {
            let ctx = EvalContext { garbage: Garbage { extra_height: extra, pending: extra }, ..Default::default() };
            evaluate(&w, &rules, &well(rows), false, &ctx) - evaluate(&w, &rules, &plain(rows), false, &ctx)
        };
        assert!(gain(10, 0) > 0.0, "14段までは中あけに加点する");
        assert!(gain(14, 0) > 0.0, "ちょうど14段も加点する");
        assert_eq!(gain(15, 0), 0.0, "15段を超えたら加点しない");
        assert_eq!(gain(10, 5), 0.0, "予告・せり上がりを足して14段を超えたら加点しない");
        // おじゃまが8段以上せり上がっていても組まない
        let wg = Weights { center_well_rows: 5.0, c4w_max_garbage: 8, ..Weights::default() };
        let mut with_garbage = vec!["###....###"; 4];
        with_garbage.extend(vec!["####.#####"; 8]);
        let mut plain_garbage = vec!["###...####"; 4];
        plain_garbage.extend(vec!["####.#####"; 8]);
        let ctx0 = EvalContext::default();
        assert_eq!(
            evaluate(&wg, &rules, &Board::from_rows(&with_garbage), false, &ctx0),
            evaluate(&wg, &rules, &Board::from_rows(&plain_garbage), false, &ctx0),
            "せり上がり8段で中あけに加点しない"
        );
        with_garbage.truncate(4 + 7);
        plain_garbage.truncate(4 + 7);
        assert!(
            evaluate(&wg, &rules, &Board::from_rows(&with_garbage), false, &ctx0)
                > evaluate(&wg, &rules, &Board::from_rows(&plain_garbage), false, &ctx0),
            "7段なら加点する"
        );
        // 【2026-11-23】c4w_garbage_dig_free なら、中あけの下で掘って REN にできる行(穴が中央4列)は数えない
        let dig = Weights { c4w_garbage_dig_free: true, ..wg.clone() };
        let mut deep_well = vec!["###....###"; 4];
        deep_well.extend(vec!["####.#####"; 8]);
        let mut deep_plain = vec!["###...####"; 4];
        deep_plain.extend(vec!["####.#####"; 8]);
        assert!(
            evaluate(&dig, &rules, &Board::from_rows(&deep_well), false, &ctx0)
                > evaluate(&dig, &rules, &Board::from_rows(&deep_plain), false, &ctx0),
            "掘れるおじゃまの8段は数えないので加点する"
        );
        // 壁の列に穴があるおじゃまは数える
        let mut walled_well = vec!["###....###"; 4];
        walled_well.extend(vec!["#.########"; 8]);
        let mut walled_plain = vec!["###...####"; 4];
        walled_plain.extend(vec!["#.########"; 8]);
        assert_eq!(
            evaluate(&dig, &rules, &Board::from_rows(&walled_well), false, &ctx0),
            evaluate(&dig, &rules, &Board::from_rows(&walled_plain), false, &ctx0),
            "壁の列に穴があるおじゃま8段は数える"
        );
        // 0 なら今までどおり制限しない
        let free = Weights { c4w_max_height: 0, ..w.clone() };
        let ctx = EvalContext::default();
        assert!(evaluate(&free, &rules, &well(18), false, &ctx) > evaluate(&free, &rules, &plain(18), false, &ctx));
    }

    #[test]
    fn 早撃ちのとどめは相手の相殺を引く() {
        let rules = Rules::ppt2();
        assert_eq!(opponent_cancel(&rules, 0), 0);
        // ゲージ6 = 0+0+1+1+2+2 → 次は6REN目で3行
        assert_eq!(opponent_cancel(&rules, 6), 3);
        assert_eq!(opponent_cancel(&rules, 40), 5);
        let w = Weights { rush_lethal: 10.0, ..Weights::default() };
        // 相手は出現位置17段(余裕3段)で、次の1手で3行打ち消す
        let ctx = BattleContext {
            opponent_spawn_danger: Some(17),
            opponent_cancel: 3,
            strategy: Strategy::Rush,
            ..Default::default()
        };
        assert_eq!(battle_value(&w, &ctx, 6, 6, 6, 0, 0), 10.0, "6行まとめてなら届く");
        assert_eq!(battle_value(&w, &ctx, 6, 4, 4, 0, 0), 0.0, "4行ずつでは打ち消される");
    }

    #[test]
    fn c_spinの加点() {
        let w = Weights { tst_slot: 2.0, c_spin: 3.0, ..Weights::default() };
        let ctx = EvalContext::default();
        let gain = |b: &Board| evaluate(&w, &rules(), b, false, &ctx) - evaluate(&Weights::default(), &rules(), b, false, &ctx);
        // C-spin の形(shape.rs のテストと同じ盤面): TST の溝 +2 と C-spin +3
        let c_spin = Board::from_rows(&[
            "##........", "##..#..#..", "####...###", "####.#####", "####..####", "####.#####", "#####.####",
        ]);
        assert!((gain(&c_spin) - 5.0).abs() < 1e-4, "{}", gain(&c_spin));
        // TST の溝だけ(TST の後に TSD が続かない)なら +2
        let tst_only = Board::from_rows(&["####.#####", "####..####", "####.#####"]);
        assert!((gain(&tst_only) - 2.0).abs() < 1e-4, "{}", gain(&tst_only));
    }

    #[test]
    fn slot_reliefなら回して入れられる溝の穴を減点しない() {
        let base = Weights::default();
        let relief = Weights { slot_relief: true, ..Weights::default() };
        let ctx = EvalContext::default();
        let gain = |b: &Board| evaluate(&relief, &rules(), b, false, &ctx) - evaluate(&base, &rules(), b, false, &ctx);
        // C-spin の形: TST の溝は回して入れられるので、出っ張りの穴の減点が無くなる
        let c_spin = Board::from_rows(&[
            "##........", "##..#..#..", "####...###", "####.#####", "####..####", "####.#####", "#####.####",
        ]);
        assert!(gain(&c_spin) > 0.0, "{}", gain(&c_spin));
        // T が届かない溝(屋根の上を覆った形)は、そのまま減点する
        let lid = Board::from_rows(&["##########", "..........", "####.#####", "####..####", "####.#####"]);
        assert_eq!(gain(&lid), 0.0);
    }

    #[test]
    fn 新しい作戦の重みは既定では効かない() {
        // 中あけ・空中TSD・パフェの見込み・種3・貯めた REN の火力がそろった盤面でも、既定の重みでは点が変わらない
        let w = Weights::default();
        let board = Board::from_rows(&["##........", "###....###", "###....###", "###.######"]);
        let base = Weights {
            center_well_rows: 0.0,
            center_well_side_diff: 0.0,
            air_tsd_slot: 0.0,
            center_well_seed: 0.0,
            ren_potential: 0.0,
            tsd_slot_any: 0.0,
            pc_chance: 0.0,
            ..Weights::default()
        };
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        assert_eq!(evaluate(&w, &rules(), &board, false, &ctx), evaluate(&base, &rules(), &board, false, &ctx));
    }

    #[test]
    fn 中あけの評価() {
        let w = Weights { center_well_rows: 1.0, center_well_side_diff: -0.5, ..Weights::default() };
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        let gain = |rows: &[&str]| {
            let b = Board::from_rows(rows);
            evaluate(&w, &rules(), &b, false, &ctx) - evaluate(&Weights::default(), &rules(), &b, false, &ctx)
        };
        assert!((gain(&["###....###", "###....###"]) - 2.0).abs() < 1e-4, "中あけ2行で +2");
        // 左右の差は中あけの行があるときだけ数える
        assert!((gain(&["###.......", "###....###", "###....###"]) - 1.5).abs() < 1e-4, "左右の差1段で −0.5");
        assert_eq!(gain(&["###.......", "#########."]), 0.0, "中あけが無ければ左右の差も数えない");
    }

    #[test]
    fn c4wを使わないモードでは中あけを評価しない() {
        // 【2026-11-13・ユーザー「C4Wを禁止するモードを設けたい」】
        let w = Weights { center_well_rows: 1.0, center_well_seed: 4.0, ..Weights::default() };
        let ban = EvalContext { t_available: 1, no_c4w: true, ..Default::default() };
        let b = Board::from_rows(&["###....###", "###.######"]);
        assert_eq!(evaluate(&w, &rules(), &b, false, &ban), evaluate(&Weights::default(), &rules(), &b, false, &ban));
        let normal = EvalContext { t_available: 1, ..Default::default() };
        assert!(evaluate(&w, &rules(), &b, false, &normal) > evaluate(&Weights::default(), &rules(), &b, false, &normal));
    }

    #[test]
    fn 種3の加点() {
        let w = Weights { center_well_seed: 4.0, ..Weights::default() };
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        let gain = |rows: &[&str]| {
            let b = Board::from_rows(rows);
            evaluate(&w, &rules(), &b, false, &ctx) - evaluate(&Weights::default(), &rules(), &b, false, &ctx)
        };
        assert!((gain(&["###....###", "###.######"]) - 4.0).abs() < 1e-4, "種3(1行)");
        assert!((gain(&["###....###", "###.#..###", "#####..###"]) - 4.0).abs() < 1e-4, "種3(2行にまたがる)");
        assert!((gain(&["...###...."]) - 4.0).abs() < 1e-4, "左右が埋まる前の種3(対局の始め)");
        assert!(gain(&["###....###", "###....###"]).abs() < 1e-4, "種0");
        assert!(gain(&["###....###", "###..#.###", "###.######"]).abs() < 1e-4, "種4");
    }

    #[test]
    fn 貯めたrenの火力() {
        let rules = rules();
        // 種3 + 中あけ5行 = 6行の REN。REN 表 [0,0,1,1,2,2,...] で 0+0+1+1+2+2 = 6
        let mut rows = vec!["###....###"; 5];
        rows.push("###.######");
        let board = Board::from_rows(&rows);
        assert_eq!(ren_potential(&rules, &board, 0), 6);
        // 2回続けて消した後(REN 中)なら、続きの REN で 1+1+2+2+3+3 = 12
        assert_eq!(ren_potential(&rules, &board, 2), 12);
        assert_eq!(ren_potential(&rules, &Board::from_rows(&["#########."; 4]), 0), 0, "テトリスの井戸は数えない");
        // 評価では1行あたり ren_potential の点
        let w = Weights { ren_potential: 0.5, ..Weights::default() };
        let ctx = EvalContext { t_available: 1, ..Default::default() };
        let gain = evaluate(&w, &rules, &board, false, &ctx) - evaluate(&Weights::default(), &rules, &board, false, &ctx);
        assert!((gain - 3.0).abs() < 1e-4, "{gain}");
        // 中あけを高く積むほど1行あたりの火力が増える(REN 表が伸びる)
        let mut tall = vec!["###....###"; 11];
        tall.push("###.######");
        assert_eq!(ren_potential(&rules, &Board::from_rows(&tall), 0), 6 + 3 + 3 + 4 + 4 + 4 + 4);
    }

    #[test]
    fn パフェの見込みの加点() {
        let w = Weights { pc_chance: 3.0, ..Weights::default() };
        let even = Board::from_rows(&["########.."]);
        let odd = Board::from_rows(&["#########."]);
        let ctx = EvalContext::default();
        let gain = |b: &Board| evaluate(&w, &rules(), b, false, &ctx) - evaluate(&Weights::default(), &rules(), b, false, &ctx);
        assert!((gain(&even) - 3.0).abs() < 1e-4);
        assert_eq!(gain(&odd), 0.0, "奇数は考えない");
    }

    #[test]
    fn 低い盤面のソフトドロップほど減点が大きい() {
        use tetrisai_core::{Placement, Rotation};
        let w = Weights { soft_drop_rows: -0.1, ..Weights::default() };
        let rules = Rules::ppt2();
        let mv = |y: i8| Move {
            placement: Placement { location: PieceLocation::new(Piece::T, Rotation::South, 4, y), spin: Spin::Full },
            mid_air_stops: 0,
            soft_drop_sections: 1,
            inputs: 2,
        };
        let result = ClearResult { lines: 2, spin: Spin::Full, ..Default::default() };
        let low = reward(&w, &rules, &mv(1), &result);
        let high = reward(&w, &rules, &mv(11), &result);
        assert!((high - low - 1.0).abs() < 1e-4, "10段の差で 0.1 × 10 = 1.0 の差: {low} {high}");
    }

    #[test]
    fn キーの数だけ点を付ける() {
        // 【2026-11-08・ユーザー「移動速度を早くする学習」】左右移動・回転のキー1回ごとに input_keys
        use tetrisai_core::{Placement, Rotation};
        let w = Weights { input_keys: -0.2, ..Weights::default() };
        let rules = Rules::ppt2();
        let mv = |inputs: u8| Move {
            placement: Placement { location: PieceLocation::new(Piece::L, Rotation::North, 4, 5), spin: Spin::None },
            mid_air_stops: 0,
            soft_drop_sections: 0,
            inputs,
        };
        let result = ClearResult::default();
        let few = reward(&w, &rules, &mv(1), &result);
        let many = reward(&w, &rules, &mv(5), &result);
        assert!((few - many - 0.8).abs() < 1e-4, "4キーの差で 0.2 × 4 = 0.8: {few} {many}");
    }

    #[test]
    fn tスピン以外のソフトドロップだけ減点する() {
        // 【2026-11-03・ユーザー】「Tスピン以外のソフトドロップを控えられませんか」
        use tetrisai_core::{Placement, Rotation};
        let w = Weights { soft_drop_non_spin: -3.0, ..Weights::default() };
        let rules = Rules::ppt2();
        let mv = |piece: Piece, spin: Spin, sections: u8| Move {
            placement: Placement { location: PieceLocation::new(piece, Rotation::North, 4, 5), spin },
            mid_air_stops: 0,
            soft_drop_sections: sections,
            inputs: 2,
        };
        let gain = |m: &Move, result: &ClearResult| reward(&w, &rules, m, result) - reward(&Weights::default(), &rules, m, result);
        let tsd = ClearResult { lines: 2, spin: Spin::Full, ..Default::default() };
        assert_eq!(gain(&mv(Piece::T, Spin::Full, 1), &tsd), 0.0, "Tスピンのソフトドロップは減点しない");
        let none = ClearResult::default();
        assert!((gain(&mv(Piece::S, Spin::None, 1), &none) + 3.0).abs() < 1e-4, "S の差し込み");
        assert!((gain(&mv(Piece::T, Spin::None, 2), &none) + 6.0).abs() < 1e-4, "回さずに滑り込ませる T(2区間)");
        assert!((gain(&mv(Piece::T, Spin::Mini, 1), &ClearResult { lines: 1, spin: Spin::Mini, ..Default::default() }) + 3.0).abs() < 1e-4, "Tスピンミニも減点する");
        assert_eq!(gain(&mv(Piece::O, Spin::None, 0), &none), 0.0, "ハードドロップだけの手");
    }

    #[test]
    fn cc2の設定jsonの重みを読める() {
        // TBA の config/cold_clear_beginner.json と同じ形(独自の項目は既定値になる)
        let json = r#"{"holes": -2.0, "tslot": [0.0, 1.0, 2.0, 3.0], "mini_spin_clears": [0.0, 0.0, 0.0]}"#;
        let w: Weights = serde_json::from_str(json).unwrap();
        assert_eq!(w.holes, -2.0);
        assert_eq!(w.tslot, [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(w.soft_drop_section, Weights::default().soft_drop_section);
    }

    #[test]
    fn 知らない項目はエラーにする() {
        // 古い実行ファイルに新しい項目入りの重みを渡したとき・書き間違えたときに、黙って無視しない
        let err = toml::from_str::<Weights>("holes = -1.0\ncenter_wel_rows = 3.0\n").unwrap_err().to_string();
        assert!(err.contains("center_wel_rows"), "{err}");
        assert!(serde_json::from_str::<Weights>(r#"{"holes": -1.0, "jeopardy": 1.0}"#).is_err());
    }

    #[test]
    fn ren_cut_only_when_well_remains() {
        // REN が続いていて、消さず、中あけが2行以上残る時だけ減点する
        let w = Weights { ren_cut: -20.0, ..Weights::default() };
        let well = Board::from_rows(&["###....###", "###....###", "###.######"]);
        assert_eq!(ren_cut_value(&w, 2, 0, &well, &well, false), -20.0);
        assert_eq!(ren_cut_value(&w, 0, 0, &well, &well, false), 0.0, "REN が無ければ切っていない");
        assert_eq!(ren_cut_value(&w, 2, 1, &well, &well, false), 0.0, "消した手は切っていない");
        assert_eq!(ren_cut_value(&w, 2, 0, &well, &Board::from_rows(&["###.######"]), false), 0.0, "中あけが残っていなければ自然な終わり");
    }

    #[test]
    fn tsd_fire_prefers_after_being_attacked() {
        let w = Weights { tsd_low_fire: -6.0, tsd_counter: 3.0, tsd_hold_height: 8, ..Weights::default() };
        let tsd = ClearResult { spin: Spin::Full, lines: 2, ..Default::default() };
        assert_eq!(tsd_fire_value(&w, &tsd, 5, 0), -6.0, "低くて予告が無ければ、ためる");
        assert_eq!(tsd_fire_value(&w, &tsd, 12, 0), 0.0, "高ければ減点しない");
        assert_eq!(tsd_fire_value(&w, &tsd, 5, 4), 3.0, "予告があればカウンター");
        let tss = ClearResult { spin: Spin::Full, lines: 1, ..Default::default() };
        assert_eq!(tsd_fire_value(&w, &tss, 5, 0), 0.0);
    }

    #[test]
    fn 迎え撃ちは予告が少ない時にtsdを撃たずにためる() {
        // 【2026-11-14・ユーザー「TSDは4段分なので相手のRENが1段攻撃の場合は操作せずに受け入れて攻撃力が上がってから相殺する構想です」】
        let w = Weights { counter_fire_min: 3, counter_fire_early: -6.0, ..Weights::default() };
        let tsd = ClearResult { spin: Spin::Full, lines: 2, ..Default::default() };
        let tetris = ClearResult { lines: 4, ..Default::default() };
        let single = ClearResult { lines: 1, ..Default::default() };
        assert_eq!(counter_fire_value(&w, &tsd, 1), -6.0, "予告1行に TSD は撃たない");
        assert_eq!(counter_fire_value(&w, &tsd, 0), -6.0, "予告が無い時もためる");
        assert_eq!(counter_fire_value(&w, &tsd, 3), 0.0, "予告3行なら撃って相殺");
        assert_eq!(counter_fire_value(&w, &tetris, 2), -6.0, "テトリスも同じ");
        assert_eq!(counter_fire_value(&w, &single, 1), 0.0, "小さな消去は関係ない");
        let tss = ClearResult { spin: Spin::Full, lines: 1, ..Default::default() };
        assert_eq!(counter_fire_value(&w, &tss, 1), -6.0, "Tスピンシングルでも T を使わずにためる");
        assert_eq!(counter_fire_value(&w, &tss, 4), 0.0);
        assert_eq!(counter_fire_value(&Weights::default(), &tsd, 1), 0.0, "0 なら使わない");
    }

    #[test]
    fn 低い時の小さな消去を減点する() {
        // 【2026-11-14・ユーザー「たいして火力が出るわけでもないのに掘りRENをしたがる癖があります。盤面が低い時は発火よりも
        // 火力を用意することを優先したい」】
        let w = Weights { low_clear: -2.0, low_clear_height: 8, ..Weights::default() };
        let clear = |lines, spin| ClearResult { lines, spin, ..Default::default() };
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 6, 0), -2.0, "低い時の単発");
        assert_eq!(low_clear_value(&w, &clear(2, Spin::None), 8, 0), -2.0, "8段までは低い");
        assert_eq!(low_clear_value(&w, &clear(3, Spin::Mini), 4, 0), -2.0, "ミニも小さな消去");
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 9, 0), 0.0, "高ければ減点しない");
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 6, 3), 0.0, "予告がある(相殺が要る)時は減点しない");
        assert_eq!(low_clear_value(&w, &clear(4, Spin::None), 6, 0), 0.0, "テトリスは減点しない");
        assert_eq!(low_clear_value(&w, &clear(2, Spin::Full), 6, 0), 0.0, "TSD は減点しない");
        let pc = ClearResult { lines: 2, perfect_clear: true, ..Default::default() };
        assert_eq!(low_clear_value(&w, &pc, 2, 0), 0.0, "パフェは減点しない");
        assert_eq!(low_clear_value(&Weights::default(), &clear(1, Spin::None), 2, 0), 0.0, "0 なら使わない");
        // とても低い時の単発には、さらに減点(パフェの後に単発を挟まない。2026-11-14)
        let w = Weights { low_clear: -2.0, low_clear_height: 8, low_single: -5.0, low_single_height: 4, ..Weights::default() };
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 3, 0), -7.0, "とても低い時の単発");
        assert_eq!(low_clear_value(&w, &clear(2, Spin::None), 3, 0), -2.0, "2列消しには足さない");
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 6, 0), -2.0, "5段以上なら足さない");
        assert_eq!(low_clear_value(&w, &clear(1, Spin::None), 3, 2), 0.0, "予告があれば減点しない");
    }

    #[test]
    fn tsd_chain_counts_stacked_slots() {
        assert_eq!(tsd_chain(&Board::default()), 0);
        // 左に屋根がある TSD の溝1つ(CC2 の形)
        let one = Board::from_rows(&["##........", "#...######", "##.#######"]);
        assert_eq!(tsd_chain(&one), 1);
    }

    #[test]
    fn 置いてある重みのファイルはすべて読める() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights");
        let mut count = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            // styles.toml は打ち方の名前 → 重みのファイルの表で、重みではない(2026-11-14)
            if path.extension().is_some_and(|e| e == "toml") && !path.ends_with("styles.toml") {
                let text = std::fs::read_to_string(&path).unwrap();
                toml::from_str::<Weights>(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                count += 1;
            }
        }
        assert!(count > 0);
    }

    #[test]
    fn パフェを狙える相手の時だけ高さを減点する() {
        let w = Weights { pc_guard: -4.0, pc_guard_height: 7, ..Weights::default() };
        let safe = BattleContext { opponent_danger: Some(4), ..Default::default() };
        let pc = BattleContext { opponent_danger: Some(4), opponent_pc: true, ..Default::default() };
        let v = |ctx: &BattleContext, top| battle_value(&w, ctx, 0, 0, 0, top, 0);
        assert_eq!(v(&pc, 10) - v(&safe, 10), -12.0);
        assert_eq!(v(&pc, 7), v(&safe, 7), "保つ高さまでは減点しない");
    }

    #[test]
    fn 中盤のtstのtは発火だけに使う() {
        let w = Weights { tst_t_only: -4.0, ..Weights::default() };
        let rules = rules();
        // 出っ張りが右の TST の溝
        let slot = Board::from_rows(&["####.#####", "####..####", "####.#####"]);
        assert_eq!(shape::tst_slots(&slot).len(), 1);
        let plain = Board::from_rows(&["####.#####", "####...###", "####.#####"]);
        assert!(shape::tst_slots(&plain).is_empty());
        let none = ClearResult::default();
        let tst = ClearResult { lines: 3, spin: Spin::Full, ..Default::default() };
        let v = |b: &Board, a: &Board, p, r: &ClearResult, spent, left| tst_t_value(&w, &rules, b, a, p, r, spent, left);
        assert_eq!(v(&slot, &slot, Piece::T, &none, false, true), -4.0, "溝がある時に T を別の所へ置く");
        assert_eq!(v(&slot, &Board::new(), Piece::T, &tst, true, false), 0.0, "発火は減点しない");
        assert_eq!(v(&slot, &slot, Piece::L, &none, true, false), 0.0, "T 以外を置くのは自由");
        assert_eq!(v(&plain, &slot, Piece::T, &none, false, true), -4.0, "T で溝を作る");
        assert_eq!(v(&plain, &slot, Piece::L, &none, false, true), 0.0, "T を残して溝を作る");
        assert_eq!(v(&plain, &slot, Piece::L, &none, true, true), -4.0, "それまでに T を使って溝を作る");
        assert_eq!(v(&plain, &slot, Piece::L, &none, false, false), -4.0, "発火用の T が見えていないのに溝を作る");
        assert_eq!(v(&plain, &plain, Piece::T, &none, false, true), 0.0, "溝と関係の無い T は減点しない");
    }
}
