//! ユーザーが TBA のシミュレーターで作った局面(input/ の画像)での探索のテスト。

use tetrisai_core::{Board, Piece, PlayerState, Rules, Spin};
use tetrisai_engine::{search, Opening, Root, SearchOptions, SearchResult, Weights};

/// input/practice_20261019_214932_696f65.png: おじゃまの穴(1段目4列目・2段目5列目)を使った TST→TSD の例。
/// 操作ミノ I、HOLD T、NEXT S・T・L・T・S。
fn tst_position() -> Root {
    let board = Board::from_rows(&[
        "......ZOO.", // 8段目
        "..L..ZZOO.", // 7段目
        "LLL..ZLLLI", // 6段目
        "JJZ...LOOI", // 5段目
        "JZZSS.JOOI", // 4段目
        "JZSS..JJJI", // 3段目
        "GGGGG.GGGG", // 2段目(おじゃま)
        "GGGG.GGGGG", // 1段目(おじゃま)
    ]);
    Root {
        state: PlayerState::new(board),
        hold: Some(Piece::T),
        queue: vec![Piece::I, Piece::S, Piece::T, Piece::L, Piece::T, Piece::S],
        ..Default::default()
    }
}

fn tuned_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/tuned.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 読み筋を1手ずつ置き、各手で消えた行数とTスピンの種類を返す。
fn plan_clears(root: &Root, r: &SearchResult) -> Vec<(Piece, Spin, u32)> {
    let rules = Rules::ppt2();
    let mut state = root.state;
    r.plan
        .iter()
        .map(|m| {
            let res = state.apply(&m.placement, &rules);
            (m.placement.location.piece, res.spin, res.lines)
        })
        .collect()
}

/// 手順は状況で変わり一つに決まらない(ユーザー)ので、手順は固定せず「読み筋に TST が入る」ことを確かめる。
#[test]
fn おじゃまの穴を使ったtstを読み筋に入れる() {
    let root = tst_position();
    for (name, weights) in [("既定", Weights::default()), ("最終版", tuned_weights())] {
        let options = SearchOptions { width: 512, max_depth: 6, speculate: false };
        let r = search(&root, &options, &weights, &Rules::ppt2(), &|| false).unwrap();
        let clears = plan_clears(&root, &r);
        println!("{name}: {clears:?}");
        assert!(
            clears.iter().any(|&(p, spin, lines)| p == Piece::T && spin == Spin::Full && lines == 3),
            "{name}の重みで TST が読み筋に入らない: {clears:?}"
        );
    }
}

/// 相殺外しの局面: こちらは低く(5段)TSD の溝があり、予告が2行(すぐせり上がる)来ている。
/// 操作ミノ T、NEXT O・I・L・J。`opponent_height` は相手の盤面の高さ(T溝やテトリスの井戸は無い)。
fn counter_position(opponent_height: usize) -> Root {
    let board = Board::from_rows(&[
        "##........",
        "#...######",
        "##.#######",
        "#########.",
        "#########.",
    ]);
    // 穴の列が行ごとにずれたおじゃまの山(攻撃の準備が無い盤面)
    let rows: Vec<String> = (0..opponent_height)
        .map(|i| (0..10).map(|x| if x == (i * 3) % 10 { '.' } else { '#' }).collect())
        .collect();
    let opponent = Board::from_rows(&rows.iter().map(|r| r.as_str()).collect::<Vec<_>>());
    Root {
        state: PlayerState::new(board),
        queue: vec![Piece::T, Piece::O, Piece::I, Piece::L, Piece::J],
        incoming: vec![tetrisai_engine::IncomingGarbage { lines: 2, delay: 0 }],
        opponent: Some(tetrisai_engine::Opponent { board: opponent, incoming: 0, gauge: 0, back_to_back: false }),
        ..Default::default()
    }
}

fn first_move_clears(root: &Root, weights: &Weights) -> (u32, Vec<(Piece, Spin, u32)>) {
    let options = SearchOptions { width: 256, max_depth: 6, speculate: false };
    let r = search(root, &options, weights, &Rules::ppt2(), &|| false).unwrap();
    let clears = plan_clears(root, &r);
    (clears[0].2, clears)
}

/// 相手が高い(17段、余裕3段)なら、すぐ TSD を撃つと2行が相殺に消えて届くのは2行(とどめに足りない)。
/// いったん受けてから TSD を撃てば4行届いてとどめになるので、すぐには撃たない(相殺を外してカウンターする)。
#[test]
fn 相手が高いときは相殺を外して受けてから撃つ() {
    for (name, weights) in [("既定", Weights::default()), ("最終版", tuned_weights())] {
        let root = counter_position(17);
        let (first_lines, clears) = first_move_clears(&root, &weights);
        println!("{name}(相手17段): {clears:?}");
        assert_eq!(first_lines, 0, "{name}: 1手目で消して相殺している: {clears:?}");
        assert!(
            clears.iter().any(|&(p, spin, lines)| p == Piece::T && spin == Spin::Full && lines == 2),
            "{name}: 読み筋に TSD が無い: {clears:?}"
        );
    }
}

/// 相手が低い(4段)ならとどめの見込みは無いので、すぐ TSD を撃って相殺する。
#[test]
fn 相手が低いときはすぐ撃って相殺する() {
    for (name, weights) in [("既定", Weights::default()), ("最終版", tuned_weights())] {
        let root = counter_position(4);
        let (first_lines, clears) = first_move_clears(&root, &weights);
        println!("{name}(相手4段): {clears:?}");
        assert_eq!(first_lines, 2, "{name}: すぐ TSD で相殺していない: {clears:?}");
    }
}

/// 相手の情報が無ければとどめの見込みも分からないので、相手が低いときと同じくすぐ撃って相殺する
/// (相殺を外す判断が、相手を見て決めたものであることの確認)。
#[test]
fn 相手の情報が無ければすぐ撃って相殺する() {
    for (name, weights) in [("既定", Weights::default()), ("最終版", tuned_weights())] {
        let root = Root { opponent: None, ..counter_position(17) };
        let (first_lines, clears) = first_move_clears(&root, &weights);
        println!("{name}(相手の情報なし): {clears:?}");
        assert_eq!(first_lines, 2, "{name}: すぐ TSD で相殺していない: {clears:?}");
    }
}

// ---------------- M5: 中あけ積み・空中TSD・中盤のパフェ(試験用の重み) ----------------

