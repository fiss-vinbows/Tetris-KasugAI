//! TBP(Tetris Bot Protocol)互換の実行ファイル。Cold Clear 2(`cold-clear-2.exe`)と差し替えて使う。
//!
//! 標準入力で1行1メッセージの JSON を受け取り、標準出力へ1行1メッセージで返す。
//! - 起動直後に `info` を送る。`rules` には `ready` を返す
//! - `start` で局面を受け取ると、別スレッドで探索を始める。探索は幅を広げながら繰り返し、
//!   そのたびに最善手を更新する(操作している間の時間をそのまま思考時間に使える)
//! - `suggest` には、その時点の最善手を待たずに返す(まだ無ければ `moves` は空)
//! - `play`(指した手)と `new_piece`(新しく見えたミノ)で局面を進める
//!
//! TBP の拡張(Cold Clear 2 フォークと同じ): `suggestion` に読み筋 `plan`(1手目から最大5手)を付ける。
//! 独自の拡張: `suggestion` に `difficulty`(`moves` と同じ順の、操作の難しさ)を付ける。
//! 独自の拡張: `suggestion` に `aim`(狙い筋の文言。改行で2行まで。TBA の情報パネルの「狙い」に出す)を付ける。
//! 独自の拡張: `incoming` メッセージ(`{"type": "incoming", "garbage": [{"lines": 4, "delay": 1}, ...]}`)で
//! 自分への予告を受け取る。`start` にも同じ形の `incoming` を付けられる。Cold Clear 2 は知らないメッセージを
//! 無視するので、送る側は両方に同じものを送ってよい。
//! 独自の拡張: `battle` メッセージで、予告に加えて自分の攻撃ゲージと相手の情報を受け取る:
//! `{"type": "battle", "incoming": [{"lines": 4, "delay": 1}], "gauge": 0,
//!   "opponent": {"board": [[null, "G", ...], ...], "incoming": 2, "gauge": 0, "back_to_back": false}}`
//! (`board` は `start` と同じ形。`opponent` が無ければ相手を見ずに読む)
//!
//! 起動引数:
//! - `--config <ファイル>`: 評価の重み。`.json` は Cold Clear 2 の設定(`freestyle_weights`)、
//!   `.toml` はこのAIの重み。TBA は `config/cold_clear_beginner.json` を渡してくる。
//!   読めない・形式が違う・知らない項目がある重みは、理由を標準エラーに書いて終了する(終了コード 2)。
//!   以前は既定の重みで動き続けたため、別の重みで動いていることに気づけなかった
//! - `--opening <指定>`: 開幕に目指すもの。`random`・`td` などの名前か、「td+tsd+seed3+pco+no_mid_c4w」のように
//!   「+」でつないだ細かい指定(`OpeningChoice`)。`style=名前` を混ぜると、`--config` と同じフォルダの `styles.toml` で
//!   その名前の重みのファイルを引き、`--config` の代わりに読む(TBA の全自動の設定の「打ち方」。2026-11-14)
//! - `--max-width <数>`: 探索の幅の上限(既定 1024)
//! - `--no-opening`: 序盤の作戦(TD系テンプレか素の状態を対局ごとにランダムで選ぶ。設計書 8.10)を使わない
//! - `--speculate`: 見えているミノの先を1手予測して読む(計算が6〜7割増える。同じ幅では勝率57%で
//!   はっきりした差が出なかったので既定では使わない。設計書 8.4)。重みのファイルの `speculate = true` でも同じ
//! - `--threads <数>`: 1局面の読みを分担するスレッドの数(既定 1)。選ぶ手は変わらず、同じ時間で深く広く読める(2026-12-24)

use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use serde_json::{json, Value};
use tetrisai_core::{Board, Piece, Placement, PlayerState, Rules};
use tetrisai_engine::{
    search, IncomingGarbage, OpeningMode, OpeningTracker, Opponent, Root, SearchOptions, SearchResult, StrategyTracker, Weights,
};

const MAX_CANDIDATES: usize = 5;

struct Best {
    result: SearchResult,
    /// この局面で評価した局面の数の合計(探索を繰り返した分を含む)
    nodes: u64,
    nps: f64,
    width: usize,
    /// 狙い筋の文言(TBP の拡張 `aim`。TBA の情報パネルの「狙い」に出す)
    aim: String,
    /// C4W で続けて消せる回数の見込み(今続いている分を含む。TBP の拡張 `c4w_ren` には `ren_count` で REN 数にして送る。2026-11-05)
    c4w_ren: u32,
    /// Downstack(掘り)で続けて消せる回数の見込み(送る時は `ren_count` で REN 数にする)と、見えているミノをすべて使って消し切れたか(2026-11-07)
    downstack_ren: (u32, bool),
    /// 情報パネルの「最大REN」に出す、続けて消せる回数(REN をつなげる意思が無ければ 0。`aim::ren_target`。2026-11-15)
    ren_target: u32,
    /// `ren_target` を数え直すための局面と読み筋(Downstack を数えた後に更新する)
    root: Root,
}

