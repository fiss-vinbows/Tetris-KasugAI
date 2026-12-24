//! 1局の進行: 両者が同時に1手ずつ置く。
//!
//! 毎手、両方の bot に同じ時間だけ考えさせてから最善手を聞き、同時に置く。生まれた攻撃は
//! 置いた後で相手の予告に入る(同じ手番の攻撃は、互いに次の手番以降に効く)。
//! bot には、おじゃまがせり上がった後だけ `start` で局面を渡し直し、それ以外は `play`/`new_piece` で
//! 探索を引き継がせる(Cold Clear 2 は探索木を引き継ぐほど強くなるため、毎手 start すると不利になる)。

use std::collections::VecDeque;
use std::io;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tetrisai_core::{Piece, Placement, Rules};

use crate::agent::{Agent, BattleView};
use crate::battle::{Loss, Outcome, PieceSequence, Player, Seen, Stats};

#[derive(Clone, Debug)]
pub struct GameConfig {
    pub rules: Rules,
    /// 1手あたりの思考時間
    pub think: Duration,
    /// 0 でなければ、新しく見えたミノを手と一緒には伝えず、考える時間の後(ミノが出た時)に伝えて、この時間だけ待ってから手を聞く。
    /// 実機の全自動と同じ順番(2026-12-23。手を聞くのはミノが出てから中央値5ミリ秒後)。別スレッドで考え続ける bot だけ
    pub late_next: Duration,
    /// おじゃまがせり上がった後、せり上がった盤面で考えられる時間。実機の全自動は、次のミノを置く直前に盤面のずれに気づいて局面を
    /// 渡し直し、ふだんより短い時間だけ考えさせてから置く(2026-12-24 の実機: 中央値42ミリ秒。読みは約3分の1で、手もその分遅れる)。
    /// 0 なら再現しない(ほかの手と同じだけ考えられる)。timed で、別スレッドで考え続ける bot だけ
    pub rise_think: Duration,
    /// ラインを消した後の手を、消去の演出の途中(最後の NEXT が見える前)に決めて、見えた後も変えない側(A, B)。2026-12-24 までの
    /// 実機の全自動の動き(先行入力のために先に決めていた)。`late_next` が 0 でなく、別スレッドで考え続ける bot だけ
    pub decide_in_clear: [bool; 2],
    /// ラインを消した後の手の思考時間。実機では消去の演出(約0.7秒)の間も考えられる。0 なら `think` と同じ
    pub clear_think: Duration,
    /// 1人あたりの手数の上限(超えたら引き分け。`adjudicate` なら判定)
    pub max_pieces: u32,
    /// 手数の上限に達したら、危なさ(盤面の高さ + 残っている予告の行数)の小さいほうを勝ちにする。
    /// 自動調整で引き分けを減らすために使う(引き分けからは勝敗の手がかりが得られないため)
    pub adjudicate: bool,
    /// 実機の「壁に止められる」を再現する行数(`Player::block_margin`)。0 なら再現しない
    pub block_margin: u32,
    /// 手にかかる実機の時間を数え、遅れている側だけが置く(2026-11-07。ソフトドロップ・消去の演出が遅いことを再現する)
    pub timed: bool,
    /// timed のとき、手の時間を何%にするか(A, B)。人の相手の遅さを再現する(2026-11-09)
    pub time_pct: [u32; 2],
    /// 相手の攻撃と盤面を、いつの時点のもので見せるか(A, B)。timed の時だけ効く(2026-12-24)
    pub info: [InfoAt; 2],
    /// 途中の HOLD の見積もり(A, B。2026-12-05・ユーザー「Tスピンのソフトドロップ中に状況が変わったら HOLD で切り替える」)。
    /// 0: 使わない(手を決めた時に置く)。1: ソフトドロップの手は、固定の少し前(`MIDHOLD_REACT_MS`)まで置くのを待つだけ
    /// (2 と比べるための基準)。2: 待つ間に予告が増えたら、HOLD して別のミノを置くかを考え直す。timed の時だけ効く
    pub midhold: [u8; 2],
}