fn experimental_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/experimental_m5.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn run_plan(root: &Root, weights: &Weights) -> (Vec<(Piece, Spin, u32)>, PlayerState) {
    let options = SearchOptions { width: 256, max_depth: 6, speculate: false };
    let r = search(root, &options, weights, &Rules::ppt2(), &|| false).unwrap();
    let rules = Rules::ppt2();
    let mut state = root.state;
    let steps = r
        .plan
        .iter()
        .map(|m| {
            let res = state.apply(&m.placement, &rules);
            (m.placement.location.piece, res.spin, res.lines)
        })
        .collect();
    (steps, state)
}

/// input/practice_20261019_214345_5397d0.png: 中あけの上で空中TSD を撃ち、その後は左右を積み込んで中あけを保つ。
#[test]
fn 試験用の重みは空中tsdを撃って中あけを保つ() {
    let board = Board::from_rows(&["..#....##.", ".##....###", "##...#####", "###.######", "###....###", "###....###"]);
    let root = Root {
        state: PlayerState::new(board),
        hold: Some(Piece::J),
        queue: vec![Piece::T, Piece::O, Piece::L, Piece::Z, Piece::S, Piece::I],
        ..Default::default()
    };
    let (steps, end) = run_plan(&root, &experimental_weights());
    assert_eq!(steps[0], (Piece::T, Spin::Full, 2), "1手目で空中TSD: {steps:?}");
    assert!(tetrisai_engine::shape::center_well_rows(&end.board) >= 2, "中あけが残っていない: {steps:?}");
}

/// 盤面が低い(5段以下)ので中あけ積みを始め、中央を埋めずに左右を積み上げる。
#[test]
fn 試験用の重みは低い盤面で中あけを積む() {
    let root = Root {
        state: PlayerState::new(Board::from_rows(&["###....###", "###....###"])),
        queue: vec![Piece::L, Piece::J, Piece::O, Piece::S, Piece::Z, Piece::T],
        ..Default::default()
    };
    let (steps, end) = run_plan(&root, &experimental_weights());
    assert!(tetrisai_engine::shape::center_well_rows(&end.board) >= 2, "中あけを埋めた: {steps:?}");
    assert!(steps.iter().all(|&(_, _, lines)| lines == 0), "消さずに積み込む: {steps:?}");
}

/// 埋まりマスが偶数で低い盤面では、見えているミノでパフェを取る。
#[test]
fn 試験用の重みは低い偶数の盤面でパフェを取る() {
    let root = Root {
        state: PlayerState::new(Board::from_rows(&["#####.....", "#####....."])),
        queue: vec![Piece::T, Piece::I, Piece::O, Piece::L, Piece::J, Piece::S],
        ..Default::default()
    };
    let (steps, end) = run_plan(&root, &experimental_weights());
    assert!(end.board.is_empty(), "パフェを取っていない: {steps:?}");
}

// ---------------- 状況で選ぶ中あけ REN(2026-11-01。重み experimental_ren.toml) ----------------
//
// 【2026-11-01・ユーザー】「中あけREN専用のAIという概念自体が設計思想と合わない。状況を見て中あけRENが最善と
// みなす考え方が必要」。中あけ積みの切り替え(何段以下で積む・何段で撃つ)は取り除き、貯めた REN の火力
// (`ren_potential`)を、高さ・予告による危なさと同じ評価の中で比べる。同じ重みのまま、局面によって
// 貯める・撃つ・作らないが変わることを確かめる。