#[derive(Default)]
struct Shared {
    /// 局面が変わるたびに増やす番号。探索スレッドはこれで古い探索をやめる
    generation: u64,
    /// 探索スレッドが最後に取りかかった番号
    worked: u64,
    root: Option<Root>,
    /// 操作ミノがまだ無い `start`(最初の `new_piece` を待つ)
    pending_start: bool,
    best: Option<Best>,
    /// 新しい NEXT が届いた時に残した最善手の幅。これより狭い探索の結果では置き換えない(0 なら、いつでも置き換える)
    kept_width: usize,
}

struct Bot {
    shared: Mutex<Shared>,
    wake: Condvar,
    generation: AtomicU64,
}

impl Bot {
    /// 局面を変えたあとに呼ぶ。探索スレッドに知らせる。
    fn bump(&self, shared: &mut Shared) {
        shared.kept_width = 0;
        self.notify(shared);
    }

    /// 盤面も操作ミノも同じまま、先のミノだけが増えたあとに呼ぶ。同じ幅まで読み直すまでは、それまでの最善手を残す。
    /// 【2026-12-23・実機】全自動はミノが出た瞬間に NEXT を伝え、数ミリ秒後に手を聞く。前は、出現を待つ約0.1秒で幅128まで読んだ手が、
    /// 読み直しの最初の幅8の手に置き換わっていた(5ミリ秒後に聞くと93%が幅8、3手に1手は違う手)
    fn bump_keeping_best(&self, shared: &mut Shared) {
        shared.kept_width = shared.best.as_ref().map_or(0, |b| b.width);
        self.notify(shared);
    }

