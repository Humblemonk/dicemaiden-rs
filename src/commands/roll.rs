//! `/roll` (and `/r`) slash-command handler.
//!
//! Registers the commands, accepts the user's `dice` option string, drives the
//! dice engine, and formats the result into a Discord message.  Handles the `p`
//! (private/ephemeral) flag and enforces Discord's 2 000-character message limit.
//!
//! The `bot-info` sub-command is restricted to guild administrators — see
//! [`is_guild_administrator`] — and replies ephemerally, like `/help`.
//!
//! # Data flow
//!
//! ```text
//! /roll <dice>
//!   └─ dice::parse_and_roll(input)
//!         ├─ parser::parse_dice_string  →  Vec<DiceRoll>
//!         └─ roller::roll_dice_with_rng (×N) → Vec<RollResult>
//!              └─ roll_reply (format_multiple_results_within)  →  String
//!                   └─ CommandResponse { content, ephemeral }
//! ```

use crate::dice;
use crate::help_text;
use crate::{DatabaseContainer, GuildCountsContainer};
use anyhow::Result;
use once_cell::sync::Lazy;
use regex::Regex;
use serenity::{
    all::{CommandDataOptionValue, CommandInteraction, CommandOptionType},
    builder::{CreateCommand, CreateCommandOption},
    prelude::Context,
};
use sysinfo::{Pid, ProcessesToUpdate, System};

/// A command's reply text and whether only the invoking user sees it.
#[derive(Debug)]
pub struct CommandResponse {
    pub content: String,
    pub ephemeral: bool,
}

impl CommandResponse {
    pub fn new(content: String, ephemeral: bool) -> Self {
        Self { content, ephemeral }
    }

    pub fn public(content: String) -> Self {
        Self::new(content, false)
    }

    pub fn private(content: String) -> Self {
        Self::new(content, true)
    }
}

pub fn register() -> CreateCommand {
    CreateCommand::new("roll")
        .description("Ask Dice Maiden to roll some dice!")
        .add_option(
            CreateCommandOption::new(
                CommandOptionType::String,
                "dice",
                "Dice expression (e.g., 2d6+3, 4d6 k3, 3d10 t7)",
            )
            .required(true),
        )
}

pub fn register_r_alias() -> CreateCommand {
    CreateCommand::new("r")
        .description("Roll dice (short alias)")
        .add_option(
            CreateCommandOption::new(
                CommandOptionType::String,
                "dice",
                "Dice expression (e.g., 2d6+3, 4d6 k3, 3d10 t7)",
            )
            .required(true),
        )
}

// Helper function to get the display name (nickname or username)
fn get_display_name(command: &CommandInteraction) -> String {
    // Try to get the nickname from the member info (only available in guilds)
    if let Some(member) = &command.member
        && let Some(nick) = &member.nick
    {
        return nick.clone();
    }

    // Fall back to the user's global display name or username
    command
        .user
        .global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&command.user.name)
        .to_string()
}

async fn get_server_and_user_counts(ctx: &Context) -> (usize, usize) {
    ctx.data
        .read()
        .await
        .get::<GuildCountsContainer>()
        .map_or((0, 0), |counts| counts.totals())
}