fn ren_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/experimental_ren.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn board_text(board: &Board) -> String {
    board.to_rows().join("
")
}

/// 種3(一番下)の上に、左右を埋めた中あけを `rows` 行積んだ盤面。
fn seed3_well(rows: usize) -> Board {
    let mut text = vec!["###....###"; rows];
    text.push("###.######");
    Board::from_rows(&text)
}

const REN_QUEUE: [Piece; 6] = [Piece::I, Piece::O, Piece::T, Piece::L, Piece::J, Piece::S];

/// 盤面に余裕があり予告も無いうちは、撃たずに種3を残して積む(貯めるほど REN の火力が増える)。
#[test]
fn 余裕があるうちは中あけに貯める() {
    let root = Root { state: PlayerState::new(seed3_well(7)), queue: REN_QUEUE.to_vec(), ..Default::default() };
    let (steps, end) = run_plan(&root, &ren_weights());
    assert!(steps.iter().all(|&(_, _, lines)| lines == 0), "撃ってしまった: {steps:?}");
    assert_eq!(tetrisai_engine::shape::center_well_seed(&end.board), 3, "{}", board_text(&end.board));
}

/// 高く積んで危なくなったら、中あけにミノを入れて REN を撃ち続ける(撃つ高さは決めていない)。
#[test]
fn 高くなったら中あけのrenを撃つ() {
    let root = Root { state: PlayerState::new(seed3_well(17)), queue: REN_QUEUE.to_vec(), ..Default::default() };
    let (steps, _) = run_plan(&root, &ren_weights());
    let ren = steps.iter().take_while(|&&(_, _, lines)| lines > 0).count();
    assert!(ren >= 5, "REN を撃ち続けていない(続いたのは {ren} 手): {steps:?}");
}

/// 貯めている途中でも、大きな予告が来たら REN を撃って相殺する(同じ盤面でも状況で判断が変わる)。
#[test]
fn 予告が来たら中あけのrenで相殺する() {
    let root = Root {
        state: PlayerState::new(seed3_well(7)),
        queue: REN_QUEUE.to_vec(),
        incoming: vec![tetrisai_engine::IncomingGarbage { lines: 10, delay: 0 }],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &ren_weights());
    let ren = steps.iter().take_while(|&&(_, _, lines)| lines > 0).count();
    assert!(ren >= 3, "予告を受けても REN を撃たない(続いたのは {ren} 手): {steps:?}");
}

/// 中あけ以外に良い形(おじゃまの穴を使った TST)があれば、そちらを選ぶ(中あけ専用にならない)。
#[test]
fn 良い形があれば中あけにこだわらない() {
    let root = tst_position();
    let options = SearchOptions { width: 512, max_depth: 6, speculate: false };
    let r = search(&root, &options, &ren_weights(), &Rules::ppt2(), &|| false).unwrap();
    let clears = plan_clears(&root, &r);
    assert!(
        clears.iter().any(|&(p, spin, lines)| p == Piece::T && spin == Spin::Full && lines == 3),
        "TST が読み筋に入らない: {clears:?}"
    );
}

// ---------------- C-spin(暫定。試験用の重み) ----------------

fn cspin_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/experimental_cspin.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// C-spin の完成形(examples/cspin_search で見つけた、実際に SRS で入る形)では、TST → すぐ TSD と撃つ。
#[test]
fn 試験用の重みはc_spinでtstからすぐtsdを撃つ() {
    let board = Board::from_rows(&[
        "##........", "##..#..#..", "####...###", "####.#####", "####..####", "####.#####", "#####.####",
    ]);
    let root = Root {
        state: PlayerState::new(board),
        queue: vec![Piece::T, Piece::T, Piece::O, Piece::I, Piece::L, Piece::S],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &cspin_weights());
    assert_eq!(steps[0], (Piece::T, Spin::Full, 3), "1手目で TST: {steps:?}");
    assert_eq!(steps[1], (Piece::T, Spin::Full, 2), "2手目で TSD: {steps:?}");
}

/// 屋根の無い C-spin の途中の形では、J で屋根を作って C-spin を組み上げ、TST を撃つ(組み上げる途中から目指す)。
#[test]
fn 試験用の重みは屋根を作ってc_spinを組み上げる() {
    let board = Board::from_rows(&["##........", "####...###", "####.#####", "####..####", "####.#####", "#####.####"]);
    let root = Root {
        state: PlayerState::new(board),
        queue: vec![Piece::J, Piece::T, Piece::O, Piece::T, Piece::I, Piece::L],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &cspin_weights());
    assert!(steps.contains(&(Piece::T, Spin::Full, 3)), "TST を撃っていない: {steps:?}");
}

// ---------------- 序盤(2026-11-01。TD系テンプレか素の状態) ----------------
//
// 【2026-11-01・ユーザー】「いきなりRENを組むのは対策されると弱いので、序盤はTDテンプレか素の状態をランダムで選ぶ」。

fn run8_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/ren_tuned_run8.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn pieces(text: &str) -> Vec<Piece> {
    text.chars().map(|c| Piece::from_char(c).unwrap()).collect()
}

/// テンプレを選んだら、5種どれでも、読み筋の手がすべて図どおり(図のマスへ図と同じミノを置く)になる。
/// ミノ順は、見えている7個すべてを図どおりに置けるものを選ぶ。
/// 【2026-11-11】1巡目のソフトドロップの手は図どおりとみなさないので、ソフトドロップなしで組めるミノ順を選ぶ
#[test]
fn テンプレを選ぶと図どおりに組む() {
    use tetrisai_engine::opening::td_templates;
    let rules = Rules::ppt2();
    let queues = ["LJOSZTI", "TIOLJSZ", "JZITOLS", "SZOITLJ", "IOTLJSZ", "OSZJLIT", "JLSZOIT", "ZSLJTOI"];
    for template in td_templates() {
        let queue = queues
            .iter()
            .map(|q| pieces(q))
            .find(|q| template.buildable_hard_drop(q, None, &rules))
            .unwrap_or_else(|| panic!("{} をソフトドロップなしで組めるミノ順が無い", template.name));
        let root = Root { queue: queue.clone(), opening: Opening::Template(template.clone()), ..Default::default() };
        let options = SearchOptions { width: 256, max_depth: 6, speculate: false };
        let r = search(&root, &options, &run8_weights(), &rules, &|| false).unwrap();
        let mut board = root.state.board;
        for m in &r.plan {
            assert!(
                template.accepts(&board, &m.placement.location),
                "{} の図から外れた(ミノ順 {queue:?}): {:?}
{}",
                template.name,
                m.placement,
                board_text(&board)
            );
            board.place(&m.placement.location);
        }
    }
}

/// 中あけ REN を状況で選ぶ重み(run8)でも、素の状態の序盤では中あけを作らない。
/// (序盤の作戦が無いと、このミノ順では空の盤面からすぐ種3の中あけを積み始める)
#[test]
fn 素の状態の序盤では中あけを作らない() {
    for queue in ["SZOITLJ", "JZITOLS", "LJOSZTI"] {
        let root = Root { queue: pieces(queue), opening: Opening::Plain, ..Default::default() };
        let (steps, end) = run_plan(&root, &run8_weights());
        assert_eq!(tetrisai_engine::shape::ren_rows(&end.board), 0, "{queue}: {steps:?}\n{}", board_text(&end.board));
    }
}

// ---------------- 当初の構想(2026-11-03。重み concept.toml。勝率は度外視) ----------------
//
// 【2026-11-03・ユーザー】「シミュレーションの勝率を度外視してもいいので当初の構想を搭載したい」。

fn concept_weights() -> Weights {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/concept.toml");
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 空中TSD: C4W(中あけ REN)の上に S・Z が固まって来て綺麗に積めない時は、中あけの上に渡して空中TSDを組み、撃って中あけを戻す。
/// input/practice_20261019_214345_5397d0.png の局面(M5 の試験用の重みと同じ局面)。
#[test]
fn 構想_空中tsdを撃って中あけを保つ() {
    let board = Board::from_rows(&["..#....##.", ".##....###", "##...#####", "###.######", "###....###", "###....###"]);
    let root = Root {
        state: PlayerState::new(board),
        hold: Some(Piece::J),
        queue: vec![Piece::T, Piece::O, Piece::L, Piece::Z, Piece::S, Piece::I],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &concept_weights());
    // HOLD の J を先に置いてから撃つこともある。撃った後は、戻った中あけで REN を始めてよい
    assert!(steps[..2].contains(&(Piece::T, Spin::Full, 2)), "2手目までに空中TSD を撃っていない: {steps:?}");
}

/// 空中TSD を組む: C4W を積む途中で S・Z が続けて来たら、中あけをふさがずに空中TSD の形を作る(中あけの上に渡す)。
/// 盤面は、S・Z・S・Z で空中TSD の形を作れるもの(examples/air_tsd_probe で総当たりして確かめた。左右が平らだと作れない)。
#[test]
fn 構想_szが固まったら空中tsdの形を作る() {
    let board = Board::from_rows(&["##.....###", "###....###", "###....###", "###....###", "###.######"]);
    let root = Root {
        state: PlayerState::new(board),
        queue: vec![Piece::S, Piece::Z, Piece::S, Piece::Z, Piece::T, Piece::O],
        ..Default::default()
    };
    let (steps, end) = run_plan(&root, &concept_weights());
    let air = tetrisai_engine::shape::has_air_tsd(&end.board) > 0
        || steps.iter().any(|&(p, spin, lines)| p == Piece::T && spin == Spin::Full && lines == 2);
    assert!(air, "空中TSD を組んでいない: {steps:?}\n{}", board_text(&end.board));
    assert!(tetrisai_engine::shape::ren_rows(&end.board) >= 2, "中あけをふさいだ: {steps:?}\n{}", board_text(&end.board));
}

/// 火力重視: おじゃまの穴を使った TST(2枚目の画像)を読み筋に入れる。
#[test]
fn 構想_おじゃまの穴を使ったtst() {
    let root = tst_position();
    let options = SearchOptions { width: 512, max_depth: 6, speculate: false };
    let r = search(&root, &options, &concept_weights(), &Rules::ppt2(), &|| false).unwrap();
    let clears = plan_clears(&root, &r);
    assert!(
        clears.iter().any(|&(p, spin, lines)| p == Piece::T && spin == Spin::Full && lines == 3),
        "TST が読み筋に入らない: {clears:?}"
    );
}

/// 火力重視: C-spin の形があれば TST → すぐ TSD と撃つ(TST の後の整地を TSD のソフトドロップだけで済ませる)。
#[test]
fn 構想_c_spinでtstからtsdを撃つ() {
    let board = Board::from_rows(&[
        "##........", "##..#..#..", "####...###", "####.#####", "####..####", "####.#####", "#####.####",
    ]);
    let root = Root {
        state: PlayerState::new(board),
        queue: vec![Piece::T, Piece::T, Piece::O, Piece::I, Piece::L, Piece::S],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &concept_weights());
    assert_eq!(steps[0], (Piece::T, Spin::Full, 3), "1手目で TST: {steps:?}");
    // 【2026-11-03】Tスピン以外のソフトドロップを減点してから、間に O を1つ置いてから TSD を撃つこともある
    assert!(steps[1..3].contains(&(Piece::T, Spin::Full, 2)), "TST の後2手以内に TSD: {steps:?}");
}

/// 火力重視: 屋根の無い C-spin の途中の形から、屋根を作って C-spin を組み上げる。
#[test]
fn 構想_屋根を作ってc_spinを組む() {
    let board = Board::from_rows(&["##........", "####...###", "####.#####", "####..####", "####.#####", "#####.####"]);
    let root = Root {
        state: PlayerState::new(board),
        queue: vec![Piece::J, Piece::T, Piece::O, Piece::T, Piece::I, Piece::L],
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &concept_weights());
    assert!(steps.contains(&(Piece::T, Spin::Full, 3)), "TST を撃っていない: {steps:?}");
}

/// カウンター: 相手が高く、こちらに余裕があれば、相殺を外して受けてから撃つ。相手が低ければすぐ撃って相殺する。
#[test]
fn 構想_相手が高い時だけ相殺を外す() {
    let w = concept_weights();
    let (high, clears) = first_move_clears(&counter_position(17), &w);
    assert_eq!(high, 0, "相手17段: 1手目で消して相殺した: {clears:?}");
    let (low, clears) = first_move_clears(&counter_position(4), &w);
    assert_eq!(low, 2, "相手4段: すぐ TSD で相殺していない: {clears:?}");
    let (none, clears) = first_move_clears(&Root { opponent: None, ..counter_position(17) }, &w);
    assert_eq!(none, 2, "相手の情報なし: すぐ TSD で相殺していない: {clears:?}");
}

/// 【2026-11-15・ユーザー「以前提案した相殺外しの概念は活用されていますか？」】標準の重み(run16)でも、相手が高い時だけ相殺を外す。
/// 自動調整した重みは、相手が低くても情報が無くても受けてから撃つようになっていた(cancel_danger・garbage_height_no_bonus で直した)
#[test]
fn 標準の重みでも相手が高い時だけ相殺を外す() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/run16.toml");
    let w: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let (high, clears) = first_move_clears(&counter_position(17), &w);
    assert_eq!(high, 0, "相手17段: 1手目で消して相殺した: {clears:?}");
    let (low, clears) = first_move_clears(&counter_position(4), &w);
    assert_eq!(low, 2, "相手4段: すぐ TSD で相殺していない: {clears:?}");
    let (none, clears) = first_move_clears(&Root { opponent: None, ..counter_position(17) }, &w);
    assert_eq!(none, 2, "相手の情報なし: すぐ TSD で相殺していない: {clears:?}");
}

/// 相手が大きく育てた C4W(種3 + 中あけ8行)。
fn opponent_c4w() -> tetrisai_engine::Opponent {
    let mut rows = vec!["###....###"; 8];
    rows.push("###.######");
    tetrisai_engine::Opponent { board: Board::from_rows(&rows), incoming: 0, gauge: 0, back_to_back: false }
}

/// 作戦層「早撃ち」: 相手の C4W が大きく育っている時は、同じ形で追いかけず C4W を組まない
/// (作戦が無いと、このミノ順では空の盤面から種3の中あけを積み始める: 素の状態の序盤のテストと同じ)。
#[test]
fn 構想_早撃ちでは自分はc4wを組まない() {
    for queue in ["SZOITLJ", "JZITOLS"] {
        let root = Root {
            queue: pieces(queue),
            opponent: Some(opponent_c4w()),
            strategy: tetrisai_engine::Strategy::Rush,
            ..Default::default()
        };
        let (steps, end) = run_plan(&root, &concept_weights());
        assert_eq!(tetrisai_engine::shape::ren_rows(&end.board), 0, "{queue}: {steps:?}\n{}", board_text(&end.board));
    }
}

/// 作戦層「早撃ち」: Tスピンを撃てるなら、1手目から撃って相手をせり上げる(TSS + 次の2ライン消しを選ぶこともある)。
#[test]
fn 構想_早撃ちではtスピンをすぐ撃つ() {
    let root = Root {
        state: PlayerState::new(Board::from_rows(&["##........", "#...######", "##.#######"])),
        queue: vec![Piece::T, Piece::O, Piece::I, Piece::L, Piece::J],
        opponent: Some(opponent_c4w()),
        strategy: tetrisai_engine::Strategy::Rush,
        ..Default::default()
    };
    let (steps, _) = run_plan(&root, &concept_weights());
    let (piece, spin, lines) = steps[0];
    assert!(piece == Piece::T && spin == Spin::Full && lines >= 1, "Tスピンをすぐ撃っていない: {steps:?}");
}

/// 作戦層「C4W で対抗」: 自分の C4W も育っていれば、撃たずに貯めて対抗する。
#[test]
fn 構想_対抗ではc4wを貯める() {
    let root = Root {
        state: PlayerState::new(seed3_well(7)),
        queue: REN_QUEUE.to_vec(),
        opponent: Some(opponent_c4w()),
        strategy: tetrisai_engine::Strategy::C4WRival,
        ..Default::default()
    };
    let (steps, end) = run_plan(&root, &concept_weights());
    assert!(steps.iter().all(|&(_, _, lines)| lines == 0), "撃ってしまった: {steps:?}");
    assert_eq!(tetrisai_engine::shape::center_well_seed(&end.board), 3, "{}", board_text(&end.board));
}

/// 【2026-12-13・ユーザー「TSTドネイトはできたらすぐ発火したほうがいい。残したままにするとせり上がったときに危険になるのと
/// テトリス消しを両立しないから」】TST を撃てる局面で予告が来ていて相手が高くても(相殺外しをしたくなる局面でも)、
/// `tst_fire_now` ならすぐ TST を撃つ。縛りが無いと、どの重みも O などを先に置いて TST を後に回していた。
#[test]
fn tstを撃てるならすぐ撃つ() {
    // 「構想_c_spinでtstからtsdを撃つ」と同じ盤面(TST の溝がある)
    let board = Board::from_rows(&[
        "##........", "##..#..#..", "####...###", "####.#####", "####..####", "####.#####", "#####.####",
    ]);
    let rows: Vec<String> = (0..17).map(|i| (0..10).map(|x| if x == (i * 3) % 10 { '.' } else { '#' }).collect()).collect();
    let opponent = Board::from_rows(&rows.iter().map(|r| r.as_str()).collect::<Vec<_>>());
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/");
    let load = |name: &str| -> Weights { toml::from_str(&std::fs::read_to_string(format!("{dir}{name}.toml")).unwrap()).unwrap() };
    let edge = load("edge");
    assert!(edge.tst_fire_now && edge.counter.as_ref().is_none_or(|c| c.tst_fire_now), "Edge の重みで tst_fire_now が入っていない");
    let mut list = vec![("既定".to_string(), Weights::default()), ("edge".to_string(), edge)];
    for name in ["b2b", "run16", "rydia", "kain", "rocbouquet"] {
        list.push((name.to_string(), load(name)));
    }
    for (hold, queue) in [(None, vec![Piece::T, Piece::O, Piece::I, Piece::L, Piece::J]), (Some(Piece::T), vec![Piece::O, Piece::I, Piece::L, Piece::J, Piece::S])] {
        let root = Root {
            state: PlayerState::new(board),
            hold,
            queue,
            incoming: vec![tetrisai_engine::IncomingGarbage { lines: 2, delay: 0 }],
            opponent: Some(tetrisai_engine::Opponent { board: opponent, incoming: 0, gauge: 0, back_to_back: false }),
            ..Default::default()
        };
        for (name, weights) in &list {
            let w = Weights { tst_fire_now: true, ..weights.clone() };
            let (_, clears) = first_move_clears(&root, &w);
            assert_eq!(clears[0], (Piece::T, Spin::Full, 3), "{name} HOLD{hold:?}: すぐ TST を撃っていない: {clears:?}");
        }
        let (_, clears) = first_move_clears(&root, &list[1].1);
        assert_eq!(clears[0], (Piece::T, Spin::Full, 3), "Edge の重みそのままで HOLD{hold:?}: {clears:?}");
    }
}

/// 実機(debug_log_20261213_193353、Edge 対 CC2)の558手目: 9段まで組んだ C4W の底に I を縦に置いた後の局面。
/// 操作 T・HOLD O・NEXT T I O S J、B2B 中、相手は6段。
/// 【2026-12-13・ユーザー「せっかく十分な高さのC4Wの積み込みができていたのに真ん中を埋めてテトリス消しに変更するのはどうかと思います」】
/// 実機では、ここから真ん中を消さずに埋めてテトリスと TSD に作り替えた。`c4w_fill` で中あけを埋める手を減点すると REN を続ける。
#[test]
fn 組んだc4wを埋めずにrenで撃つ() {
    let board = Board::from_rows(&[
        ".#........", "##........", "###....##.", "###....###", "###....###", "###....###", "###....###",
        "###....###", "###....###", "###...####", "###...####", "####..####", "#####.####", "#####.####", "#####.####",
    ]);
    let opponent = Board::from_rows(&[".........#", "#.....#..#", "##..###..#", "######...#", "#######.##", "########.#"]);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/edge.toml");
    let edge: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for pending in [0u32, 4] {
        let root = Root {
            state: { let mut s = PlayerState::new(board); s.back_to_back = true; s },
            hold: Some(Piece::O),
            queue: vec![Piece::T, Piece::T, Piece::I, Piece::O, Piece::S, Piece::J],
            incoming: if pending > 0 { vec![tetrisai_engine::IncomingGarbage { lines: pending, delay: 0 }] } else { vec![] },
            opponent: Some(tetrisai_engine::Opponent { board: opponent, incoming: 0, gauge: 0, back_to_back: false }),
            ..Default::default()
        };
        let (_, before) = first_move_clears(&root, &Weights { c4w_fill: 0.0, ..edge.clone() });
        println!("減点なし 予告{pending}: {before:?}");
        let (_, clears) = first_move_clears(&root, &Weights { c4w_fill: -2.0, ..edge.clone() });
        println!("c4w_fill −2 予告{pending}: {clears:?}");
        assert!(clears.iter().take(4).all(|&(_, _, lines)| lines > 0), "予告{pending}: REN を続けずに真ん中を埋めた: {clears:?}");
    }
}

/// 実機(debug_log_20261216_181336、学習室の第261世代 対 CC2)で、I を HOLD したまま打てるテトリスを打たなかった場面。
/// 1つ目は負けた5局目の 3392手目の前で、この直後に相手のパフェの10行が来て埋まった。
/// 【2026-12-16・ユーザー「直す」】`tetris_wait`(noel.toml)で、高い時は先延ばしにせず打つ。
#[test]
fn 高い時は打てるテトリスをすぐ打つ() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/noel.toml");
    let noel: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(noel.tetris_wait < 0.0 && noel.counter.as_ref().is_none_or(|c| c.tetris_wait < 0.0), "Noel の重みで tetris_wait が入っていない");
    let scenes = [
        ("........##/.......###/.......###/####...###/######.###/######.###/######.###/######.###/######.###/######.###/.#########/####.#####", "ZTJSOL"),
        ("##......../##.##...../####...#.#/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####", "LZTJSJ"),
        (".#####..../.#####..#./######.###/######.###/######.###/######.###/.#########/.#########/.#########/######.###/######.###", "STJIZL"),
    ];
    for (rows, queue) in scenes {
        for back_to_back in [true, false] {
            let root = Root {
                state: { let mut s = PlayerState::new(Board::from_rows(&rows.split('/').collect::<Vec<_>>())); s.back_to_back = back_to_back; s },
                hold: Some(Piece::I),
                queue: queue.chars().filter_map(Piece::from_char).collect(),
                ..Default::default()
            };
            let (_, before) = first_move_clears(&root, &Weights { tetris_wait: 0.0, ..noel.clone() });
            println!("減点なし B2B{back_to_back}: {before:?}");
            let (lines, clears) = first_move_clears(&root, &noel);
            assert_eq!(lines, 4, "{rows} B2B{back_to_back}: テトリスを先延ばしにした: {clears:?}");
        }
    }
}