    fn notify(&self, shared: &mut Shared) {
        shared.generation += 1;
        self.generation.store(shared.generation, Ordering::SeqCst);
        self.wake.notify_all();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // 【2026-11-14・ユーザー「全自動モードにおいて目指すものの設定を詳細に切り替えられるようにしたい」】
    // 打ち方(style=名前)があれば、styles.toml で引いた重みを --config の代わりに読む
    let (opening_spec, style) = arg_value(&args, "--opening").map_or((None, None), |s| {
        let (rest, style) = tetrisai_engine::split_style(s);
        (Some(rest), style)
    });
    let config = match &style {
        Some(name) => Some(style_weights(arg_value(&args, "--config"), name).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(2);
        })),
        None => arg_value(&args, "--config").map(String::from),
    };
    let weights = load_weights(config.as_deref()).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let max_width: usize = arg_value(&args, "--max-width").and_then(|s| s.parse().ok()).unwrap_or(1024);
    let speculate = args.iter().any(|a| a == "--speculate");
    let threads: usize = arg_value(&args, "--threads").and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
    if threads > 1 {
        match rayon::ThreadPoolBuilder::new().num_threads(threads).build_global() {
            Ok(()) => tetrisai_engine::set_search_threads(threads),
            Err(e) => eprintln!("読みを分担するスレッドを作れないので、1つで読みます: {e}"),
        }
    }
    let rules = Rules::ppt2();
    // 【2026-11-01・ユーザー】序盤は TD系テンプレか素の状態をランダムで選ぶ(空の盤面を受け取るたびに選び直す)
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    // 【2026-11-05・ユーザー】全自動の設定で開幕に目指すものを選ぶ(--opening default|random|td|tsd|seed3|pco)
    // 【2026-11-09】pco: 開幕パフェ(見込みが低ければ TDテンプレか開幕TSD。C4W の相手が REN を始める前に10行届ける)
    let mode = match opening_spec.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => OpeningMode::parse(s).unwrap_or_else(|| {
            eprintln!("--opening の値が分かりません: {s}");
            std::process::exit(1);
        }),
        None => OpeningMode::default(),
    };
    let mut opening = (!args.iter().any(|a| a == "--no-opening")).then(|| {
        OpeningTracker::with_mode(seed, mode)
            .with_after_pc(weights.after_pc_seed, weights.after_pc_no_rival)
            .with_attacked_well(weights.td_attacked_well, weights.td_attacked_clears)
            .with_after_pc_vs_c4w(weights.after_pc_vs_c4w_plain)
            .with_pc_check(weights.td_pc_check)
            .with_td_pick(weights.td_pick)
            .with_free_pc(weights.td_free_pc)
            .with_c4w_mid(weights.c4w_mid_height)
            .with_c4w_mid_opponent(weights.c4w_mid_opponent)
            .with_c4w_odd_only(weights.c4w_odd_only)
    });
    let mut bag_counter = BagCounter::default();
    let observe = |opening: &mut Option<OpeningTracker>, root: &mut Root| {
        if let Some(tracker) = opening.as_mut() {
            root.opening = tracker.observe(root, &rules);
            root.opening_well = tracker.well_now();
            root.no_c4w = tracker.avoids_c4w_now();
            root.c4w_open = tracker.c4w_open_now();
        }
    };
    // 【2026-11-13・ユーザー「C4Wを禁止するモードを設けたい」】C4W を使わないモード(--opening ban_c4w)では、
    // 相手の C4W に「C4W で対抗」せず「早撃ち」で答える
    // 【2026-11-14・ユーザー「間に合わない場合は火力をため込んで相殺して迎え撃つ方針を考えたい」】迎え撃ちの重み一式([counter])が
    // あれば、早撃ちの代わりに迎え撃ちにする
    let name = engine_name(&weights); // TBP の info で名乗る名前(重みは探索のスレッドへ移すので先に作る)
    let has_counter = weights.counter.is_some();
    // 【2026-11-14・ユーザー「C4Wにおいて相手より5RENの差…がついていると押し切られるので別な方針で迎撃してください」】
    // 相手の REN がこちらより rival_ren_gap 以上多ければ、C4W で張り合わずに迎え撃つ(相手の REN は盤面の変わり方から数える)
    let rival_ren_gap = weights.rival_ren_gap;
    let ban_rival = |opening: &Option<OpeningTracker>, root: &mut Root, their_ren: u32| {
        root.strategy = root.strategy.with_ren_gap(root.state.consecutive_clears, their_ren, rival_ren_gap);
        // 【2026-11-14・ユーザー「相手が開幕C4Wの時はTDパフェの後は必ず迎撃としたい」】
        if opening.as_ref().is_some_and(|t| t.force_counter()) {
            root.strategy = tetrisai_engine::Strategy::Rush;
        }
        if opening.as_ref().is_some_and(|t| t.bans_c4w()) && root.strategy == tetrisai_engine::Strategy::C4WRival {
            root.strategy = tetrisai_engine::Strategy::Rush;
        }
        root.strategy = root.strategy.with_counter(has_counter);
    };
    // 【2026-11-03・ユーザー】作戦層: 相手の盤面(battle で受け取る。全自動だけ)を見て、C4W で対抗するか早撃ちするかを選ぶ
    let (c4w_response, pivot_opening_rows) = (weights.c4w_response, weights.pivot_opening_rows);
    let mut strategy = StrategyTracker::default();
    let mut opponent_ren = tetrisai_engine::OpponentRenTracker::default();
    let mut their_ren = 0u32;

    let bot = Arc::new(Bot { shared: Mutex::new(Shared::default()), wake: Condvar::new(), generation: AtomicU64::new(0) });
    {
        let bot = bot.clone();
        let rules = rules.clone();
        std::thread::spawn(move || worker(&bot, &weights, &rules, max_width, speculate));
    }

    let stdout = io::stdout();
    let send = |msg: Value| {
        let mut out = stdout.lock();
        writeln!(out, "{msg}").ok();
        out.flush().ok();
    };
    send(json!({
        "type": "info",
        // 【2026-12-13・ユーザー「ネームプレートについて KasugAIの後ろに_コードネーム名としたい」】重みにコードネームがあれば
        // 「KasugAI_Rydia」のように名乗る(UED はこの名前をネームプレートに出す)
        "name": name,
        "version": env!("CARGO_PKG_VERSION"),
        "author": "fiss-vinbows",
        "features": [],
    }));

    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("JSON を読めない: {e}: {line}");
                continue;
            }
        };
        match msg["type"].as_str().unwrap_or("") {
            "rules" => send(json!({"type": "ready"})),
            "start" => match parse_start(&msg) {
                Some(mut root) => {
                    // TBA は袋の残り(randomizer.bag_state)を送らないので、見えたミノの数から数える(2026-11-09)
                    if msg["randomizer"]["bag_state"].is_null() {
                        root.bag = bag_counter.on_start(&root);
                    }
                    observe(&mut opening, &mut root);
                    root.strategy = strategy.current();
                    // テンプレでパフェまで撃った後は「C4W で対抗」を使わない(2026-11-09)
                    // 【2026-11-10】速攻の相手(テンプレの途中で攻撃された)には、TSD の後 C4W に移る
                    if opening.as_ref().is_some_and(|t| t.force_rival()) && root.strategy == tetrisai_engine::Strategy::Normal {
                        root.strategy = tetrisai_engine::Strategy::C4WRival;
                    }
                    if opening.as_ref().is_some_and(|t| t.suppress_rival()) && root.strategy != tetrisai_engine::Strategy::Normal {
                        root.strategy = tetrisai_engine::Strategy::Normal;
                    }
                    ban_rival(&opening, &mut root, their_ren);
                    let mut s = bot.shared.lock().unwrap();
                    s.pending_start = root.queue.is_empty();
                    s.root = Some(root);
                    s.best = None;
                    bot.bump(&mut s);
                }
                None => eprintln!("start を読めない: {line}"),
            },
            "new_piece" => match msg["piece"].as_str().and_then(parse_piece) {
                Some(piece) => {
                    bag_counter.seen.push(piece);
                    let mut s = bot.shared.lock().unwrap();
                    if let Some(root) = s.root.as_mut() {
                        root.push_piece(piece);
                        observe(&mut opening, root);
                        let now = root.clone();
                        s.pending_start = false;
                        // 【2026-12-24】来うるミノごとに用意しておいた答え(`Weights::next_table`)があれば、読み直しを待たずに切り替える
                        if let Some(best) = s.best.as_mut() {
                            if best.result.apply_next(piece) {
                                best.aim = tetrisai_engine::aim::describe(&now, &best.result.plan, &rules);
                                best.ren_target = tetrisai_engine::aim::ren_target(&now, &best.result.plan, &rules, best.downstack_ren.0);
                                best.root = now;
                            }
                        }
                        // それまでの最善手は同じ局面のものなので、同じ幅まで読み直すまで残しておく
                        bot.bump_keeping_best(&mut s);
                    }
                }
                None => eprintln!("new_piece を読めない: {line}"),
            },
            "play" => match serde_json::from_value::<Placement>(msg["move"].clone()) {
                Ok(placement) => {
                    let mut s = bot.shared.lock().unwrap();
                    if let Some(root) = s.root.as_mut() {
                        if !root.play(&placement, &rules) {
                            eprintln!("play の手のミノが操作ミノ・HOLD のどちらでもない: {line}");
                        }
                        observe(&mut opening, root);
                    }
                    s.best = None;
                    bot.bump(&mut s);
                }
                Err(e) => eprintln!("play を読めない: {e}: {line}"),
            },
            "incoming" => {
                let mut s = bot.shared.lock().unwrap();
                if let Some(root) = s.root.as_mut() {
                    root.incoming = parse_incoming(&msg["garbage"]);
                    // それまでの最善手は同じ盤面のものなので残しておく(新しい探索で置き換わる)
                    bot.bump(&mut s);
                }
            }
            "battle" => {
                let mut s = bot.shared.lock().unwrap();
                if let Some(root) = s.root.as_mut() {
                    root.incoming = parse_incoming(&msg["incoming"]);
                    root.gauge = msg["gauge"].as_u64().unwrap_or(0) as u32;
                    root.opponent = parse_opponent(&msg["opponent"]);
                    if let Some(o) = root.opponent.as_ref() {
                        their_ren = opponent_ren.observe(&o.board);
                        if let Some(tracker) = opening.as_mut() {
                            tracker.note_opponent(&o.board);
                            tracker.note_parity(root);
                            root.no_c4w = tracker.avoids_c4w_now();
                            root.c4w_open = tracker.c4w_open_now();
                        }
                    }
                    root.strategy = strategy
                        .observe(&root.state.board, root.opponent.as_ref().map(|o| &o.board))
                        .forced(c4w_response);
                    // 【2026-11-10】速攻の相手(テンプレの途中で攻撃された)には、TSD の後 C4W に移る
                    if opening.as_ref().is_some_and(|t| t.force_rival()) && root.strategy == tetrisai_engine::Strategy::Normal {
                        root.strategy = tetrisai_engine::Strategy::C4WRival;
                    }
                    if opening.as_ref().is_some_and(|t| t.suppress_rival()) && root.strategy != tetrisai_engine::Strategy::Normal {
                        root.strategy = tetrisai_engine::Strategy::Normal;
                    }
                    ban_rival(&opening, root, their_ren);
                    // 【2026-11-07・ユーザー「相手の C4W になすすべなく負ける」】相手の C4W が育ってきたら序盤を切り上げて対抗する
                    if let (Some(tracker), Some(o)) = (opening.as_mut(), root.opponent.as_ref()) {
                        if tracker.pivot_if_opponent_c4w(&o.board, pivot_opening_rows) {
                            root.opening = tetrisai_engine::Opening::None;
                        }
                    }
                    bot.bump(&mut s);
                }
            }
            "suggest" => {
                let s = bot.shared.lock().unwrap();
                send(suggestion(s.best.as_ref()));
            }
            "stop" => {
                let mut s = bot.shared.lock().unwrap();
                s.root = None;
                s.best = None;
                bot.bump(&mut s);
            }
            "quit" => break,
            _ => {} // 知らないメッセージは無視する(TBP の約束)
        }
    }
}