pub async fn run(ctx: &Context, command: &CommandInteraction) -> Result<CommandResponse> {
    let options = &command.data.options;

    let dice_expr = options
        .first()
        .and_then(|opt| match &opt.value {
            CommandDataOptionValue::String(s) => Some(s.as_str()),
            _ => None,
        })
        .unwrap_or("1d6");

    // Handle special commands using shared help text
    let normalized = dice_expr.trim().to_lowercase();

    if normalized == "help" {
        return Ok(CommandResponse::private(help_text::generate_basic_help()));
    }

    // Topics resolve through the same table as the /help command, so the two
    // surfaces cannot drift apart. An unrecognised topic deliberately falls
    // through to dice parsing rather than returning help.
    if let Some(topic) = normalized.strip_prefix("help ")
        && let Some(topic_help) = help_text::generate_topic_help(topic.trim())
    {
        return Ok(CommandResponse::private(topic_help));
    }

    match normalized.as_str() {
        "donate" => return Ok(CommandResponse::public(generate_donate_text())),
        "bot-info" => {
            // Operator-only: generating this report scans /proc and walks the
            // server counts, so it is gated to server administrators rather
            // than exposed on the public roll path.  The report itself replies
            // ephemerally so it never spams the channel.
            if !is_guild_administrator(command) {
                return Ok(CommandResponse::private(
                    "❌ You need the 'Administrator' permission to use `bot-info`.".to_string(),
                ));
            }
            let bot_info = generate_bot_info(ctx).await?;
            return Ok(CommandResponse::private(bot_info));
        }
        _ => {} // Continue with normal dice parsing
    }

    // Get the display name (nickname if available, otherwise username)
    let display_name = get_display_name(command);

    // Parse and roll dice
    match dice::parse_and_roll(dice_expr) {
        Ok(results) => {
            let clean_expr = strip_label_and_comment_from_expression(dice_expr);
            let content = roll_reply(&display_name, &clean_expr, &results);

            if results.iter().any(|r| r.private) {
                Ok(CommandResponse::private(content))
            } else {
                Ok(CommandResponse::public(content))
            }
        }
        Err(e) => {
            let clean_expr = strip_label_and_comment_from_expression(dice_expr);
            let content = error_reply(&display_name, &clean_expr, &e.to_string());

            // A private roll's error is as private as its result would have been
            if dice::parser::is_private_expression(dice_expr) {
                Ok(CommandResponse::private(content))
            } else {
                Ok(CommandResponse::public(content))
            }
        }
    }
}

/// The reply for a successful roll: the request line, then the results in
/// whatever room it leaves. Fitted to the whole message instead, output that
/// only just fit on its own went over once the request was added, and the reply
/// fell back to a bare count of results with no totals.
pub fn roll_reply(display_name: &str, clean_expr: &str, results: &[dice::RollResult]) -> String {
    let is_private = results.iter().any(|r| r.private);
    let display_name = escape_markdown(display_name);

    // A private roll's request is shown without the user's name; semicolon
    // rolls carry a request per part, so they get only the name.
    let prefix = if is_private {
        format!("🎲 **Private Roll** `{clean_expr}` ")
    } else if results.len() <= 1 {
        format!("🎲 **{display_name}** Request: `{clean_expr}` ")
    } else if dice::is_semicolon_separated(results) {
        format!("🎲 **{display_name}** ")
    } else {
        format!("🎲 **{display_name}** Request: `{clean_expr}`\n")
    };

    let budget = dice::DISCORD_MESSAGE_LIMIT.saturating_sub(prefix.len());
    let formatted = dice::format_multiple_results_within(results, budget);
    strip_bidi_controls(&dice::truncate_to_message_limit(prefix + &formatted))
}

/// The reply for a roll that failed, cut to fit one Discord message. Errors such
/// as "Unknown modifier" quote the input back, so a long expression echoed twice
/// went over the limit, the send failed, and the user saw "interaction failed".
/// The request is dropped first (always, for "Input too long", to avoid spam);
/// only then is the error text cut.
pub fn error_reply(display_name: &str, clean_expr: &str, error: &str) -> String {
    let display_name = escape_markdown(display_name);
    // Named, not stripped: an error that quotes only the control character
    // (`1d20 \u{202E}+ 5`) read "Unknown modifier: " with nothing after it
    let error = name_bidi_controls(error);
    let with_request = format!("🎲 **{display_name}** used `{clean_expr}` - ❌ **Error**: {error}");
    if !error.contains("Input too long") && with_request.len() <= dice::DISCORD_MESSAGE_LIMIT {
        return strip_bidi_controls(&with_request);
    }

    strip_bidi_controls(&dice::truncate_to_message_limit(format!(
        "🎲 **{display_name}** ❌ **Error**: {error}"
    )))
}