/// 実機(debug_log_20261216_201145、Noel 対 CC2)の4287手目で、中あけを組んだ C4W の底を TST の溝に変えた場面。
/// 【2026-12-16・ユーザー「C4Wを積み込む時にTSTドネイトを作ろうとする癖がありました」】`c4w_tst` で作らなくなる。
#[test]
fn c4wの積み込み中にtstの溝を作らない() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/noel.toml");
    let noel: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let rows = "........##/.......###/..##...###/####...###/###....###/###....###/###..#.###/###.######/####.#####/######.###/######.###/########.#/########.#/########.#";
    let root = Root {
        state: PlayerState::new(Board::from_rows(&rows.split('/').collect::<Vec<_>>())),
        hold: Some(Piece::Z),
        queue: "JSLIIZ".chars().filter_map(Piece::from_char).collect(),
        ..Default::default()
    };
    let made = |w: &Weights| {
        let options = SearchOptions { width: 128, max_depth: 6, speculate: false };
        let mv = search(&root, &options, w, &Rules::ppt2(), &|| false).unwrap().candidates[0].mv;
        let mut after = root.state;
        after.apply(&mv.placement, &Rules::ppt2());
        tetrisai_engine::shape::tst_slots(&after.board).len()
    };
    assert_eq!(made(&noel), 1, "減点なしでは実機と同じく溝を作る");
    assert_eq!(made(&Weights { c4w_tst: -10.0, ..noel }), 0);
}