/// 探索スレッド: 局面が変わるたびに、幅を広げながら探索を繰り返す。
fn worker(bot: &Bot, weights: &Weights, rules: &Rules, max_width: usize, speculate: bool) {
    loop {
        let (root, generation) = {
            let mut s = bot.shared.lock().unwrap();
            while s.worked == s.generation || s.root.is_none() || s.pending_start {
                s.worked = s.generation;
                s = bot.wake.wait(s).unwrap();
            }
            s.worked = s.generation;
            (s.root.clone().unwrap(), s.generation)
        };
        let cancelled = || bot.generation.load(Ordering::SeqCst) != generation;
        let started = Instant::now();
        let mut nodes = 0u64;
        // 最初の手を遅らせないように、一番狭い探索の後で数える
        let mut downstack_ren = (0, false);
        let mut width = 8;
        while width <= max_width {
            let options = SearchOptions { width, max_depth: 6, speculate };
            let Some(result) = search(&root, &options, weights, rules, &cancelled) else { break };
            nodes += result.nodes;
            let nps = nodes as f64 / started.elapsed().as_secs_f64().max(1e-9);
            let mut s = bot.shared.lock().unwrap();
            if s.generation != generation {
                break;
            }
            let aim = tetrisai_engine::aim::describe(&root, &result.plan, rules);
            // 【2026-11-15・ユーザー「掘りRENの領域も予測RENに含めて」】中あけと種の下の、REN を続けて掘れる行も数える
            let board = &root.state.board;
            let well = tetrisai_engine::shape::ren_rows(board);
            let rows = if well > 0 { well + tetrisai_engine::shape::c4w_dig_rows(board) } else { 0 };
            let c4w_ren = if rows > 0 { root.state.consecutive_clears + rows } else { 0 };
            let ren_target = tetrisai_engine::aim::ren_target(&root, &result.plan, rules, downstack_ren.0);
            if width >= s.kept_width {
                s.best = Some(Best { result, nodes, nps, width, aim, c4w_ren, downstack_ren, ren_target, root: root.clone() });
            }
            drop(s);
            if width == 8 {
                downstack_ren = tetrisai_engine::aim::downstack_ren(&root, rules);
                // 【2026-11-15】見えているミノで続けられる回数を、次の探索を待たずに最大REN へ入れる(1手ごとに更新するため)
                let mut s = bot.shared.lock().unwrap();
                if s.generation == generation {
                    if let Some(best) = s.best.as_mut() {
                        best.downstack_ren = downstack_ren;
                        best.ren_target = tetrisai_engine::aim::ren_target(&best.root, &best.result.plan, rules, downstack_ren.0);
                    }
                }
            }
            width *= 2;
        }
    }
}

