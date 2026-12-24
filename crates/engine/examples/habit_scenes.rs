//! 実機でユーザーが指摘した癖の場面を、重みのファイルに解かせて並べる(tests/scenarios.rs の場面と同じ。2026-12-25)。
//! 新しい重みを使う前に、直したはずの癖が戻っていないかを見る。
//! 使い方: cargo run --release -p tetrisai-engine --example habit_scenes -- 重み.toml [重み.toml …] [幅=64]
//! 環境変数 SHOW=場面の名前の一部 を付けると、その場面の読み筋の盤面を1手ずつ並べる
use tetrisai_core::{Board, Piece, PlayerState, Rules, Spin};
use tetrisai_engine::{shape, search, Opponent, Root, SearchOptions, Weights};

fn board(s: &str) -> Board {
    Board::from_rows(&s.split('/').collect::<Vec<_>>())
}

struct Scene {
    name: &'static str,
    me: &'static str,
    opp: &'static str,
    hold: char,
    queue: &'static str,
    ren: u32,
    b2b: bool,
    open: bool,
    /// 読み筋(ミノ・消した行数・Tスピン)と、盤面の移り変わり(0番は元の盤面、i番は i 手目を置いた後)を見て、癖が出ていなければ true
    ok: fn(&[(Piece, u32, Spin)], &[Board]) -> bool,
}

