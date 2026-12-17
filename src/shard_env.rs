//! The sharding environment variables, read and checked before anything
//! connects to Discord.
//!
//! A value that was set but didn't parse used to read as unset, which silently
//! picked another mode: `SHARD_START=2O8` booted shards 0..=15 of 15 next to
//! the other processes' 256. Discord closes such a session ("Sharding
//! required") and Serenity 0.12 retries it forever, spending the bot's daily
//! IDENTIFY allowance, which Discord answers by resetting the token. So a value
//! that would decide the layout and doesn't parse stops startup instead, naming
//! the variable, before any IDENTIFY is sent.
//!
//! Precedence is unchanged: `USE_AUTOSHARDING=true` ignores the other three, so
//! a leftover junk value there only warns.

use anyhow::{Result, bail};

/// How main boots its shards; see the mode table in `main.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardStrategy {
    /// Discord picks the count.
    Autoshard,
    /// This process runs `shard_start..=shard_start + shard_count`: `SHARD_COUNT`
    /// is one less than the shards run here.
    MultiProcess {
        shard_start: u32,
        shard_count: u32,
        total_shards: u32,
    },
    /// `SHARD_COUNT` shards, `0..SHARD_COUNT`, in this one process.
    Manual(u32),
    /// One shard.
    Single,
}

/// The sharding variables as main reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardEnv {
    pub use_autosharding: bool,
    pub shard_count: Option<u32>,
    pub shard_start: Option<u32>,
    pub total_shards: Option<u32>,
    /// Values that were set but ignored, for main to log once tracing is up.
    pub warnings: Vec<String>,
}

const SHARD_VARIABLES: [&str; 3] = ["SHARD_COUNT", "SHARD_START", "TOTAL_SHARDS"];

impl ShardEnv {
    /// Read the variables from the process environment.
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Read the variables through `lookup` (`None` for unset). Surrounding
    /// whitespace is ignored and an empty value counts as unset, as before.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut warnings = Vec::new();

        let use_autosharding = match lookup("USE_AUTOSHARDING") {
            None => false,
            Some(raw) => match raw.trim().to_lowercase().as_str() {
                "true" => true,
                "false" | "" => false,
                // Warn rather than exit: anything but `true` has always meant
                // off, and a deployment running on `0` or `no` must keep booting.
                _ => {
                    warnings.push(format!(
                        "USE_AUTOSHARDING={raw:?} is neither true nor false; autosharding stays off"
                    ));
                    false
                }
            },
        };

        let mut values = [None; 3];
        for (value, name) in values.iter_mut().zip(SHARD_VARIABLES) {
            let Some(raw) = lookup(name) else { continue };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            match trimmed.parse::<u32>() {
                Ok(number) => *value = Some(number),
                Err(_) if use_autosharding => warnings.push(format!(
                    "{name}={raw:?} is not a number; ignored because USE_AUTOSHARDING=true"
                )),
                Err(_) => bail!(
                    "{name}={raw:?} is not a whole number. Fix or unset it: read as unset, \
                     it would boot a different shard layout than intended"
                ),
            }
        }
        let [shard_count, shard_start, total_shards] = values;

        // Multi-process mode boots shard_start..=shard_start + shard_count, and
        // Discord numbers shards 0..TOTAL_SHARDS. It closes a session for a shard
        // past that ("Invalid shard"), which Serenity 0.12 also retries forever,
        // as above. Reading SHARD_COUNT as a count (48 + 16 of 64) is the slip.
        if !use_autosharding
            && let (Some(count), Some(start), Some(total)) =
                (shard_count, shard_start, total_shards)
            && start.checked_add(count).is_none_or(|last| last >= total)
        {
            bail!(
                "SHARD_START={start} with SHARD_COUNT={count} boots shards past \
                 TOTAL_SHARDS={total}. This process runs shards SHARD_START through \
                 SHARD_START + SHARD_COUNT (SHARD_COUNT is one less than the shards it \
                 runs), and the last must be below TOTAL_SHARDS"
            );
        }

        // In manual mode SHARD_COUNT is the count, so 0 runs no shard: the
        // startup log took `0 - 1`, which panics in a debug build, and then
        // booted none. In multi-process mode 0 is one shard, as intended.
        if !use_autosharding
            && shard_count == Some(0)
            && (shard_start.is_none() || total_shards.is_none())
        {
            bail!(
                "SHARD_COUNT=0 runs no shards. Set it to the number of shards, or unset it \
                 for one shard"
            );
        }

        Ok(ShardEnv {
            use_autosharding,
            shard_count,
            shard_start,
            total_shards,
            warnings,
        })
    }

    /// The mode the variables select, by the table in `main.rs`.
    pub fn strategy(&self) -> ShardStrategy {
        match (self.use_autosharding, self.shard_count) {
            (true, _) => ShardStrategy::Autoshard,
            (false, None) => ShardStrategy::Single,
            (false, Some(shard_count)) => match (self.shard_start, self.total_shards) {
                (Some(shard_start), Some(total_shards)) => ShardStrategy::MultiProcess {
                    shard_start,
                    shard_count,
                    total_shards,
                },
                _ => ShardStrategy::Manual(shard_count),
            },
        }
    }
}