fn suggestion(best: Option<&Best>) -> Value {
    let Some(best) = best else {
        return json!({"type": "suggestion", "moves": [], "plan": [], "move_info": {"nodes": 0, "nps": 0.0, "extra": ""}});
    };
    let r = &best.result;
    let candidates: Vec<_> = r.candidates.iter().take(MAX_CANDIDATES).collect();
    json!({
        "type": "suggestion",
        "moves": candidates.iter().map(|c| c.mv.placement).collect::<Vec<_>>(),
        "plan": r.plan.iter().map(|m| m.placement).collect::<Vec<_>>(),
        "move_info": {
            "nodes": best.nodes,
            "nps": best.nps,
            "extra": format!("width={} depth={}", best.width, r.depth),
        },
        // 【2026-11-01・ユーザー】狙い筋(TBA の情報パネルの「狙い」)。改行で2行まで
        "aim": best.aim,
        // 【2026-11-08・ユーザー「REN 見込みが1つずれている。最初は0から」】続けて消す回数ではなく REN 数(最初の消去は 0REN)を送る
        "c4w_ren": ren_count(best.c4w_ren),
        "downstack_ren": ren_count(best.downstack_ren.0),
        "downstack_ren_open": best.downstack_ren.1,
        // 【2026-11-15・ユーザー「最大RENの表示は明確にRENをつなげる意思があるときだけ」】情報パネルの「最大REN」(0 なら出さない)
        "ren_target": ren_count(best.ren_target),
        "difficulty": candidates.iter().map(|c| json!({
            "soft_drop_sections": c.mv.soft_drop_sections,
            "mid_air_stops": c.mv.mid_air_stops,
        })).collect::<Vec<_>>(),
    })
}

fn parse_piece(s: &str) -> Option<Piece> {
    let mut chars = s.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Piece::from_char(c)
}

/// TBP の `start` を局面にする。盤面は y=0(最下段)から順の行の配列。
/// TBP の盤面(y=0(最下段)から順の行の配列)を読む。
fn parse_board(v: &Value) -> Option<Board> {
    let mut board = Board::new();
    for (y, row) in v.as_array()?.iter().enumerate().take(tetrisai_core::board::HEIGHT) {
        for (x, cell) in row.as_array()?.iter().enumerate().take(tetrisai_core::board::WIDTH) {
            if !cell.is_null() {
                board.cols[x] |= 1 << y;
            }
        }
    }
    // ライン消去の演出中に読み取った盤面などで、そろった行が残っていることがある
    board.clear_full_lines();
    Some(board)
}

/// `battle` の `opponent` を読む。無ければ None。
fn parse_opponent(v: &Value) -> Option<Opponent> {
    Some(Opponent {
        board: parse_board(&v["board"])?,
        incoming: v["incoming"].as_u64().unwrap_or(0) as u32,
        gauge: v["gauge"].as_u64().unwrap_or(0) as u32,
        back_to_back: v["back_to_back"].as_bool().unwrap_or(false),
    })
}