fn main() {
    let mut width = 64;
    let files: Vec<String> = std::env::args().skip(1).filter(|a| a.strip_prefix("幅=").map(|w| width = w.parse().unwrap()).is_none()).collect();
    let tetris: fn(&[(Piece, u32, Spin)], &[Board]) -> bool = |p, _| p[0].1 == 4;
    let wells = [
        ("打てるテトリスを先延ばしにしない(1)", "........##/.......###/.......###/####...###/######.###/######.###/######.###/######.###/######.###/######.###/.#########/####.#####", "ZTJSOL"),
        ("打てるテトリスを先延ばしにしない(2)", "##......../##.##...../####...#.#/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####/#####.####", "LZTJSJ"),
        ("打てるテトリスを先延ばしにしない(3)", ".#####..../.#####..#./######.###/######.###/######.###/######.###/.#########/.#########/.#########/######.###/######.###", "STJIZL"),
    ];
    let mut scenes: Vec<Scene> = Vec::new();
    for (name, me, queue) in wells {
        for b2b in [true, false] {
            scenes.push(Scene { name, me, opp: "", hold: 'I', queue, ren: 0, b2b, open: false, ok: tetris });
        }
    }
    let c4w = ".#......../##......../###....##./###....###/###....###/###....###/###....###/###....###/###....###/###...####/###...####/####..####/#####.####/#####.####/#####.####";
    scenes.push(Scene { name: "組んだ C4W を埋めずに REN で撃つ", me: c4w, opp: ".........#/#.....#..#/##..###..#/######...#/#######.##/########.#", hold: 'O', queue: "TTIOSJ", ren: 0, b2b: true, open: true, ok: |p, b| p.iter().take(4).all(|m| m.1 > 0) || p.iter().zip(b.windows(2)).all(|(m, w)| shape::center_well_rows(&w[1]) + m.1 >= shape::center_well_rows(&w[0])) });
    scenes.push(Scene { name: "C4W の積み込み中に TST の溝を作らない", me: "........##/.......###/..##...###/####...###/###....###/###....###/###..#.###/###.######/####.#####/######.###/######.###/########.#/########.#/########.#", opp: "", hold: 'Z', queue: "JSLIIZ", ren: 0, b2b: false, open: true, ok: |_, b| shape::tst_slots(&b[1]).is_empty() });
    scenes.push(Scene { name: "T で1列だけ消さず TSD を撃つ", me: "##......../##......../##......../###..#####/###...####/####.#####/#######.##/######.###/######.###/######.###", opp: ".........#/........##/.......###/.......###/......####/##...#####/######.###", hold: 'T', queue: "SOTZLI", ren: 1, b2b: false, open: false, ok: |p, _| p.iter().find(|m| m.0 == Piece::T).is_none_or(|m| m.1 == 2 && m.2 == Spin::Full) });
    scenes.push(Scene { name: "T字の形に T を入れて1列だけ消さない", me: "..#......./###...#.##/####.#####/########.#/.#########/.#########/.#########", opp: "...##.#.../...##.####/..########/..########/#.########/#######.##", hold: 'T', queue: "SZJLIS", ren: 0, b2b: true, open: false, ok: |p, _| p[0].1 == 0 && p[0].0 != Piece::T });
    scenes.push(Scene { name: "低い時に消すだけの REN を始めない(C4W 用の重み)", me: "##.....###/####...###/#####..###/########.#/########.#/########.#", opp: "#....#####/###.######/###.######/########.#/########.#/########.#/########.#", hold: 'O', queue: "JSZILS", ren: 1, b2b: false, open: true, ok: |p, _| p[0].1 == 0 });
    scenes.push(Scene { name: "C4W の壁の右端の穴をふさがない", me: "........##/........##/.......###/##.#...###/#####..###", opp: "###..#..../###.##..../#####...#./######.###/######.###/######.###/#.########/#.########", hold: 'J', queue: "ZZIJLS", ren: 0, b2b: true, open: true, ok: |_, b| shape::side_holes(&b[1]) == 0 });
    scenes.push(Scene { name: "あと少しで TSD の溝を残して撃つ(412手目)", me: "#........./##......../##......../####...###/#####.####/#####.####/#####.####/########.#/#######.##/#######.##/#####.####/#####.####/#####.####", opp: "........##/######...#/#######.##/######..##", hold: 'Z', queue: "TJOLIZ", ren: 0, b2b: true, open: false, ok: |p, _| p.iter().any(|m| m.1 == 2 && m.2 == Spin::Full) });
    scenes.push(Scene { name: "TST の後の溝を S でふさがない(235手目)", me: "...####.##/....######/##.#######/####.#####/####.#####/#########./#########./#########.", opp: "....##...#/..#####.##/#######..#", hold: 'S', queue: "IZSTLS", ren: 1, b2b: true, open: false, ok: |p, _| p.iter().any(|m| m.1 == 2 && m.2 == Spin::Full) });
    scenes.push(Scene { name: "短い REN をつなぐために I で3列だけ消さない", me: ".....#..../....##..../###.####../#########./#########./#########./######.###/######.###/######.###", opp: ".....##.##/#.....####/##...#####/##...#####/##.#######/##.#######", hold: 'I', queue: "OITZJ", ren: 3, b2b: false, open: false, ok: |p, _| p[0].1 != 3 });
    scenes.push(Scene { name: "長い REN をまだ消せるうちに切らない", me: "##.....###/######.###/#######.##/#######.##/#######.##/###.######/######.###/######.###/.#########/######.###/#######.##/########.#/########.#/########.#", opp: "..##.....#/#####.#.##/#######.##/######.###/#####.####/#####.####/#.########/#.########/########.#/#####.####/######.###/######.###/######.###/######.###", hold: 'Z', queue: "IJSLZO", ren: 12, b2b: false, open: false, ok: |p, _| p[0].1 >= 1 });
    let rules = Rules::ppt2();
    for f in &files {
        let w: Weights = toml::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        println!("== {f}");
        let mut good = 0;
        for s in &scenes {
            let mut state = PlayerState::new(board(s.me));
            state.consecutive_clears = s.ren;
            state.back_to_back = s.b2b;
            let root = Root {
                state,
                hold: Piece::from_char(s.hold),
                queue: s.queue.chars().map(|c| Piece::from_char(c).unwrap()).collect(),
                opponent: (!s.opp.is_empty()).then(|| Opponent { board: board(s.opp), incoming: 0, gauge: 0, back_to_back: false }),
                c4w_open: s.open,
                ..Default::default()
            };
            let r = search(&root, &SearchOptions { width, max_depth: 6, speculate: false }, &w, &rules, &|| false).unwrap();
            let mut p = state;
            let mut boards = vec![p.board];
            let plan: Vec<(Piece, u32, Spin)> = r
                .plan
                .iter()
                .map(|m| {
                    let c = p.apply(&m.placement, &rules);
                    boards.push(p.board);
                    (m.placement.location.piece, c.lines, c.spin)
                })
                .collect();
            let ok = (s.ok)(&plan, &boards);
            good += ok as u32;
            if std::env::var("SHOW").is_ok_and(|k| s.name.contains(&k)) {
                for y in (0..22).rev() {
                    println!("    {}", boards.iter().map(|b| (0..10).map(|x| if b.cols[x] >> y & 1 == 1 { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>().join("  "));
                }
            }
            println!("  {} {}{} 読み筋 {}", if ok { "○" } else { "×" }, s.name, if s.b2b { " B2B" } else { "" }, plan.iter().map(|(p, l, sp)| format!("{p:?}{}{}", if *l > 0 { format!("消{l}") } else { String::new() }, if *sp == Spin::Full { "T" } else { "" })).collect::<Vec<_>>().join(" "));
        }
        println!("  {good}/{} 場面", scenes.len());
    }
}
