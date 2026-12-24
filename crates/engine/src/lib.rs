//! TetrisAI の思考部分: 評価関数と探索。

pub mod aim;
pub mod eval;
pub mod opening;
pub mod pco;
pub mod search;
pub mod shape;
pub mod strategy;

pub use eval::{BattleContext, EvalContext, Garbage, Weights};
pub use opening::{split_style, Opening, OpeningChoice, OpeningMode, OpeningTracker};
pub use strategy::{OpponentRenTracker, Strategy, StrategyTracker};
pub use search::{search, set_search_threads, Candidate, IncomingGarbage, Leaf, NextAnswer, Opponent, Root, SearchOptions, SearchResult};