/// 対局の始めから見えたミノの並びで、袋(7種1巡)の残りを数える(2026-11-09)。
/// TBA は TBP の randomizer.bag_state を送らないので、袋の残りが分からず、開幕パフェの見込みや先読みが不正確になっていた。
#[derive(Default)]
struct BagCounter {
    /// 対局の始めから見えたミノ(NEXT に出た順)
    seen: Vec<Piece>,
}

impl BagCounter {
    /// start を受け取った時。対局の始め(空の盤面・HOLD なし・NEXT がすべて違うミノ)なら数え直す。
    /// 返り値は NEXT の最後のミノの後で今の袋に残っているミノ(分からなければ空)。
    fn on_start(&mut self, root: &Root) -> Vec<Piece> {
        let fresh_bag = {
            let first: Vec<Piece> = root.queue.iter().take(7).copied().collect();
            (1..first.len()).all(|i| !first[..i].contains(&first[i]))
        };
        if root.state.board.is_empty() && root.hold.is_none() && fresh_bag {
            self.seen = root.queue.clone();
        } else {
            self.catch_up(&root.queue);
        }
        self.bag()
    }

    /// 対局の途中の start(TBA の考え直し)で、new_piece で受け取っていないミノが NEXT に見えていれば足す(2026-11-09)。
    /// 見えたミノの末尾と NEXT の頭が3個以上重なる所で合わせる(合わなければそのまま)。
    fn catch_up(&mut self, queue: &[Piece]) {
        let n = self.seen.len();
        for m in (3..=queue.len().min(n)).rev() {
            if self.seen[n - m..] == queue[..m] {
                self.seen.extend_from_slice(&queue[m..]);
                return;
            }
        }
    }

    fn bag(&self) -> Vec<Piece> {
        let k = self.seen.len() % 7;
        let recent = &self.seen[self.seen.len() - k..];
        // 今の袋で見えたミノに重なりがあれば、数え方が合っていない
        if (1..recent.len()).any(|i| recent[..i].contains(&recent[i])) {
            return Vec::new();
        }
        if k == 0 {
            return Vec::new();
        }
        Piece::ALL.iter().copied().filter(|p| !recent.contains(p)).collect()
    }
}

fn parse_start(msg: &Value) -> Option<Root> {
    let board = parse_board(&msg["board"])?;
    let queue = msg["queue"].as_array()?.iter().map(|p| p.as_str().and_then(parse_piece)).collect::<Option<Vec<_>>>()?;
    let hold = match &msg["hold"] {
        Value::Null => None,
        v => Some(v.as_str().and_then(parse_piece)?),
    };
    let combo = msg["combo"].as_u64().unwrap_or(0) as u32;
    let back_to_back = msg["back_to_back"].as_bool().unwrap_or(false);
    let state = PlayerState { board, back_to_back, consecutive_clears: combo };
    // 7種1巡の残り(TBP の randomizer.bag_state)。無ければ空(7種どれでも来うる)
    let bag = msg["randomizer"]["bag_state"]
        .as_array()
        .map(|a| a.iter().filter_map(|p| p.as_str().and_then(parse_piece)).collect())
        .unwrap_or_default();
    Some(Root { state, hold, queue, incoming: parse_incoming(&msg["incoming"]), bag, ..Default::default() })
}

/// 予告の配列(`[{"lines": 4, "delay": 1}, ...]`)を読む。無い・読めない要素は無視する。
fn parse_incoming(v: &Value) -> Vec<IncomingGarbage> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| {
                    let lines = g["lines"].as_u64()? as u32;
                    let delay = g["delay"].as_u64().unwrap_or(0) as u32;
                    Some(IncomingGarbage { lines, delay })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 続けて消す回数を REN 数にする(1回目の消去は 0REN、2回続けて 1REN)。
fn ren_count(clears: u32) -> u32 {
    clears.saturating_sub(1)
}

fn arg_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|s| s.as_str())
}

/// TBP の info で名乗る名前。重みにコードネームがあれば「KasugAI_コードネーム」
fn engine_name(weights: &Weights) -> String {
    if weights.codename.is_empty() { "KasugAI".to_string() } else { format!("KasugAI_{}", weights.codename) }
}