/// `ren_short`: 見えているツモの途中で切れる REN だけを減点し、減点を大きくすれば弱い REN を始めない。
/// 【2026-12-16・ユーザー「見えているツモをすべてRENとして繋げられない場合、なるべくREN消化をやめて火力重視」】
#[test]
fn 途中で切れる弱いrenを減らす() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/noel.toml");
    let noel: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let rules = Rules::ppt2();
    // 右端の井戸の上に、1列ずつ消せる出っ張りがある盤面。I が来ないので、続けても数回で切れる
    let root = Root {
        state: PlayerState::new(Board::from_rows(&["######....", "#######...", "########..", "########..", "#########.", "#########.", "#########."])),
        hold: Some(Piece::O),
        queue: "JLSZTO".chars().filter_map(Piece::from_char).collect(),
        ..Default::default()
    };
    // 読み筋の中で切れた REN(2回以上)の、弱い消去の数
    let weak = |w: &Weights| {
        let options = SearchOptions { width: 128, max_depth: 6, speculate: false };
        let r = search(&root, &options, w, &rules, &|| false).unwrap();
        let mut state = root.state;
        let (mut n, mut run) = (0, 0);
        for m in &r.plan {
            let before = state.consecutive_clears;
            let res = state.apply(&m.placement, &rules);
            if res.lines == 0 {
                n += if before >= 2 { run } else { 0 };
                run = 0;
            } else if res.spin == Spin::None && res.lines < 4 && !res.perfect_clear {
                run += 1;
            }
        }
        n
    };
    let strong = Weights { ren_short: -1000.0, ..noel.clone() };
    assert_eq!(weak(&strong), 0);
    assert!(weak(&Weights { ren_short: 1000.0, ..noel }) > 0, "減点の条件が読み筋と合わない");
}