/// 相手の攻撃と盤面を、いつの時点のもので bot に見せるか(2026-12-24)。
///
/// 前のシミュレーターは、相手が手を決めた時に、まだ固定していない手の攻撃と盤面をもう見せていた(ソフトドロップの手では約0.5秒早い)。
/// 実機の全自動が知るのは相手が固定した後で、しかも bot に伝えるのは自分の手を固定した時(消した手の後は、演出の約0.7秒だけ古い)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InfoAt {
    /// 相手が決めた手を、固定する前から見せる(2026-12-24 より前のシミュレーター)
    #[default]
    Decided,
    /// 自分のミノが出た時(手を決める時)までに、相手が固定した手だけ
    Spawn,
    /// 自分の直前の手を固定した時までに、相手が固定した手だけ(全自動の今の作り)
    LastLock,
}

impl InfoAt {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "decided" => Some(Self::Decided),
            "spawn" => Some(Self::Spawn),
            "lock" => Some(Self::LastLock),
            _ => None,
        }
    }
}

/// ある手を固定した時の、相手から見える様子
struct Shown {
    /// 固定の時刻(ms)
    at: u32,
    seen: Seen,
    /// その後に、その側へ送られた攻撃(固定の時刻・行数)
    sent: Vec<(u32, u32)>,
}

/// 覚えておく手の数。消去の演出の間に相手が置けるのは3手ほど
const SHOWN_KEEP: usize = 8;

/// 時刻 `now` までに固定した手だけを見せる。
fn seen_at(shown: &VecDeque<Shown>, now: u32) -> Option<Seen> {
    let s = shown.iter().rev().find(|s| s.at <= now).or(shown.front())?;
    let mut seen = s.seen;
    seen.incoming += s.sent.iter().filter(|(at, _)| *at <= now).map(|(_, lines)| lines).sum::<u32>();
    Some(seen)
}

/// 途中の HOLD: 予告の変化に気づいて HOLD を押すまでの時間(メモリの読み取りとキー1回)。固定のこれだけ前までに増えた予告で考え直す
pub const MIDHOLD_REACT_MS: u32 = 50;

/// ソフトドロップで落としている途中の手(`GameConfig::midhold`)
struct Pending {
    placement: Placement,
    decided_at: u32,
    incoming: u32,
}

#[derive(Clone, Debug)]
pub struct GameResult {
    pub seed: u64,
    /// 勝った側(0 か 1)。引き分けは None
    pub winner: Option<usize>,
    pub losses: [Option<Loss>; 2],
    pub stats: [Stats; 2],
    /// 手数の上限で判定して勝敗を決めたか
    pub adjudicated: bool,
}

/// 提案がまだ無いときに聞き直す回数と間隔
const SUGGEST_RETRIES: u32 = 20;
const SUGGEST_RETRY_WAIT: Duration = Duration::from_millis(10);

/// 調べもの用: 盤面を、上の行から `/` 区切りの文字にする(実機ログの道具と同じ形)
fn board_text(board: &tetrisai_core::Board) -> String {
    (0..board.max_height() as usize)
        .rev()
        .map(|y| board.cols.iter().map(|c| if c >> y & 1 == 1 { '#' } else { '.' }).collect::<String>())
        .collect::<Vec<_>>()
        .join("/")
}

/// 調べもの用: 環境変数 ARENA_TRACE に対局の種を入れるとその局だけ、`all` なら全局の1手ずつを標準エラーに出す
fn traced(seed: u64) -> bool {
    static SEED: std::sync::OnceLock<Option<Option<u64>>> = std::sync::OnceLock::new();
    match SEED.get_or_init(|| {
        std::env::var("ARENA_TRACE").ok().map(|s| if s == "all" { None } else { s.parse().ok() })
    }) {
        Some(None) => true,
        Some(Some(s)) => *s == seed,
        None => false,
    }
}