/// 打ち方の名前(`--opening` の `style=名前`)から、重みのファイルの場所を引く(2026-11-14)。
/// `--config` と同じフォルダの `styles.toml`(「名前 = "ファイル名"」)を読む。知らない名前・読めない時はエラー。
fn style_weights(config: Option<&str>, name: &str) -> Result<String, String> {
    let config = config.ok_or_else(|| format!("打ち方 {name} を選ぶには --config で重みのフォルダを渡してください"))?;
    let dir = Path::new(config).parent().unwrap_or(Path::new("."));
    let path = dir.join("styles.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("打ち方の表を読めません: {}: {e}", path.display()))?;
    let table: std::collections::HashMap<String, String> =
        toml::from_str(&text).map_err(|e| format!("打ち方の表の形式が違います: {}: {e}", path.display()))?;
    let file = table.get(name).ok_or_else(|| format!("打ち方 {name} が {} にありません", path.display()))?;
    Ok(dir.join(file).to_string_lossy().into_owned())
}

/// 評価の重みを読む。指定が無ければ既定値。
///
/// 【2026-11-01・ユーザーの指示】読めない・形式が違う・知らない項目がある重みはエラーにする(呼び出し側で終了する)。
/// 以前は既定値で動き続けたため、TBA から見ると別の重みで動いていることに気づけなかった。
fn load_weights(path: Option<&str>) -> Result<Weights, String> {
    let Some(path) = path else { return Ok(Weights::default()) };
    let text = std::fs::read_to_string(path).map_err(|e| format!("重みのファイルを読めません: {path}: {e}"))?;
    let parsed = if Path::new(path).extension().is_some_and(|e| e == "json") {
        serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()).and_then(|v| {
            // Cold Clear 2 の設定ファイルなら freestyle_weights の中が重み
            let w = if v.get("freestyle_weights").is_some() { v["freestyle_weights"].clone() } else { v };
            serde_json::from_value::<Weights>(w).map_err(|e| e.to_string())
        })
    } else {
        toml::from_str::<Weights>(&text).map_err(|e| e.to_string())
    };
    parsed.map_err(|e| {
        format!("重みのファイルの形式が違うか、この実行ファイルが知らない項目があります(古い実行ファイルなら作り直してください): {path}: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 最初の消去は0REN() {
        assert_eq!(ren_count(0), 0, "消せない");
        assert_eq!(ren_count(1), 0, "1回だけ消す");
        assert_eq!(ren_count(2), 1);
        assert_eq!(ren_count(8), 7, "8行の C4W を撃ち切ると 7REN");
    }

    #[test]
    fn 新しいnextが届いても深く読んだ手を浅い手で上書きしない() {
        let bot = Arc::new(Bot { shared: Mutex::new(Shared::default()), wake: Condvar::new(), generation: AtomicU64::new(0) });
        {
            let bot = bot.clone();
            std::thread::spawn(move || worker(&bot, &Weights::default(), &Rules::ppt2(), 32, false));
        }
        let wait_for = |width: usize, generation: u64| loop {
            let s = bot.shared.lock().unwrap();
            // 途中で浅い手に置き換わっていないかも、待つ間ずっと見る
            let now = s.best.as_ref().map_or(0, |b| b.width);
            let nexts = s.best.as_ref().map_or(0, |b| b.root.queue.len());
            if generation > 1 {
                assert!(now >= 32, "幅 {now} の手に置き換わった");
            }
            if now >= width && nexts as u64 >= 4 + generation {
                break;
            }
            drop(s);
            std::thread::yield_now();
        };
        {
            let mut s = bot.shared.lock().unwrap();
            s.root = parse_start(&json!({"board": [], "queue": ["T", "I", "O", "L", "J"], "hold": null, "combo": 0, "back_to_back": false}));
            bot.bump(&mut s);
        }
        wait_for(32, 1);
        {
            let mut s = bot.shared.lock().unwrap();
            s.root.as_mut().unwrap().push_piece(Piece::S);
            bot.bump_keeping_best(&mut s);
        }
        wait_for(32, 2); // 同じ幅まで読み直したら、新しい NEXT を入れた手に替わる
        let mut s = bot.shared.lock().unwrap();
        bot.bump(&mut s);
        assert_eq!(s.kept_width, 0, "予告などが変わった時は、すぐ置き換える");
    }

    #[test]
    fn startを読める() {
        let mut rows = vec![vec![Value::Null; 10]; 40];
        rows[0][0] = json!("G");
        let msg = json!({"type": "start", "board": rows, "queue": ["T", "I"], "hold": "O", "combo": 2, "back_to_back": true});
        let root = parse_start(&msg).unwrap();
        assert!(root.state.board.occupied((0, 0)));
        assert_eq!(root.queue, vec![Piece::T, Piece::I]);
        assert_eq!(root.hold, Some(Piece::O));
        assert_eq!(root.state.consecutive_clears, 2);
        assert!(root.state.back_to_back);
    }

    #[test]
    fn battleの相手の情報を読める() {
        let mut rows = vec![vec![Value::Null; 10]; 40];
        rows[0][3] = json!("G");
        let opp = parse_opponent(&json!({"board": rows, "incoming": 2, "gauge": 3, "back_to_back": true})).unwrap();
        assert!(opp.board.occupied((3, 0)));
        assert_eq!((opp.incoming, opp.gauge, opp.back_to_back), (2, 3, true));
        assert!(parse_opponent(&Value::Null).is_none());
    }

    #[test]
    fn holdを使う手でキューが進む() {
        let rules = Rules::ppt2();
        let mut root = Root { queue: vec![Piece::T, Piece::I, Piece::O], ..Default::default() };
        let placement: Placement =
            serde_json::from_value(json!({"location": {"type": "I", "orientation": "north", "x": 4, "y": 0}, "spin": "none"}))
                .unwrap();
        assert!(root.play(&placement, &rules));
        assert_eq!(root.hold, Some(Piece::T));
        assert_eq!(root.queue, vec![Piece::O]);
    }

    #[test]
    fn cc2の設定ファイルを読める() {
        let dir = std::env::temp_dir().join("tetrisai-bot-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cc2.json");
        std::fs::write(&path, r#"{"freestyle_weights": {"holes": -3.0}, "freestyle_exploitation": 0.69}"#).unwrap();
        let w = load_weights(path.to_str()).unwrap();
        assert_eq!(w.holes, -3.0);
        assert_eq!(w.height, Weights::default().height);
    }

    #[test]
    fn 重みに問題があれば既定値で動かさずエラーにする() {
        let dir = std::env::temp_dir().join("tetrisai-bot-test");
        std::fs::create_dir_all(&dir).unwrap();
        // 知らない項目(古い実行ファイル・書き間違い)
        let unknown = dir.join("unknown.toml");
        std::fs::write(&unknown, "holes = -1.0\ncenter_well_rowz = 3.0\n").unwrap();
        let err = load_weights(unknown.to_str()).unwrap_err();
        assert!(err.contains("center_well_rowz"), "{err}");
        // 形式が違う・ファイルが無い
        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "holes = \n").unwrap();
        assert!(load_weights(broken.to_str()).is_err());
        assert!(load_weights(dir.join("no-such.toml").to_str()).is_err());
        // 指定が無ければ既定値
        assert_eq!(load_weights(None).unwrap(), Weights::default());
    }

    #[test]
    fn 打ち方の名前から重みのファイルを引く() {
        // 【2026-11-14・ユーザー「全自動モードにおいて目指すものの設定を詳細に切り替えられるようにしたい」】
        let dir = std::env::temp_dir().join("tetrisai-bot-test-style");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("styles.toml"), "standard = \"a.toml\"\nb2b = \"b.toml\"\n").unwrap();
        let config = dir.join("a.toml");
        let got = style_weights(config.to_str(), "b2b").unwrap();
        assert_eq!(Path::new(&got), dir.join("b.toml"));
        assert!(style_weights(config.to_str(), "nanika").unwrap_err().contains("nanika"));
        assert!(style_weights(None, "b2b").is_err(), "--config が無ければフォルダが分からない");
        // 実際の表: どの打ち方も、読める重みのファイルを指している
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/weights/run16.toml");
        for name in ["standard", "b2b"] {
            let path = style_weights(real.to_str(), name).unwrap();
            load_weights(Some(&path)).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }

    #[test]
    fn コードネームのある重みはkasugai_コードネームと名乗る() {
        // 【2026-12-13・ユーザー「KasugAI_Rydia のようにしたい」】ネームプレートに出る名前
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/weights/run16.toml");
        for (style, name) in [
            ("standard", "KasugAI"),
            ("b2b", "KasugAI"),
            ("rydia", "KasugAI_Rydia"),
            ("kain", "KasugAI_Kain"),
            ("rocbouquet", "KasugAI_Rocbouquet"),
            ("edge", "KasugAI_Edge"),
            ("noel", "KasugAI_Noel"),
            ("birds", "KasugAI_Birds"),
            ("garruk", "KasugAI_Garruk"),
            ("fenrir", "KasugAI_Fenrir"),
        ] {
            let path = style_weights(real.to_str(), style).unwrap();
            let w = load_weights(Some(&path)).unwrap_or_else(|e| panic!("{style}: {e}"));
            assert_eq!(engine_name(&w), name, "{style}");
        }
        assert_eq!(engine_name(&Weights::default()), "KasugAI");
    }

    #[test]
    fn 袋の残りを見えたミノの数から数える() {
        use Piece::*;
        let mut c = BagCounter::default();
        // 対局の始め: NEXT に6種見えている → 残りは見えていない1種
        let root = Root { queue: vec![I, O, T, L, J, S], ..Default::default() };
        assert_eq!(c.on_start(&root), vec![Z]);
        // 7種目と次の袋の1つ目が見えた → 次の袋の残りは6種
        c.seen.push(Z);
        c.seen.push(T);
        assert_eq!(c.bag(), vec![I, O, L, J, S, Z]);
        // 対局の途中の start(おじゃまで盤面が変わった)では数え直さない
        let mid = Root { state: PlayerState { board: Board::from_rows(&["#########."]), ..Default::default() }, queue: vec![O, T, L, J, S, Z], ..Default::default() };
        assert_eq!(c.on_start(&mid), vec![I, O, L, J, S, Z]);
        // 途中の start で、new_piece で受け取っていない I・O が NEXT に見えていれば足す
        let later = Root { state: mid.state.clone(), queue: vec![S, Z, T, I, O], ..Default::default() };
        assert_eq!(c.on_start(&later), vec![L, J, S, Z]);
        assert_eq!(c.seen.len(), 10);
    }
}