/// 配る重み birds.toml(v1.2.3)に、中盤でも C4W を組み直すための重み一式が入っている
#[test]
fn 配るbirdsの重みに中盤のc4wが入っている() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/birds.toml");
    let birds: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(birds.codename, "Birds");
    assert_eq!(birds.c4w_mid_height, 4);
    assert!(birds.ren_cut_c4w < 0.0 && birds.lethal_chunk && birds.even_low == 0.0);
    assert!(birds.c4w_open.is_some() && birds.counter.is_some());
}

/// 【2026-12-20・ユーザー】実機(debug_log_20261220_080409、Birds 対 CC2)の指摘の場面。Birds に低い時の重みを足すと、
/// TSD の溝や T字の形を短い REN に使わず、低い時の REN を始めず、C4W の壁の右端の穴をふさがない
#[test]
fn 低い時の重みで溝を残し短いrenと壁の穴を避ける() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/birds.toml");
    let birds: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let with = |w: &Weights, side: f32| Weights {
        t_notch_clear: -6.0,
        low_clear: -6.0,
        low_clear_height: 8,
        low_clear_keep: 5,
        low_tidy: 0.7,
        low_tidy_height: 6,
        side_hole: side,
        ..w.clone()
    };
    let mut test = with(&birds, 0.0);
    test.c4w_open = birds.c4w_open.as_ref().map(|w| Box::new(with(w, -6.0)));
    let rules = Rules::ppt2();
    // (自分の盤面, 相手の盤面, HOLD, 操作と NEXT, 続けて消した回数, B2B, C4W 用の重みか)
    let first = |w: &Weights, me: &str, opp: &str, hold: char, queue: &str, ren: u32, b2b: bool, open: bool| {
        let board = |s: &str| Board::from_rows(&s.split('/').collect::<Vec<_>>());
        let mut state = PlayerState::new(board(me));
        state.consecutive_clears = ren;
        state.back_to_back = b2b;
        let root = Root {
            state,
            hold: Piece::from_char(hold),
            queue: queue.chars().map(|c| Piece::from_char(c).unwrap()).collect(),
            opponent: Some(tetrisai_engine::Opponent { board: board(opp), incoming: 0, gauge: 0, back_to_back: false }),
            c4w_open: open,
            ..Default::default()
        };
        let r = search(&root, &SearchOptions { width: 64, max_depth: 6, speculate: false }, w, &rules, &|| false).unwrap();
        let mut after = state;
        let c = after.apply(&r.plan[0].placement, &rules);
        (r.plan[0].placement, c, after.board)
    };
    // 2局目の21手目: T で1列だけ消して REN を続けず、TSD を撃つ
    let tst = |w: &Weights| {
        first(w, "##......../##......../##......../###..#####/###...####/####.#####/#######.##/######.###/######.###/######.###",
            ".........#/........##/.......###/.......###/......####/##...#####/######.###", 'T', "SOTZLI", 1, false, false).1
    };
    assert_eq!((tst(&birds).lines, tst(&birds).spin), (1, Spin::None), "Birds は1列消しで REN を続ける");
    assert_eq!((tst(&test).lines, tst(&test).spin), (2, Spin::Full), "TSD を撃つ");
    // 2局目の340手目: T字の形に T を入れて1列だけ消さない
    let t = |w: &Weights| {
        first(w, "..#......./###...#.##/####.#####/########.#/.#########/.#########/.#########",
            "...##.#.../...##.####/..########/..########/#.########/#######.##", 'T', "SZJLIS", 0, true, false)
    };
    assert!(t(&birds).0.location.piece == Piece::T && t(&birds).1.lines == 1);
    assert!(t(&test).1.lines == 0 && t(&test).0.location.piece != Piece::T, "T を取っておく");
    // 1局目の93手目: 低い時に、消すだけの REN を始めない
    let low = |w: &Weights| {
        first(w, "##.....###/####...###/#####..###/########.#/########.#/########.#",
            "#....#####/###.######/###.######/########.#/########.#/########.#/########.#", 'O', "JSZILS", 1, false, true).1.lines
    };
    assert_eq!((low(&birds), low(&test)), (1, 0));
    // 1局目の300手目: 右端の空きの上に置かない
    let side = |w: &Weights| {
        tetrisai_engine::shape::side_holes(&first(w, "........##/........##/.......###/##.#...###/#####..###",
            "###..#..../###.##..../#####...#./######.###/######.###/######.###/#.########/#.########", 'J', "ZZIJLS", 0, true, true).2)
    };
    assert_eq!(side(&test), 0);
}

