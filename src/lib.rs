//! Dice Maiden library crate — public API surface shared between the binary and
//! the integration / game-system test suites.
//!
//! The bot binary (`main.rs`) is built on top of this crate.  Splitting the
//! code into a library crate lets the test suites import internal modules
//! directly without having to go through Discord.
//!
//! # Module layout
//!
//! ```text
//! dicemaiden_rs
//! ├── commands/        Discord slash-command handlers (roll, help, purge)
//! ├── database         SQLite statistics persistence
//! ├── guild_counts     Server/member counts (replaces Serenity's guild cache)
//! ├── shard_env        Sharding environment variables, checked before startup
//! ├── dice/            Core dice engine
//! │   ├── mod.rs       Types (DiceRoll, RollResult, Modifier, DiceGroup) and
//! │   │                RollResult → Discord message formatting
//! │   ├── aliases.rs   Game-system alias expansion
//! │   ├── parser.rs    Text → Vec<DiceRoll>
//! │   ├── roller.rs    DiceRoll → RollResult
//! │   └── rng.rs       Enhanced RNG seeding
//! └── help_text.rs     Static help message generators
//! ```
//!
//! # Re-exports
//!
//! The most-used types and functions (`DiceRoll`, `RollResult`, `Modifier`,
//! `DiceGroup`, `parse_and_roll`, `format_multiple_results`, …) are re-exported
//! from the crate root for convenience in tests and external consumers.
//!
//! [`ShardManagerContainer`], [`DatabaseContainer`] and [`GuildCountsContainer`] are Serenity
//! [`TypeMapKey`] wrappers that let the shard manager, database and guild counts
//! be stored in, and retrieved from, the Serenity shared data map.

pub mod commands;
pub mod database;
pub mod dice;
pub mod guild_counts;
pub mod help_text;
pub mod shard_env;

use serenity::prelude::*;
use std::sync::Arc;

// Type map keys, here rather than in main.rs so the command handlers can read them
pub struct ShardManagerContainer;

impl TypeMapKey for ShardManagerContainer {
    type Value = Arc<serenity::gateway::ShardManager>;
}

pub struct DatabaseContainer;

impl TypeMapKey for DatabaseContainer {
    type Value = Arc<database::Database>;
}

pub struct GuildCountsContainer;

impl TypeMapKey for GuildCountsContainer {
    type Value = Arc<guild_counts::GuildCounts>;
}

// Re-export commonly used items for easier testing
pub use dice::{
    DiceGroup, DiceRoll, HeroSystemType, Modifier, RollResult, format_multiple_results,
    format_multiple_results_with_limit, parse_and_roll, parse_and_roll_with_rng,
};

// Re-export dice submodules for testing
pub use dice::aliases;
pub use dice::parser;
pub use dice::roller;