/// `text` with Discord markdown escaped, for a display name set inside the
/// reply's bold: `__Bob__` underlined the rest of the line, a `*` or backtick
/// ended the bold early, and `[text](url)` made a masked link.
fn escape_markdown(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '[' | ']') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// `text` without bidirectional control characters. The reply echoes the
/// user's request, label, comment and name, and a right-to-left override among
/// them reversed the rest of the reply. Only the echo changes: the dice were
/// already parsed from the original input.
fn strip_bidi_controls(text: &str) -> String {
    text.chars().filter(|&c| !is_bidi_control(c)).collect()
}

/// `text` with each bidirectional control character written as its code
/// point (`U+202E`), so an error that quotes one still says what it found.
fn name_bidi_controls(text: &str) -> String {
    let mut named = String::with_capacity(text.len());
    for c in text.chars() {
        if is_bidi_control(c) {
            named.push_str(&format!("U+{:04X}", u32::from(c)));
        } else {
            named.push(c);
        }
    }
    named
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Megabytes as `MB`, or `GB` from 1024 MB up. The three copies this replaced
/// switched at 1000 but divided by 1024, so 1010 MB showed as "0.99 GB".
pub fn format_memory(megabytes: f64) -> String {
    if megabytes >= 1024.0 {
        format!("{:.2} GB", megabytes / 1024.0)
    } else {
        format!("{megabytes:.2} MB")
    }
}

/// True when the invoking member holds the **Administrator** permission in the
/// guild the command came from. Returns false in DMs, where the permission has
/// no meaning.
fn is_guild_administrator(command: &CommandInteraction) -> bool {
    command
        .member
        .as_ref()
        .and_then(|member| member.permissions)
        .is_some_and(|perms| perms.administrator())
}

fn generate_donate_text() -> String {
    "Care to support the bot? You can donate via Patreon https://www.patreon.com/dicemaiden \n Another option is join the Dice Maiden Discord server and subscribe! https://discord.gg/4T3R5Cb".to_string()
}

async fn generate_bot_info(ctx: &Context) -> Result<String> {
    // Refresh only this process: a full refresh walks every process on the host
    // Memory shows 0 when sysinfo can't read it, rather than failing the whole reply
    let current_pid = Pid::from_u32(std::process::id());
    let memory_usage = match System::new() {
        Ok(mut system) => {
            system.refresh_processes(ProcessesToUpdate::Some(&[current_pid]), false);
            system
                .process(current_pid)
                .map_or(0.0, |process| process.memory() as f64 / 1024.0 / 1024.0) // KB to MB
        }
        Err(e) => {
            tracing::warn!("Failed to initialize sysinfo: {e}");
            0.0
        }
    };

    let memory_display = format_memory(memory_usage);

    // Get database stats first to determine if we should show partial or total stats
    let db_stats_result = get_database_stats(ctx).await;

    // Check if we're in multi-process mode by looking for environment variables
    let is_multi_process =
        std::env::var("SHARD_START").is_ok() && std::env::var("TOTAL_SHARDS").is_ok();

    let stats_section = if is_multi_process {
        // Multi-process mode: Show process-specific stats and reference database for totals
        let shard_start = std::env::var("SHARD_START")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let shard_count = std::env::var("SHARD_COUNT")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1);
        let total_shards = std::env::var("TOTAL_SHARDS")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(shard_count);

        // Get current process's server and user counts using helper function
        let (process_server_count, process_user_count) = get_server_and_user_counts(ctx).await;

        format!(
            r#"**Current Process Stats:**
• Process Shards: {} to {} ({} shards of {} total)
• Process Servers: {}
• Process Users: ~{}
• Process Memory: {}"#,
            shard_start,
            // Serenity boots SHARD_COUNT + 1 shards; see the multi_process arm in main.rs
            shard_start + shard_count,
            shard_count + 1,
            total_shards,
            process_server_count,
            process_user_count,
            memory_display
        )
    } else {
        // Single process mode: Show normal stats using helper function
        let (server_count, user_count) = get_server_and_user_counts(ctx).await;

        format!(
            r#"**Current Stats:**
• Servers: {server_count}
• Estimated Users: {user_count}
• Memory Usage: {memory_display}"#
        )
    };

    Ok(format!(
        r#"🤖 **Dice Maiden Bot Info** 🤖
Version: {}

{stats_section}

{db_stats_result}"#,
        env!("CARGO_PKG_VERSION")
    ))
}