pub fn play_game(bots: [&mut dyn Agent; 2], seed: u64, config: &GameConfig) -> io::Result<GameResult> {
    play_game_observed(bots, seed, config, &mut |_, _| {})
}

/// `play_game` と同じ。手を置くたびに `observe(置いた側, 置いた後のその側)` を呼ぶ(学習の記録用。2026-12-04)
pub fn play_game_observed(
    bots: [&mut dyn Agent; 2],
    seed: u64,
    config: &GameConfig,
    observe: &mut dyn FnMut(usize, &Player),
) -> io::Result<GameResult> {
    let rules = &config.rules;
    // 実機(ぷよテト2)は両者に別のミノ列を配り、おじゃまの穴の列も別に決まる(2026-11-28・ユーザー)。
    // 1つの種から2人分を作る。同じ種で先後を入れ替えると、どちらの bot も両方の列を打つ
    let mut sequences = [PieceSequence::new(seed), PieceSequence::new(seed.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ 0x5A5A_5A5A)];
    let hole_seeds = [seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5, seed.wrapping_mul(0x1656_67B1_9E37_79F9) ^ 0x3C3C];
    let mut players = {
        let [s0, s1] = &mut sequences;
        [Player::new(s0, hole_seeds[0]), Player::new(s1, hole_seeds[1])]
    };
    players[0].block_margin = config.block_margin;
    players[1].block_margin = config.block_margin;
    let mut needs_start = [true, true];
    let mut last: [Option<(Placement, Vec<Piece>)>; 2] = [None, None];

    let [a, b] = bots;
    let mut bots = [a, b];
    // せり上がりに気づいて考え直す分、手が遅れる時間(ms)(`GameConfig::rise_think`)
    let rise_delay = [0, 1].map(|i: usize| {
        if config.timed && bots[i].thinks_in_background() {
            config.rise_think.saturating_sub(config.late_next).as_millis() as u32 * config.time_pct[i] / 100
        } else {
            0
        }
    });

    // 対局の開始からの時間(ms)。timed でなければ両者とも毎回置く
    let mut clock = [0u32; 2];
    let mut pending: [Option<Pending>; 2] = [None, None];
    // 相手から見える様子の移り変わり(固定の時刻の順)と、自分の直前の手の固定の時刻(`GameConfig::info`)
    let mut shown: [VecDeque<Shown>; 2] = [0, 1].map(|i: usize| VecDeque::from([Shown { at: 0, seen: players[i].seen(), sent: Vec::new() }]));
    let mut locked = [0u32; 2];
    // 調べもの用の1手ずつの出力で、それまでに数えたせり上がりの行数
    let mut traced_received = [0u32; 2];

    // 手数の上限は「置いた回数」で数える(途中の HOLD で置くのを待っただけの回は数えない)
    let mut _turn = 0;
    while _turn < config.max_pieces {
        let mut placed_any = false;
        // 時間ありの対局は、時刻の早い方だけが置く。同じ時刻なら、置いた数の少ない方(それも同じなら種と手番で交互)。
        // 両者が同じ瞬間に置いて同じ手で同時に詰まることは、実機では無い(2026-11-28・ユーザー)
        let active = if config.timed {
            let first = if clock[0] != clock[1] {
                (clock[1] < clock[0]) as usize
            } else if players[0].stats.pieces != players[1].stats.pieces {
                (players[1].stats.pieces < players[0].stats.pieces) as usize
            } else {
                (seed.wrapping_add(_turn as u64) % 2) as usize
            };
            [first == 0, first == 1]
        } else {
            [true, true]
        };
        if config.timed {
            // 直前の手の消去の演出が終わるまでに届いた攻撃は、次の手を決める前にせり上がっている(2026-12-23)
            let mut delayed = false;
            for i in 0..2 {
                if active[i] && players[i].settle_clear(rules).unwrap_or(false) {
                    shown[i].push_back(Shown { at: clock[i], seen: players[i].seen(), sent: Vec::new() });
                    if !needs_start[i] && rise_delay[i] > 0 {
                        clock[i] += rise_delay[i];
                        delayed = true;
                    }
                    needs_start[i] = true;
                }
            }
            if players.iter().any(|p| p.loss.is_some()) {
                break;
            }
            if delayed {
                continue; // 考え直す分だけ遅れたので、どちらが先に置くかを選び直す
            }
        }
        let mut late: [Vec<Piece>; 2] = [Vec::new(), Vec::new()];
        let mut think = config.think;
        for i in 0..2 {
            if !active[i] {
                continue;
            }
            if config.timed {
                // 飛んでいる攻撃があと何手で届くかを、今の時刻から見積もって bot に伝える(2026-12-16)
                players[i].set_clock(clock[i], config.time_pct[i]);
            }
            // 相手の攻撃と盤面を見せる時点。せり上がった後は局面を渡し直すので、その時の様子が伝わる
            let now = match config.info[i] {
                _ if !config.timed => u32::MAX,
                InfoAt::Decided => u32::MAX,
                InfoAt::Spawn => clock[i],
                InfoAt::LastLock if needs_start[i] => clock[i].saturating_sub(rise_delay[i]),
                InfoAt::LastLock => locked[i],
            };
            let incoming: Vec<_> = players[i].incoming.iter().filter(|g| g.sent_ms.is_none_or(|at| at <= now)).copied().collect();
            let opponent = if now == u32::MAX { players[1 - i].seen() } else { seen_at(&shown[1 - i], now).unwrap_or_else(|| players[1 - i].seen()) };
            let view = BattleView { incoming: &incoming, gauge: players[i].gauge, opponent };
            if pending[i].is_some() {
                // 落としている途中: 局面はそのまま、予告と相手の様子だけを伝え直す
                bots[i].update_battle(&view)?;
                continue;
            }
            if needs_start[i] {
                if rise_delay[i] > 0 && players[i].stats.pieces > 0 {
                    // せり上がりに気づくまでは、せり上がる前の盤面を考えている
                    think = config.rise_think.min(config.think);
                    sleep(config.think - think);
                }
                let bag_state = players[i].bag_state(&mut sequences[i]);
                bots[i].start(&players[i], &bag_state)?;
                needs_start[i] = false;
            } else if let Some((placement, new_pieces)) = &last[i] {
                if !config.clear_think.is_zero() && !config.decide_in_clear[i] && players[i].state.consecutive_clears > 0 {
                    think = config.clear_think;
                }
                if !config.late_next.is_zero() && bots[i].thinks_in_background() {
                    bots[i].play(placement, &[])?;
                    late[i] = new_pieces.clone();
                } else {
                    bots[i].play(placement, new_pieces)?;
                }
            }
            last[i] = None;
            bots[i].update_battle(&view)?;
        }
        if bots.iter().any(|b| b.thinks_in_background()) {
            sleep(think);
        }
        let mut suggested = [None, None];
        for i in 0..2 {
            // 直前の手でラインを消していて、新しいミノをまだ伝えていない: 演出の途中に決める
            if config.decide_in_clear[i] && !late[i].is_empty() && players[i].state.consecutive_clears > 0 {
                suggested[i] = bots[i].suggest()?;
            }
        }
        if late.iter().any(|l| !l.is_empty()) {
            for i in 0..2 {
                bots[i].new_pieces(&late[i])?;
            }
            // 数ミリ秒の差が効くので、眠らずに待つ
            let since = Instant::now();
            while since.elapsed() < config.late_next {
                std::hint::spin_loop();
            }
        }

        for i in 0..2 {
            if !active[i] || pending[i].is_some() || suggested[i].is_some() {
                continue;
            }
            for _ in 0..SUGGEST_RETRIES {
                suggested[i] = bots[i].suggest()?;
                if suggested[i].is_some() {
                    break;
                }
                sleep(SUGGEST_RETRY_WAIT);
            }
        }

        let mut sends = [0, 0];
        let mut sent_at = [0; 2];
        let mut placed_by = [Outcome::default(); 2];
        for i in 0..2 {
            if !active[i] {
                continue;
            }
            let mut decided_at = clock[i];
            let mut switched_at = None;
            let placement = if let Some(p) = pending[i].take() {
                // 固定の直前: 落としている間に予告が増えていたら、HOLD して別のミノにするかを考え直す
                decided_at = p.decided_at;
                let mut placement = p.placement;
                if players[i].incoming_lines() > p.incoming {
                    players[i].stats.midhold_changed += 1;
                    if config.midhold[i] >= 2 {
                        if let Some(alt) = bots[i].reconsider(&p.placement)? {
                            placement = alt;
                            switched_at = Some(clock[i]);
                            players[i].stats.midhold_switched += 1;
                        }
                    }
                }
                placement
            } else {
                let Some(placement) = suggested[i] else {
                    let loss = if players[i].has_any_move(rules) { Loss::BotGaveUp } else { Loss::NoMove };
                    players[i].loss = Some(loss);
                    continue;
                };
                if config.timed && config.midhold[i] > 0 {
                    // ソフトドロップの手(HOLD を使わない)は、固定の少し前まで置かずに待つ
                    if let Some((true, false, ms)) = players[i].preview(&placement, rules) {
                        pending[i] = Some(Pending { placement, decided_at: clock[i], incoming: players[i].incoming_lines() });
                        players[i].stats.midhold_windows += 1;
                        clock[i] += (ms * config.time_pct[i] / 100).saturating_sub(MIDHOLD_REACT_MS).max(1);
                        continue;
                    }
                }
                placement
            };
            placed_any = true;
            let alive = bots[i].template_name();
            if players[i].stats.template.is_none() {
                players[i].stats.template = alive.clone();
                if let (true, Some(name)) = (traced(seed), &alive) {
                    eprintln!("#{seed} {} テンプレ {name}", ["A", "B"][i]);
                }
            }
            players[i].stats.template_alive.push(alive.is_some());
            let before = (players[i].state.board.max_height(), players[i].incoming_lines(), players[i].stats.lines);
            let started_at = switched_at.unwrap_or(decided_at);
            if config.timed {
                players[i].set_clock(started_at, config.time_pct[i]);
            }
            let placed = players[i].place(&placement, rules, &mut sequences[i]);
            observe(i, &players[i]);
            if let Ok(outcome) = placed {
                // 調べもの用: 環境変数 ARENA_TRACE に対局の種を入れると、その局の1手ずつを標準エラーに出す(2026-11-09)
                if traced(seed) {
                    let p = &players[i];
                    eprintln!(
                        "#{seed} {} 手{:>3} 時刻{:>6} 高さ{:>2}→{:>2} 予告{:>2}→{:>2} せり上がり+{:<2} REN{:>2} ゲージ{:>2} 送る{:>2} 中あけ{:>2} 攻撃計{:>3} パフェ{} 出現{} 消{} 固定まで{} 計{} ミノ{:?} 種{:?} おじゃま行{} 列{}{} 届く{} 盤面{}",
                        ["A", "B"][i],
                        p.stats.pieces,
                        clock[i],
                        before.0,
                        p.state.board.max_height(),
                        before.1,
                        p.incoming_lines(),
                        p.stats.received - traced_received[i],
                        p.state.consecutive_clears,
                        p.gauge,
                        outcome.send,
                        tetrisai_engine::shape::ren_rows(&p.state.board),
                        p.stats.attack,
                        p.stats.perfect_clears,
                        tetrisai_engine::shape::spawn_height(&p.state.board),
                        p.stats.lines - before.2,
                        outcome.lock_ms,
                        outcome.move_ms,
                        placement.location.piece,
                        placement.spin,
                        tetrisai_engine::shape::garbage_rows(&p.state.board),
                        p.hold.map_or('-', |x| x.to_char()),
                        p.queue.iter().map(|x| x.to_char()).collect::<String>(),
                        // 予告の行数と、次の手を決める時から見て何ミリ秒後に届くか
                        p.incoming
                            .iter()
                            .map(|g| format!("{}:{}", g.lines, g.arrive_ms.map_or(0, |a| a as i64 - (clock[i] + outcome.move_ms) as i64)))
                            .collect::<Vec<_>>()
                            .join(","),
                        board_text(&p.state.board),
                    );
                    traced_received[i] = p.stats.received;
                }
                sends[i] = outcome.send;
                placed_by[i] = outcome;
                sent_at[i] = started_at + outcome.lock_ms * config.time_pct[i] / 100;
                // 【調べもの用・2026-11-10】環境変数 ARENA_IRS=A|B|AB: 出現待ちの間に最初の回転を押しておく(先行入力)とみなし、
                // 回転して置く手は1キー(33ms)短くする
                let irs = std::env::var("ARENA_IRS").is_ok_and(|v| v.contains(["A", "B"][i]));
                let ms = if irs && placement.location.rotation != tetrisai_core::Rotation::North {
                    outcome.move_ms.saturating_sub(33)
                } else {
                    outcome.move_ms
                };
                // 途中で HOLD したら、その時から新しいミノを出して置き直す。そうでなければ手を決めた時から数える
                clock[i] = started_at + ms * config.time_pct[i] / 100;
                needs_start[i] = outcome.garbage_rose || outcome.blocked;
                if needs_start[i] {
                    clock[i] += rise_delay[i];
                }
                locked[i] = sent_at[i];
                if config.timed {
                    shown[i].push_back(Shown { at: sent_at[i], seen: players[i].seen(), sent: Vec::new() });
                    while shown[i].len() > SHOWN_KEEP {
                        shown[i].pop_front();
                    }
                }
                let q = &players[i].queue;
                let new_pieces = q.iter().skip(q.len() - outcome.revealed).copied().collect();
                last[i] = Some((placement, new_pieces));
            }
        }
        for i in 0..2 {
            if config.timed {
                players[1 - i].receive_at(&placed_by[i], rules, sent_at[i]);
                if sends[i] > 0 {
                    for s in shown[1 - i].iter_mut() {
                        s.sent.push((sent_at[i], sends[i]));
                    }
                }
            } else {
                players[1 - i].receive(sends[i], rules);
            }
        }
        if players.iter().any(|p| p.loss.is_some()) {
            break;
        }
        if placed_any {
            _turn += 1;
        }
    }

    for bot in bots.iter_mut() {
        bot.stop()?;
    }
    let losses = [players[0].loss, players[1].loss];
    let mut adjudicated = false;
    let winner = match losses {
        [None, Some(_)] => Some(0),
        [Some(_), None] => Some(1),
        [None, None] if config.adjudicate => {
            let danger = |p: &Player| p.state.board.max_height() + p.incoming_lines();
            let (d0, d1) = (danger(&players[0]), danger(&players[1]));
            adjudicated = d0 != d1;
            match d0.cmp(&d1) {
                std::cmp::Ordering::Less => Some(0),
                std::cmp::Ordering::Greater => Some(1),
                std::cmp::Ordering::Equal => None,
            }
        }
        _ => None,
    };
    if traced(seed) {
        eprintln!("#{seed} 結果 {:?}", winner);
    }
    let [p0, p1] = players;
    Ok(GameResult { seed, winner, losses, stats: [p0.stats, p1.stats], adjudicated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 相手の様子はその時刻までに固定した手だけを見せる() {
        let player = |rows: usize| Seen { board: tetrisai_core::Board::from_rows(&vec!["#........."; rows]), back_to_back: false, consecutive_clears: 0, incoming: 0, gauge: 0 };
        let mut shown: VecDeque<Shown> = [(0, 1), (500, 2), (1200, 3)].map(|(at, rows)| Shown { at, seen: player(rows), sent: Vec::new() }).into();
        // 500ms の手の後、800ms と 1100ms に、その側へ攻撃が送られた
        shown[1].sent = vec![(800, 4), (1100, 2)];
        let at = |now| seen_at(&shown, now).map(|s| (s.board.max_height(), s.incoming)).unwrap();
        assert_eq!((at(0), at(499), at(500)), ((1, 0), (1, 0), (2, 0)), "まだ固定していない手は見せない");
        assert_eq!((at(799), at(800), at(1150)), ((2, 0), (2, 4), (2, 6)), "送られた攻撃も、固定した時から見せる");
        assert_eq!(at(1200), (3, 0));
        assert_eq!(["decided", "spawn", "lock", "?"].map(InfoAt::parse), [Some(InfoAt::Decided), Some(InfoAt::Spawn), Some(InfoAt::LastLock), None]);
    }

    use std::cell::RefCell;
    use std::rc::Rc;
    use tetrisai_core::{generate, PlayerState};

    /// 先を読まず、穴と高さが一番小さくなる所へ置くだけの bot。伝えられた予告 (届く時刻, 何手後か) を覚える。
    struct Greedy {
        state: PlayerState,
        queue: Vec<Piece>,
        seen: Rc<RefCell<Vec<(u32, u32)>>>,
    }

    impl Agent for Greedy {
        fn start(&mut self, player: &Player, _bag: &[Piece]) -> io::Result<()> {
            self.state = player.state.clone();
            self.queue = player.queue.iter().copied().collect();
            Ok(())
        }
        fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()> {
            self.state.apply(placement, &Rules::ppt2());
            self.queue.remove(0);
            self.queue.extend(new_pieces);
            Ok(())
        }
        fn update_battle(&mut self, view: &BattleView) -> io::Result<()> {
            *self.seen.borrow_mut() = view.incoming.iter().map(|g| (g.arrive_ms.unwrap(), g.delay)).collect();
            Ok(())
        }
        fn suggest(&mut self) -> io::Result<Option<Placement>> {
            let rules = Rules::ppt2();
            Ok(generate(&self.state.board, self.queue[0], rules.spawn())
                .iter()
                .filter(|m| m.soft_drop_sections == 0) // ソフトドロップの手は1秒を超えることがあり、見込みの手数とずれる
                .min_by_key(|m| {
                    let mut s = self.state.clone();
                    s.apply(&m.placement, &rules);
                    let b = &s.board;
                    b.cols.iter().map(|c| (64 - c.leading_zeros()) as i32 * 6 - c.count_ones() as i32 * 5).sum::<i32>()
                })
                .map(|m| m.placement))
        }
        fn thinks_in_background(&self) -> bool {
            false
        }
        fn name(&self) -> String {
            "greedy".into()
        }
    }

    /// 思考時間なしの、時間ありの対局
    fn timed_config() -> GameConfig {
        GameConfig {
            rules: Rules::ppt2(),
            think: Duration::ZERO,
            late_next: Duration::ZERO,
            rise_think: Duration::ZERO,
            decide_in_clear: [false; 2],
            clear_think: Duration::ZERO,
            max_pieces: 400,
            adjudicate: false,
            block_margin: 0,
            timed: true,
            time_pct: [100, 100],
            info: [InfoAt::Decided; 2],
            midhold: [0, 0],
        }
    }

    /// `Greedy` を、別スレッドで考え続ける bot として扱わせる。直前の手で消したか・新しいミノを聞く前に伝えられたかを数える
    struct Background {
        inner: Greedy,
        told: bool,
        /// [消さなかった手の後, 消した手の後] の、(伝えられてから決めた回数, 伝えられる前に決めた回数)
        order: Rc<RefCell<[(u32, u32); 2]>>,
    }

    impl Agent for Background {
        fn start(&mut self, player: &Player, bag: &[Piece]) -> io::Result<()> {
            self.told = true;
            self.inner.start(player, bag)
        }
        fn play(&mut self, placement: &Placement, new_pieces: &[Piece]) -> io::Result<()> {
            self.told = !new_pieces.is_empty();
            self.inner.play(placement, new_pieces)
        }
        fn new_pieces(&mut self, new_pieces: &[Piece]) -> io::Result<()> {
            self.told = true;
            self.inner.queue.extend(new_pieces);
            Ok(())
        }
        fn suggest(&mut self) -> io::Result<Option<Placement>> {
            let slot = &mut self.order.borrow_mut()[(self.inner.state.consecutive_clears > 0) as usize];
            if self.told {
                slot.0 += 1;
            } else {
                slot.1 += 1;
            }
            self.inner.suggest()
        }
        fn thinks_in_background(&self) -> bool {
            true
        }
        fn name(&self) -> String {
            "background".into()
        }
    }

    #[test]
    fn 消した後の手だけを最後のnextが見える前に決めさせられる() {
        let config = GameConfig { late_next: Duration::from_nanos(1), decide_in_clear: [true, false], ..timed_config() };
        let order = [Rc::new(RefCell::new([(0, 0); 2])), Rc::new(RefCell::new([(0, 0); 2]))];
        for seed in 1..=5 {
            let bot = |i: usize| Background {
                inner: Greedy { state: PlayerState::default(), queue: Vec::new(), seen: Rc::default() },
                told: false,
                order: Rc::clone(&order[i]),
            };
            let (mut a, mut b) = (bot(0), bot(1));
            play_game([&mut a, &mut b], seed, &config).unwrap();
        }
        let ([a, a_clear], [b, b_clear]) = (*order[0].borrow(), *order[1].borrow());
        assert!(a.0 > 0 && a.1 == 0, "消していない手の後は、見えてから決める {a:?}");
        assert!(a_clear.1 > 0, "消した後は、見える前に決める {a_clear:?}");
        assert!(b.0 > 0 && b_clear.0 > 0 && b.1 + b_clear.1 == 0, "指定していない側は、いつも見えてから決める {b:?} {b_clear:?}");
    }

    #[test]
    fn 時間ありの対局では攻撃が約1秒後に届く() {
        let config = timed_config();
        let (mut flying, mut rises) = (0, 0);
        for seed in 1..=10 {
            let seen = [Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new()))];
            let bot = |i: usize| Greedy { state: PlayerState::default(), queue: Vec::new(), seen: Rc::clone(&seen[i]) };
            let (mut a, mut b) = (bot(0), bot(1));
            let mut received = [0, 0];
            let mut last_cleared = [false, false];
            play_game_observed([&mut a, &mut b], seed, &config, &mut |i, p| {
                let rose = p.stats.received > received[i];
                received[i] = p.stats.received;
                let seen = seen[i].borrow();
                // 消した手は、消去の演出が終わるまでに届いた分もせり上がるので、伝えた手数より早く上がる(2026-12-23)
                let cleared = p.state.consecutive_clears > 0 || std::mem::replace(&mut last_cleared[i], false);
                last_cleared[i] = p.state.consecutive_clears > 0;
                if rose && !cleared {
                    // せり上がったのは、次の固定までに届くと伝えた攻撃(1手の時間は見込みなので、1手のずれは許す)
                    rises += 1;
                    assert!(seen[0].1 <= 1, "{seen:?}");
                }
                flying += seen.iter().filter(|g| g.1 >= 2).count();
            })
            .unwrap();
        }
        assert!(rises > 0 && flying > 0, "せり上がり {rises}・飛んでいる途中に伝えた回数 {flying}");
    }
}