/// 【2026-12-20・ユーザー「TSDにしなかったのはなぜ？」「TSTを打ったあとのTSDを切り崩している」】実機(debug_log_20261220_083225、
/// 低い時の重みを足した Birds 対 CC2)の場面。T が見えている時は、あと少しで TSD になる溝を別の手で減らさない(`Weights::t_near_fill`)
#[test]
fn あと少しでtsdになる溝を別の手で減らさない() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/birds.toml");
    let birds: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let old = Weights { t_notch_clear: -6.0, low_clear: -6.0, low_clear_height: 8, low_clear_keep: 5, low_tidy: 0.7, low_tidy_height: 6, ..birds };
    let new = Weights { t_near_fill: -12.0, ..old.clone() };
    let rules = Rules::ppt2();
    // 1手目を置いた後に残った溝の数と、読み筋で TSD を撃つか
    let look = |w: &Weights, me: &str, opp: &str, hold: char, queue: &str, ren: u32, b2b: bool| {
        let board = |s: &str| Board::from_rows(&s.split('/').collect::<Vec<_>>());
        let mut state = PlayerState::new(board(me));
        state.consecutive_clears = ren;
        state.back_to_back = b2b;
        let root = Root {
            state,
            hold: Piece::from_char(hold),
            queue: queue.chars().map(|c| Piece::from_char(c).unwrap()).collect(),
            opponent: Some(tetrisai_engine::Opponent { board: board(opp), incoming: 0, gauge: 0, back_to_back: false }),
            ..Default::default()
        };
        let r = search(&root, &SearchOptions { width: 64, max_depth: 6, speculate: false }, w, &rules, &|| false).unwrap();
        let mut s = state;
        let mut tsd = false;
        let mut left = 0;
        for (i, m) in r.plan.iter().enumerate() {
            let c = s.apply(&m.placement, &rules);
            tsd |= c.spin == Spin::Full && c.lines == 2;
            if i == 0 {
                left = tetrisai_engine::shape::near_notches(&s.board);
            }
        }
        (left, tsd)
    };
    // 1局目の412手目: T を2列消しで使わず、Z を先に置いて TSD を撃つ
    let a = |w: &Weights| {
        look(w, "#........./##......../##......../####...###/#####.####/#####.####/#####.####/########.#/#######.##/#######.##/#####.####/#####.####/#####.####",
            "........##/######...#/#######.##/######..##", 'Z', "TJOLIZ", 0, true)
    };
    assert_eq!((a(&old).1, a(&new)), (false, (1, true)));
    // 2局目の235手目: TST の後に残った溝を S でふさがず、I で左端を埋める
    let b = |w: &Weights| {
        look(w, "...####.##/....######/##.#######/####.#####/####.#####/#########./#########./#########.",
            "....##...#/..#####.##/#######..#", 'S', "IZSTLS", 1, true)
    };
    assert_eq!((b(&old), b(&new)), ((0, false), (1, true)));
}

/// 【2026-12-20・ユーザー「少ないRENをつなげるためだけにテトリス消しをせずに3段消しをしている」】実機(debug_log_20261220_090259 の
/// 4局目650手目、BirdsTest2 対 CC2)。あと1行そろえればテトリスになる井戸に、3REN 目をつなぐために I を入れない(`Weights::triple_clear`)
#[test]
fn 短いrenをつなぐためにiで3列だけ消さない() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/birds.toml");
    let birds: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let old = Weights { t_notch_clear: -6.0, low_clear: -6.0, low_clear_height: 8, low_clear_keep: 5, low_tidy: 0.7, low_tidy_height: 6, t_near_fill: -12.0, ..birds };
    let new = Weights { triple_clear: -12.0, triple_clear_height: 12, ..old.clone() };
    let rules = Rules::ppt2();
    let board = |s: &str| Board::from_rows(&s.split('/').collect::<Vec<_>>());
    let lines = |w: &Weights| {
        let mut state = PlayerState::new(board(".....#..../....##..../###.####../#########./#########./#########./######.###/######.###/######.###"));
        state.consecutive_clears = 3;
        let root = Root {
            state,
            hold: Some(Piece::I),
            // 実機では、一番新しい NEXT が届く前の5個で決めていた
            queue: vec![Piece::O, Piece::I, Piece::T, Piece::Z, Piece::J],
            opponent: Some(tetrisai_engine::Opponent { board: board(".....##.##/#.....####/##...#####/##...#####/##.#######/##.#######"), incoming: 0, gauge: 0, back_to_back: false }),
            ..Default::default()
        };
        let r = search(&root, &SearchOptions { width: 64, max_depth: 6, speculate: false }, w, &rules, &|| false).unwrap();
        let mut s = state;
        r.plan.iter().map(|m| s.apply(&m.placement, &rules).lines).collect::<Vec<_>>()
    };
    assert_eq!(lines(&old)[0], 3, "I で3列消していた");
    let plan = lines(&new);
    assert!(plan[0] == 0 && plan.contains(&4) && !plan.contains(&3), "1行そろえてテトリスを撃つ: {plan:?}");
}