async fn get_database_stats(ctx: &Context) -> String {
    let data = ctx.data.read().await;
    if let Some(db) = data.get::<DatabaseContainer>() {
        // Check if we're in multi-process mode
        let is_multi_process =
            std::env::var("SHARD_START").is_ok() && std::env::var("TOTAL_SHARDS").is_ok();

        if is_multi_process {
            // Multi-process mode: Use process_stats table
            match db.get_all_process_stats().await {
                Ok(process_stats) => {
                    if process_stats.is_empty() {
                        return "**Total Stats (All Processes):** No data yet\n".to_string();
                    }

                    // Get the most recent timestamp
                    let most_recent_timestamp = process_stats
                        .first()
                        .map(|s| s.timestamp.as_str())
                        .unwrap_or("Unknown");

                    // Sum server counts from all active processes
                    let total_servers: i32 = process_stats.iter().map(|s| s.server_count).sum();

                    // Sum memory usage from all processes
                    let total_memory: f64 = process_stats.iter().map(|s| s.memory_mb).sum();

                    // Count active processes
                    let active_processes = process_stats.len();

                    // Get total shards from any process (they should all have the same total_shards)
                    let total_shards = process_stats.first().map(|s| s.total_shards).unwrap_or(0);

                    let memory_display = format_memory(total_memory);

                    format!(
                        "**Total Stats (All Processes):**\n• Last update: {most_recent_timestamp}\n• Total servers: {total_servers} (across {total_shards} shards)\n• Total memory: {memory_display}\n• Active processes: {active_processes} (multi-process sharding)\n"
                    )
                }
                Err(_) => "**Total Stats (All Processes):** Error reading data\n".to_string(),
            }
        } else {
            // Single-process mode: Use shard_stats table
            match db.get_all_shard_stats().await {
                Ok(stats) => {
                    if stats.is_empty() {
                        return "**Database Stats:** No data yet\n".to_string();
                    }

                    // Get the most recent timestamp from any shard
                    let most_recent_timestamp = stats
                        .first()
                        .map(|s| s.timestamp.as_str())
                        .unwrap_or("Unknown");

                    // Sum server counts from all shards
                    let total_servers: i32 = stats.iter().map(|s| s.server_count).sum();

                    // Get memory usage specifically from shard 0 (only shard that records actual memory)
                    let shard_0_memory = stats
                        .iter()
                        .find(|s| s.shard_id == 0)
                        .map(|s| s.memory_mb)
                        .unwrap_or(0.0);

                    let memory_display = format_memory(shard_0_memory);

                    // Count how many shards we have data for
                    let shard_count = stats.len();

                    format!(
                        "**Database Stats:**\n• Last update: {most_recent_timestamp}\n• Total recorded servers: {total_servers} (across {shard_count} shards)\n• Recorded memory: {memory_display}\n"
                    )
                }
                Err(_) => "**Database Stats:** Error reading data\n".to_string(),
            }
        }
    } else {
        "**Database Stats:** Not available\n".to_string()
    }
}

static LEADING_LABEL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*\([^)]*\)\s*").expect("Failed to compile LEADING_LABEL_REGEX"));

/// Strip both labels and comments from dice expression for clean request display
///
/// This function removes:
/// - Labels in parentheses at the beginning: (label) dice_expression -> dice_expression
/// - Comments after exclamation mark: dice_expression ! comment -> dice_expression
///
/// Examples:
/// - "(roll to hit) 1d20+2" -> "1d20+2"
/// - "2d6 ! fire damage" -> "2d6"
/// - "(attack) 1d20+5 ! with sword" -> "1d20+5"
pub fn strip_label_and_comment_from_expression(expr: &str) -> String {
    // Remove labels in parentheses at the beginning: (label) dice_expression
    let cleaned = LEADING_LABEL_REGEX.replace(expr, "");

    dice::strip_comment_from_expression(&cleaned)
}