/// 【2026-12-20・ユーザー「C4Wを消化した後もRENがつながるはずなのにRENを切ったような挙動が見られました」】実機(debug_log_20261220_154745 の
/// 71手目、Birds 対 CC2)の場面。C4W を撃ち終えて12回続けて消した後、まだ消せる手があるなら切らない(`Weights::ren_cut_on`)
/// 【2026-12-24】減点は「次の REN の攻撃の行数」倍で効く。REN の表を実機に合わせて 12REN を5行→4行に直したので、同じ強さになるよう
/// 確かめる重みを −6 → −7.5 にした
#[test]
fn 長いrenをまだ消せるうちに切らない() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/birds.toml");
    let birds: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let test = Weights { ren_cut_on: -7.5, ren_cut_on_min: 7, ..birds.clone() };
    let board = |s: &str| Board::from_rows(&s.split('/').collect::<Vec<_>>());
    let lines = |w: &Weights, ren: u32| {
        let mut state = PlayerState::new(board(
            "##.....###/######.###/#######.##/#######.##/#######.##/###.######/######.###/######.###/.#########/######.###/#######.##/########.#/########.#/########.#",
        ));
        state.consecutive_clears = ren;
        let root = Root {
            state,
            hold: Piece::from_char('Z'),
            queue: "IJSLZO".chars().map(|c| Piece::from_char(c).unwrap()).collect(),
            opponent: Some(tetrisai_engine::Opponent {
                board: board("..##.....#/#####.#.##/#######.##/######.###/#####.####/#####.####/#.########/#.########/########.#/#####.####/######.###/######.###/######.###/######.###"),
                incoming: 0,
                gauge: 0,
                back_to_back: false,
            }),
            ..Default::default()
        };
        let r = search(&root, &SearchOptions { width: 256, max_depth: 6, speculate: false }, w, &Rules::ppt2(), &|| false).unwrap();
        state.apply(&r.plan[0].placement, &Rules::ppt2()).lines
    };
    assert_eq!(lines(&birds, 12), 0, "減点なしでは実機と同じく Z を置いて切る");
    assert_eq!(lines(&test, 12), 1, "I を窪みへ落として続ける");
    assert_eq!(lines(&test, 2), lines(&birds, 2), "短い REN には効かない");
}

/// 配る重み garruk.toml(v1.2.4)に、実機で見つかった癖の直しが3つの重みすべてに入っている
#[test]
fn 配るgarrukの重みに実機の癖の直しが入っている() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/garruk.toml");
    let garruk: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(garruk.codename, "Garruk");
    assert_eq!((garruk.c4w_mid_height, garruk.c4w_mid_opponent), (4, 0));
    let open = garruk.c4w_open.as_deref().unwrap();
    let counter = garruk.counter.as_deref().unwrap();
    for w in [&garruk, open, counter] {
        assert!(w.ren_cut_on < 0.0 && w.ren_cut_on_min == 7 && w.mid_air_stop <= -100.0);
        assert!(w.pc_guard < 0.0 && w.pc_guard_height == 7);
    }
    assert!(open.low_clear < 0.0 && open.side_hole < 0.0);
}

/// 配る重み fenrir.toml(v1.3.0)は、まだ見えていない NEXT を予測して読み、C4W の安全度と実機の癖の直しを4つの重みすべてに残している
#[test]
fn 配るfenrirの重みは先のミノを予測し安全度と癖の直しを残す() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/weights/fenrir.toml");
    let fenrir: Weights = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(fenrir.codename, "Fenrir");
    let open = fenrir.c4w_open.as_deref().unwrap();
    let counter = fenrir.counter.as_deref().unwrap();
    let danger = fenrir.danger.as_deref().unwrap();
    for w in [&fenrir, danger] {
        assert_eq!((w.next_table, w.speculate_deep, w.speculate_keep), (32, 8, 2));
    }
    assert_eq!(open.width_cap, 32, "C4W を組む間は、幅を広げると弱くなる");
    for w in [&fenrir, open, counter, danger] {
        assert!(w.speculate && w.clear_clock && w.c4w_safety);
        assert!(w.ren_cut_on < 0.0 && w.ren_cut_on_min == 7 && w.mid_air_stop <= -100.0);
    }
}

/// 配る重み alice.toml(v1.3.1)は、相手のマスが奇数の時だけ C4W を組み、Tスピンミニは B2B をつなぐ分を足しても得にならない。
/// C4W を組む間・危ない時・迎え撃つ時の重みは、ミニの点のほかは Fenrir と同じ
#[test]
fn 配るaliceの重みは奇数の時だけc4wを組み低い時はミニを得にしない() {
    // 【2026-12-28・ユーザー「TSM（Tスピンミニ）を多用する癖があります」「ほとんどの場合は遅くなるだけで得にならないです」】
    let load = |name: &str| -> Weights {
        let path = format!("{}/../../config/weights/{name}.toml", env!("CARGO_MANIFEST_DIR"));
        toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let (alice, fenrir) = (load("alice"), load("fenrir"));
    assert_eq!(alice.codename, "Alice");
    assert!(alice.c4w_odd_only && alice.c4w_mid_height == 5);
    assert!(alice.t_near > 0.0 && alice.well_ready > 0.0 && alice.col_transitions < 0.0 && alice.ready_rows < 0.0);
    fn layers(w: &Weights) -> [&Weights; 2] {
        [&w.c4w_open, &w.counter].map(|x| x.as_deref().unwrap())
    }
    for w in layers(&alice).into_iter().chain([&alice]) {
        for i in 1..=2 {
            assert!(w.mini_spin_clears[i] + w.back_to_back_clear < 0.0);
        }
    }
    for (a, f) in layers(&alice).into_iter().zip(layers(&fenrir)) {
        let same = Weights { mini_spin_clears: f.mini_spin_clears, ..a.clone() };
        assert!(&same == f, "ミニの点のほかは同じ");
    }
    // 高くて危ない時は、1段でも早く消す方が先なので、ミニの点も Fenrir のまま
    assert!(alice.danger == fenrir.danger && alice.danger_height == fenrir.danger_height);
}
