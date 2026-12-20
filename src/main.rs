//! Bot entry point and Discord gateway management.
//!
//! Initialises the SQLite database, resolves the shard strategy from environment
//! variables, builds the Serenity [`Client`], and starts the Discord gateway.
//!
//! # Shard strategies
//!
//! | `USE_AUTOSHARDING` | `SHARD_COUNT` | `SHARD_START` / `TOTAL_SHARDS` | Strategy          |
//! |--------------------|---------------|----------------------------------|-------------------|
//! | `true`             | —             | —                                | autoshard         |
//! | unset              | set           | both set                         | multi_process     |
//! | unset              | set           | not both set                     | manual            |
//! | unset              | unset         | —                                | single            |
//!
//! In **multi-process** mode several bot processes each own a contiguous shard
//! range (`SHARD_START..=SHARD_START+SHARD_COUNT`, i.e. `SHARD_COUNT + 1` shards, because
//! Serenity's `start_shard_range` treats the range end as inclusive), sharing a single SQLite DB
//! via the `process_stats` table.  Single-process mode uses `shard_stats`.
//!
//! A shard variable that is set but doesn't parse stops startup (see `shard_env`);
//! with `USE_AUTOSHARDING=true` the other three are ignored and only warn.
//!
//! # Environment variables
//!
//! | Variable            | Required | Description                                      |
//! |---------------------|----------|--------------------------------------------------|
//! | `DISCORD_TOKEN`     | ✓        | Bot token from the Discord developer portal      |
//! | `DATABASE_URL`      |          | SQLite URL; defaults to `main.db` (see database) |
//! | `GUILD_ID`          |          | Register commands to one guild (dev/testing)     |
//! | `SHARD_COUNT`       |          | Shards to run; multi-process: one less than that |
//! | `SHARD_START`       |          | First shard ID in multi-process deployments      |
//! | `TOTAL_SHARDS`      |          | Total shards across all processes                |
//! | `USE_AUTOSHARDING`  |          | Let Discord decide the shard count (`true`)      |
//! | `MAX_CONCURRENCY`   |          | Hint; overridden by Discord's reported value     |
//! | `RUST_LOG`          |          | `tracing` filter; defaults to `info`             |
//!
//! # Event handler
//!
//! [`Handler::ready`] fires once per shard connection.  Only shard 0 registers
//! slash commands (`/roll`, `/r`, `/help`, `/purge`) to avoid duplicate
//! registrations when running many shards.
//!
//! [`Handler::interaction_create`] dispatches incoming slash-command interactions
//! to `commands::roll`, `commands::help`, or `commands::purge`.
//!
//! A background task collects per-shard guild counts and process memory usage
//! every 15 minutes, writes them to the database, and warns about any of this
//! process's shards that are not connected.  On SIGTERM, SIGINT or
//! Ctrl-C, `main` broadcasts a shutdown on a `broadcast` channel that both this
//! task and the Discord client listen on.

use anyhow::{Context as _, Result};
use dicemaiden_rs::{
    DatabaseContainer, GuildCountsContainer, ShardManagerContainer, commands, database,
    dice::truncate_to_message_limit,
    guild_counts::GuildCounts,
    shard_env::{ShardEnv, ShardStrategy},
};
use serenity::{
    all::*, async_trait, gateway::ShardManager, http::Http, model::gateway::Ready, prelude::*,
};
use std::{env, sync::Arc, time::Duration};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tokio::{
    select,
    signal::unix::{SignalKind, signal},
    sync::broadcast,
    time::interval,
};
use tracing::{error, info, warn};

struct Handler {
    shard_count: u32,
    guild_counts: Arc<GuildCounts>,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        self.guild_counts
            .ready(ready.guilds.iter().map(|guild| guild.id));

        let connected = get_connected_shard_count(&ctx).await;

        // Display the actual shard ID, not an adjusted one
        info!(
            "Shard {} connected! ({}/{} shards ready)",
            ctx.shard_id.0, connected, self.shard_count
        );

        // Log progress milestones
        if connected % 25 == 0 || connected == self.shard_count {
            info!(
                "Startup progress: {}/{} shards connected ({:.1}%)",
                connected,
                self.shard_count,
                (connected as f32 / self.shard_count as f32) * 100.0
            );
        }

        // Only do initial setup from shard 0 globally (not per-process)
        if ctx.shard_id.0 == 0 {
            info!("Bot activity set to 'Listening to /roll'");
            info!("Starting command registration...");
        }

        // GuildId::new panics on 0, which killed this handler before the
        // commands were registered; 0 is no guild, as an unparsable value is
        let guild_id = env::var("GUILD_ID")
            .ok()
            .and_then(|id| id.trim().parse::<u64>().ok())
            .filter(|&id| id != 0)
            .map(GuildId::new);

        // Only register commands from shard 0 globally to avoid conflicts across all processes
        if ctx.shard_id.0 == 0 {
            // Register slash commands globally (or to a specific guild for testing)
            let commands = if let Some(guild_id) = guild_id {
                // Guild-specific commands for testing
                let commands = vec![
                    commands::roll::register(),
                    commands::roll::register_r_alias(),
                    commands::help::register(),
                    commands::purge::register(),
                ];

                guild_id.set_commands(&ctx.http, commands).await
            } else {
                // Global commands
                let commands = vec![
                    commands::roll::register(),
                    commands::roll::register_r_alias(),
                    commands::help::register(),
                    commands::purge::register(),
                ];

                Command::set_global_commands(&ctx.http, commands).await
            };

            match commands {
                Ok(commands) => {
                    info!("Successfully registered {} slash commands", commands.len());
                }
                Err(e) => {
                    error!("Failed to register slash commands: {}", e);
                }
            }
        }

        // Log when all shards in this process are ready
        if connected == self.shard_count {
            info!(
                "All {} shards in this process are now connected and ready!",
                self.shard_count
            );
        }
    }

    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        self.guild_counts.create(guild.id, guild.member_count);
    }

    async fn guild_delete(
        &self,
        _ctx: Context,
        incomplete: UnavailableGuild,
        _full: Option<Guild>,
    ) {
        self.guild_counts
            .delete(incomplete.id, incomplete.unavailable);
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        if let Interaction::Command(command) = interaction {
            // `/purge` can fall back to deleting up to 100 messages one at a
            // time, which outlasts Discord's 3-second response window, so it
            // acknowledges first and edits the result in afterwards. A refusal
            // is known before that and answers only the user who asked: the
            // public defer posted it for the whole channel.
            let purge_refusal = (command.data.name == "purge")
                .then(|| commands::purge::checked_count(&command).err())
                .flatten();
            let deferred = command.data.name == "purge" && purge_refusal.is_none();
            if deferred && let Err(why) = command.defer(&ctx.http).await {
                error!("Cannot defer purge command: {}", why);
                return;
            }

            let response = match command.data.name.as_str() {
                "purge" if let Some(refusal) = purge_refusal => {
                    Ok(commands::CommandResponse::private(refusal))
                }
                "roll" => commands::roll::run(&ctx, &command).await,
                "r" => commands::roll::run(&ctx, &command).await,
                "help" => commands::help::run(&ctx, &command).await,
                "purge" => commands::purge::run(&ctx, &command)
                    .await
                    .map(commands::CommandResponse::public),
                _ => Ok(commands::CommandResponse::public(
                    "Unknown command".to_string(),
                )),
            };

            let (response_content, ephemeral) = match response {
                Ok(cmd_response) => (cmd_response.content, cmd_response.ephemeral),
                Err(e) => {
                    error!("Error executing command: {}", e);
                    // Only the user who ran it sees the failure, as with a roll's
                    // error. A deferred `/purge` already fixed its visibility.
                    (
                        "An error occurred while executing the command.".to_string(),
                        true,
                    )
                }
            };
            // Each command fits its own output where it can do so gracefully;
            // this is the backstop for every reply, so none fails to send.
            let response_content = truncate_to_message_limit(response_content);

            let sent = if deferred {
                // A deferred response's visibility was fixed by the defer
                command
                    .edit_response(
                        &ctx.http,
                        serenity::builder::EditInteractionResponse::new()
                            .content(response_content)
                            .allowed_mentions(user_mentions_only()),
                    )
                    .await
                    .map(|_| ())
            } else {
                let mut response_message =
                    serenity::builder::CreateInteractionResponseMessage::new()
                        .content(response_content)
                        .allowed_mentions(user_mentions_only());

                if ephemeral {
                    response_message = response_message.ephemeral(true);
                }

                command
                    .create_response(
                        &ctx.http,
                        serenity::builder::CreateInteractionResponse::Message(response_message),
                    )
                    .await
            };

            if let Err(why) = sent {
                error!("Cannot respond to slash command: {}", why);
            }
        }
    }
}

/// Seconds to boot `shards` shards one at a time, about five each. In u64:
/// `shards * 5` in u32 overflowed above ~859 million shards, which a debug
/// build traps.
fn startup_seconds(shards: u32) -> u64 {
    u64::from(shards) * 5
}

// Replies echo user text (labels, comments, nicknames, expressions in error
// messages), so `/roll (@everyone) 1d6` pinged the whole server. A roll may
// ping the users it names (`/roll (@player) 1d20`); @everyone, @here and role
// mentions stay inert.
fn user_mentions_only() -> serenity::builder::CreateAllowedMentions {
    serenity::builder::CreateAllowedMentions::new().all_users(true)
}

#[tokio::main]
async fn main() -> Result<()> {
    // Kept until tracing is up, so a malformed line is reported, not swallowed
    let dotenv_result = dotenvy::dotenv();
    use tracing_subscriber::EnvFilter;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    // dotenvy stops at the first line it can't parse, so that line and every
    // one after it are missing. Log none of the line: dotenvy hands back the
    // value or the whole line, so any part of it may be the token.
    match dotenv_result {
        Ok(_) => {}
        Err(e) if e.not_found() => {}
        Err(dotenvy::Error::LineParse(..)) => {
            error!("A line in .env could not be parsed: it and every line after it were not loaded")
        }
        Err(e) => error!("Failed to load .env: {e}"),
    }

    // Before the database and any Discord connection: a sharding value that
    // was set but doesn't parse would boot the wrong shard layout
    let shard_env = ShardEnv::from_env()?;
    for warning in &shard_env.warnings {
        warn!("{warning}");
    }

    // Initialize database
    let db = Arc::new(database::Database::new().await?);
    db.init().await?;

    let token = env::var("DISCORD_TOKEN").context("Expected DISCORD_TOKEN in environment")?;

    // Read max_concurrency from environment, but use Discord's reported value if available
    let env_max_concurrency = env::var("MAX_CONCURRENCY")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);

    // Configure the number of shards - use Discord's recommendation or manual override
    let manual_shard_count = shard_env.shard_count;
    let use_autosharding = shard_env.use_autosharding;

    info!("Shard configuration:");
    if let Some(manual_count) = manual_shard_count {
        info!("  Manual shard count: {}", manual_count);
    }
    if use_autosharding {
        info!("  Autosharding: enabled (will use Discord's recommendation)");
    }
    info!("  Environment max concurrency: {}", env_max_concurrency);

    let http = Http::new(&token);

    // Check what Discord says about gateway info
    match http.get_gateway().await {
        Ok(gateway_info) => {
            info!("Gateway URL: {}", gateway_info.url);
        }
        Err(e) => {
            error!("Failed to get gateway info: {}", e);
        }
    }

    // Get bot gateway info which includes session_start_limit
    let (actual_max_concurrency, gateway_shards) = match http.get_bot_gateway().await {
        Ok(bot_gateway) => {
            info!("Recommended shards from Discord: {}", bot_gateway.shards);
            let session_start_limit = bot_gateway.session_start_limit;
            info!("Session start limit info:");
            info!("  Total: {}", session_start_limit.total);
            info!("  Remaining: {}", session_start_limit.remaining);
            info!("  Reset after: {}ms", session_start_limit.reset_after);
            info!("  Max concurrency: {}", session_start_limit.max_concurrency);

            // Convert Discord's u64 to u32 for consistency with our code
            let discord_max_concurrency = session_start_limit.max_concurrency as u32;

            if discord_max_concurrency != env_max_concurrency {
                warn!(
                    "Environment MAX_CONCURRENCY ({}) differs from Discord's actual limit ({})",
                    env_max_concurrency, discord_max_concurrency
                );
            }

            if discord_max_concurrency == 1 {
                warn!(
                    "Discord reports max_concurrency=1. Your bot may not have large bot sharding approved."
                );
                warn!("Even verified bots need separate approval for higher concurrency limits.");
            } else {
                info!(
                    "Discord approved max_concurrency: {}",
                    discord_max_concurrency
                );
            }

            (discord_max_concurrency, Some(bot_gateway.shards))
        }
        Err(e) => {
            error!("Failed to get bot gateway info: {}", e);
            warn!(
                "Using environment MAX_CONCURRENCY value: {}",
                env_max_concurrency
            );
            (env_max_concurrency, None)
        }
    };
    let recommended_shards = gateway_shards.unwrap_or_else(|| manual_shard_count.unwrap_or(1));

    // Determine final shard strategy
    let (shard_strategy, shard_count, shard_start, total_shards) = match shard_env.strategy() {
        ShardStrategy::Autoshard => {
            // Autosharding boots exactly Discord's count, settled here once: start_autosharded
            // would ask again, and an answer that differed from this one (or this call having
            // failed) left the stats task and startup progress watching the wrong shards.
            // Discord not answering is a startup error: exit so the supervisor retries.
            let autoshard_count = match gateway_shards {
                Some(shards) => shards,
                None => {
                    http.get_bot_gateway()
                        .await
                        .context("Autosharding needs Discord's recommended shard count")?
                        .shards
                }
            };
            info!(
                "Using autosharding with Discord's recommended {} shards",
                autoshard_count
            );
            warn!(
                "PERFORMANCE WARNING: {} shards = ~{} minute startup time due to Serenity limitation",
                autoshard_count,
                startup_seconds(autoshard_count) / 60
            );
            warn!("Consider using manual shard count with multi-process for faster startup");
            ("autoshard", autoshard_count, 0, autoshard_count)
        }
        ShardStrategy::MultiProcess {
            shard_start: start,
            shard_count: process_shard_count,
            total_shards: total,
        } => {
            // Multi-process mode
            info!("Multi-process mode detected:");
            info!(
                "  This process handles shards {} to {} ({} shards)",
                start,
                start + process_shard_count,
                process_shard_count + 1
            );
            info!("  Total shards across all processes: {}", total);
            info!(
                "  Estimated startup time: ~{} seconds",
                startup_seconds(process_shard_count)
            );
            ("multi_process", process_shard_count, start, total)
        }
        ShardStrategy::Manual(manual_count) => {
            // Single process mode
            if manual_count != recommended_shards {
                let startup_time_minutes = startup_seconds(manual_count) / 60;
                info!(
                    "Manual shard count ({}) differs from Discord's recommendation ({})",
                    manual_count, recommended_shards
                );
                info!("Estimated startup time: ~{} minutes", startup_time_minutes);
                warn!("For faster startup, consider multi-process sharding:");
                warn!("  Set SHARD_START and TOTAL_SHARDS environment variables");

                if manual_count < recommended_shards {
                    // Estimate based on typical large bot ratios; zero if manual_count is 0
                    let guilds_per_shard = (2500 * recommended_shards)
                        .checked_div(manual_count)
                        .unwrap_or(0);

                    if guilds_per_shard > 2500 {
                        warn!(
                            "WARNING: {} shards may exceed Discord's 2,500 guilds per shard limit",
                            manual_count
                        );
                        warn!("Estimated: ~{} guilds per shard", guilds_per_shard);
                        warn!(
                            "Consider using at least {} shards",
                            recommended_shards * 2500 / 2500
                        );
                    } else {
                        info!(
                            "Estimated: ~{} guilds per shard (within Discord limits)",
                            guilds_per_shard
                        );
                    }
                }
            }
            info!("Using manual shard count: {}", manual_count);
            ("manual", manual_count, 0, manual_count)
        }
        ShardStrategy::Single => {
            info!("No sharding configuration found, using single shard");
            ("single", 1, 0, 1)
        }
    };

    // Use Discord's actual max_concurrency instead of environment variable
    let max_concurrency = actual_max_concurrency;

    // Validate shard configuration for verified bots
    if max_concurrency > 1 {
        info!(
            "Verified bot detected with max_concurrency: {}",
            max_concurrency
        );
    } else {
        info!("Unverified bot mode: 1 shard per 5 seconds");
    }

    // The shards this process runs. In multi-process mode SHARD_COUNT is one
    // less (see the multi_process arm of start_client_with_shard_strategy), so
    // the "all shards ready" log fired one shard early and named the wrong
    // count, and 16 shards (SHARD_COUNT=15) were checked as 15 below.
    let shards_in_process = if shard_strategy == "multi_process" {
        shard_count.saturating_add(1)
    } else {
        shard_count
    };

    // Validate that shard count is a multiple of 16 for large bot sharding
    if shards_in_process >= 16 && shards_in_process % 16 != 0 {
        warn!(
            "{} shards is not a multiple of 16. This is required for Discord's large bot sharding.",
            shards_in_process
        );
        warn!(
            "Consider using 16, 32, 48, 64, etc. shards if you need large bot sharding approval."
        );
    }

    let intents = GatewayIntents::GUILDS;

    // No Serenity cache (the `cache` feature is off): it held every server's full
    // data, ~50 KB each, and only the server and member counts were ever read.
    let guild_counts = Arc::new(GuildCounts::default());

    let client = Client::builder(&token, intents)
        // Sent in each shard's IDENTIFY, so no extra presence update on every reconnect
        .activity(ActivityData::listening("/roll"))
        .event_handler(Handler {
            shard_count: shards_in_process,
            guild_counts: Arc::clone(&guild_counts),
        })
        .await
        .context("Error creating client")?;

    // Share the shard manager, database and guild counts with the command handlers
    {
        let mut data = client.data.write().await;
        data.insert::<ShardManagerContainer>(Arc::clone(&client.shard_manager));
        data.insert::<DatabaseContainer>(Arc::clone(&db));
        data.insert::<GuildCountsContainer>(Arc::clone(&guild_counts));
    }

    // Create shutdown broadcast channel
    let (shutdown_tx, _) = broadcast::channel::<()>(1);

    let shard_manager = Arc::clone(&client.shard_manager);
    let db_clone = Arc::clone(&db);
    let stats_shutdown_rx = shutdown_tx.subscribe();
    // The shards start_client_with_shard_strategy boots in this process. The stats
    // task takes the mode from here rather than the environment, which could
    // disagree (USE_AUTOSHARDING with leftover SHARD_START, or no SHARD_COUNT).
    let multi_process = (shard_strategy == "multi_process").then_some(ProcessShardRange {
        shard_start,
        shard_count,
        total_shards,
    });
    let expected_shards = if multi_process.is_some() {
        shard_start..shard_start.saturating_add(shard_count).saturating_add(1)
    } else {
        0..shard_count
    };

    // Start the statistics collection task with graceful shutdown
    let stats_handle = tokio::spawn(async move {
        if let Err(e) = collect_shard_stats_with_shutdown(
            db_clone,
            guild_counts,
            shard_manager,
            expected_shards,
            multi_process,
            stats_shutdown_rx,
        )
        .await
        {
            error!("Statistics collection error: {}", e);
        }
        info!("Statistics collection task stopped");
    });

    // Setup signal handlers for graceful shutdown
    let shutdown_signal = setup_signal_handlers(shutdown_tx.clone());

    // Clone shard manager for shutdown: one for the client task's shutdown arm, one
    // for main to close the shards itself once that task has already ended
    let shard_manager_for_shutdown = Arc::clone(&client.shard_manager);
    let shard_manager_for_exit = Arc::clone(&client.shard_manager);
    let client_shutdown_rx = shutdown_tx.subscribe();

    // Start the client with proper shard handling
    let mut client_handle = tokio::spawn(async move {
        let mut shutdown_rx = client_shutdown_rx;

        select! {
            result = start_client_with_shard_strategy(client, shard_strategy, shard_count, shard_start, total_shards) => result,
            _ = shutdown_rx.recv() => {
                info!("Discord client received shutdown signal");
                shard_manager_for_shutdown.shutdown_all().await;
                info!("All shards shut down");
                Ok(())
            }
        }
    });

    // Log how this process is running, then wait for a shutdown signal
    if use_autosharding {
        info!(
            "Dice Maiden using autosharding with {} recommended shards",
            shard_count
        );
        info!(
            "Discord will automatically manage shard concurrency (max_concurrency: {})",
            max_concurrency
        );
    } else if shard_strategy == "multi_process" {
        info!("Dice Maiden starting in multi-process mode");
        info!(
            "This process handles shards {} to {} ({} shards)",
            shard_start,
            shard_start + shard_count,
            shard_count + 1
        );
        info!("Total shards across all processes: {}", total_shards);
        info!("Use 'pkill dicemaiden-rs' to stop all processes");
    } else if shard_count > 1 {
        info!("Dice Maiden starting {} shards manually", shard_count);
        info!(
            "Serenity will handle concurrency internally (max_concurrency: {})",
            max_concurrency
        );

        if max_concurrency > 1 {
            info!("Note: If shards still start sequentially, this may be a Serenity limitation");
            info!("Consider using multi-process sharding for faster startup:");
            info!("  Set SHARD_START and TOTAL_SHARDS environment variables");
        }
    } else {
        info!("Dice Maiden is running with 1 shard. Press Ctrl+C to shut down gracefully.");
    }

    // Serenity's start returns before a shutdown when a shard gets a fatal gateway
    // error: a bad token (4004) or bad intents (4013/4014). Those apply to the whole
    // bot, so every other shard will get the same error, and shards that fail to boot
    // are retried rather than ending start. Exit with the error so the supervisor
    // restarts the process, as an autosharding startup error already does, instead of
    // idling with no working shards.
    // Biased so a client error that lands together with a shutdown signal is still
    // reported rather than lost to a random pick.
    let client_failure = select! {
        biased;
        finished = &mut client_handle => {
            let error = match finished {
                Ok(Ok(())) => anyhow::anyhow!("Discord client stopped without a shutdown signal"),
                Ok(Err(error)) => error,
                Err(join_error) => anyhow::Error::new(join_error).context("Discord client task failed"),
            };
            error!("{:#}; exiting so the process can be restarted", error);
            Some(error)
        }
        _ = shutdown_signal => {
            info!("Shutdown signal received, initiating graceful shutdown...");
            None
        }
    };

    // Broadcast shutdown to all tasks
    if let Err(e) = shutdown_tx.send(()) {
        warn!("Error broadcasting shutdown signal: {}", e);
    }

    // Wait for background tasks with a reasonable timeout
    let shutdown_timeout = Duration::from_secs(3);

    tokio::select! {
        _ = stats_handle => {
            info!("Statistics task finished");
        }
        _ = tokio::time::sleep(shutdown_timeout) => {
            warn!("Statistics task did not finish within timeout, continuing shutdown");
        }
    }

    match client_failure {
        // The client task has already ended, so its shutdown arm can't close the
        // shards. Close any still connected (and stop queued ones booting) before
        // exiting. Bounded: serenity waits 5s on each shard whose runner already
        // died (6s lets the usual single one finish), and the process exit closes
        // whatever is left anyway.
        Some(error) => {
            if tokio::time::timeout(
                Duration::from_secs(6),
                shard_manager_for_exit.shutdown_all(),
            )
            .await
            .is_err()
            {
                warn!("Not every shard closed within 6s, exiting anyway");
            }
            Err(error)
        }
        None => {
            // Don't wait for Discord client - it will shut down when the process exits
            // Just give it a moment to clean up, but don't block shutdown
            tokio::select! {
                _ = client_handle => {
                    info!("Discord client finished");
                }
                _ = tokio::time::sleep(Duration::from_millis(500)) => {
                    info!("Discord client shutdown - continuing with process exit");
                }
            }

            info!("Graceful shutdown completed");
            Ok(())
        }
    }
}

/// Start the client with proper shard strategy implementation
async fn start_client_with_shard_strategy(
    mut client: Client,
    strategy: &str,
    shard_count: u32,
    shard_start: u32,
    total_shards: u32,
) -> Result<()> {
    let started = match strategy {
        "single" => {
            info!("Starting single shard");
            client.start().await
        }
        "autoshard" => {
            warn!(
                "Shards will start sequentially (~{} minutes total)",
                startup_seconds(shard_count) / 60
            );
            warn!("For faster startup, consider reducing SHARD_COUNT to 64-128 shards");
            info!("Starting with autosharding - {} shards", shard_count);
            // start_autosharded is start_shards with Discord's count, asked for again
            client.start_shards(shard_count).await
        }
        "manual" => {
            if shard_count == 1 {
                info!("Starting single shard");
                client.start().await
            } else {
                warn!(
                    "Shards will start sequentially (~{} minutes total)",
                    startup_seconds(shard_count) / 60
                );
                warn!("For faster startup, consider using multi-process sharding");
                info!(
                    "Starting {} shards manually (0 to {})",
                    shard_count,
                    shard_count - 1
                );
                // Not start_shard_range: its inclusive end would also boot an invalid shard
                // `shard_count` (see the multi_process arm). start_shards boots 0..shard_count.
                client.start_shards(shard_count).await
            }
        }
        "multi_process" => {
            // Serenity's `start_shard_range` takes a `Range` but treats `range.end` as
            // inclusive (`init = end - start + 1`; its docs say `4..7` starts "shards 4
            // through 7"), so this boots shard_start..=end_shard, which is
            // SHARD_COUNT + 1 shards. Deployments set SHARD_COUNT one lower to compensate.
            // E.g. SHARD_START=208, SHARD_COUNT=15 boots 208..=223 (16 shards).
            let end_shard = shard_start + shard_count;

            info!(
                "Starting shard range {} to {} ({} shards) out of {} total",
                shard_start,
                end_shard,
                shard_count + 1,
                total_shards
            );
            info!(
                "This process will take ~{} seconds to start",
                startup_seconds(shard_count)
            );

            client
                .start_shard_range(shard_start..end_shard, total_shards)
                .await
        }
        _ => {
            error!("Unknown shard strategy: {}", strategy);
            Err(SerenityError::Other("Unknown shard strategy"))
        }
    };
    started.context("Discord client stopped")
}

async fn setup_signal_handlers(shutdown_tx: broadcast::Sender<()>) {
    let (mut sigterm, mut sigint) = match (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) {
        (Ok(sigterm), Ok(sigint)) => (sigterm, sigint),
        (Err(e), _) | (_, Err(e)) => {
            // Returning would start a shutdown (main awaits this), so keep
            // running and fall back to Ctrl+C; if even that can't be awaited,
            // wait for the process to be killed.
            error!("Failed to register signal handlers: {}", e);
            if let Err(e) = tokio::signal::ctrl_c().await {
                error!("Failed to listen for Ctrl+C: {}", e);
                std::future::pending::<()>().await;
            }
            info!("Received Ctrl+C");
            if let Err(e) = shutdown_tx.send(()) {
                error!("Failed to send shutdown signal: {}", e);
            }
            return;
        }
    };

    select! {
        _ = sigterm.recv() => {
            info!("Received SIGTERM");
        }
        _ = sigint.recv() => {
            info!("Received SIGINT");
        }
        _ = tokio::signal::ctrl_c() => {
            info!("Received Ctrl+C");
        }
    }

    // Send shutdown signal to all tasks
    if let Err(e) = shutdown_tx.send(()) {
        error!("Failed to send shutdown signal: {}", e);
    }
}

/// The shard range a multi-process instance booted, as main settled it from
/// `SHARD_START`, `SHARD_COUNT` and `TOTAL_SHARDS`. `shard_count` is one less
/// than the shards run (see the `multi_process` arm of
/// `start_client_with_shard_strategy`).
#[derive(Debug, Clone, Copy)]
struct ProcessShardRange {
    shard_start: u32,
    shard_count: u32,
    total_shards: u32,
}

/// Every 15 minutes, write this process's server count and memory use to the
/// database: one `process_stats` row when main booted a multi-process shard
/// range (`multi_process`), one `shard_stats` row per connected shard
/// otherwise. Warns about every shard in `expected_shards` that is not
/// connected: one dropped shard takes the bot offline in every server on it,
/// and nothing else in the logs shows it. Runs until a shutdown is broadcast.
async fn collect_shard_stats_with_shutdown(
    db: Arc<database::Database>,
    guild_counts: Arc<GuildCounts>,
    shard_manager: Arc<ShardManager>,
    expected_shards: std::ops::Range<u32>,
    multi_process: Option<ProcessShardRange>,
    mut shutdown_rx: broadcast::Receiver<()>,
) -> Result<()> {
    let mut interval = interval(Duration::from_secs(900)); // 15 minutes

    // Create system info once and only refresh our specific process
    // Without sysinfo the stats still record, with memory at 0
    let mut system = System::new()
        .inspect_err(|e| warn!("Failed to initialize sysinfo; memory will show 0: {e}"))
        .ok();
    let current_pid = Pid::from_u32(std::process::id());

    // One row per shard range, stable across restarts. It held the PID, so a
    // restarted container added a second row while the old one lived on until
    // the stale-row cleanup, and bot-info's totals counted that process twice.
    let process_id = match multi_process {
        Some(range) => format!("process_{}", range.shard_start),
        None => "single_process".to_string(),
    };

    info!(
        "Statistics collection mode: {}",
        if multi_process.is_some() {
            "multi-process"
        } else {
            "single-process"
        }
    );
    if multi_process.is_some() {
        info!("Process ID: {}", process_id);
    }
    // Rows from before the stable ID (`process_<start>_<pid>`), or in
    // single-process mode rows for shards this process no longer runs, are
    // removed after this process's first write, not at startup: removing them
    // first left the range out of bot-info and topgg.sh until that write.
    let mut stale_rows_removed = false;

    // The first tick fires at once, before the guild counts have loaded; it
    // replaced this range's full count with a near-empty one. Skip it, so the
    // last full count stands until a real one replaces it.
    interval.tick().await;

    loop {
        select! {
            _ = interval.tick() => {
                // Continue with stats collection
            }
            _ = shutdown_rx.recv() => {
                info!("Statistics collection received shutdown signal");
                break;
            }
        }

        // Only refresh our specific process memory usage instead of scanning all system processes
        if let Some(system) = system.as_mut() {
            system.refresh_processes(ProcessesToUpdate::Some(&[current_pid]), false);
        }

        // Copy what the stats need and release the runners lock before any
        // database await: the ShardManager and every `ready` handler wait on it.
        let (total_shards_in_process, connected_shards, unhealthy_shards) = {
            let runners = shard_manager.runners.lock().await;
            let connected: Vec<ShardId> = runners
                .iter()
                .filter(|(_, runner)| runner.stage == serenity::gateway::ConnectionStage::Connected)
                .map(|(&shard_id, _)| shard_id)
                .collect();
            // Serenity removes a shard from `runners` while it restarts it, and a
            // shard that never came back stays missing, so check every expected ID
            let unhealthy: Vec<String> = expected_shards
                .clone()
                .filter_map(|shard_id| match runners.get(&ShardId(shard_id)) {
                    Some(runner)
                        if runner.stage == serenity::gateway::ConnectionStage::Connected =>
                    {
                        None
                    }
                    Some(runner) => Some(format!("{shard_id} ({})", runner.stage)),
                    None => Some(format!("{shard_id} (not running)")),
                })
                .collect();
            (runners.len(), connected, unhealthy)
        };
        // Before the empty-process skip below, so a process that lost every shard still warns
        if !unhealthy_shards.is_empty() {
            warn!(
                "{} of {} shards not connected: {}",
                unhealthy_shards.len(),
                expected_shards.len(),
                unhealthy_shards.join(", ")
            );
        }
        if total_shards_in_process == 0 {
            continue;
        }

        // Calculate memory once for all shards (they share the same process)
        let memory_usage = system
            .as_ref()
            .and_then(|system| system.process(current_pid))
            .map_or(0.0, |process| process.memory() as f64 / 1024.0 / 1024.0); // KB to MB

        // Get total guild count more efficiently
        let total_guilds = guild_counts.totals().0 as i32;

        if let Some(range) = multi_process {
            // Multi-process mode: Use process_stats table
            let shard_start = range.shard_start as i32;
            let shard_count = range.shard_count as i32;
            let total_shards = range.total_shards as i32;

            // Update process stats
            if let Err(e) = db
                .update_process_stats(
                    &process_id,
                    shard_start,
                    shard_count,
                    total_shards,
                    total_guilds,
                    memory_usage,
                )
                .await
            {
                error!("Failed to update process stats: {}", e);
            } else if !stale_rows_removed {
                match db.remove_stale_process_rows(&process_id, shard_start).await {
                    Ok(()) => stale_rows_removed = true,
                    Err(e) => warn!("Failed to remove stale process stats: {}", e),
                }
            }

            // In multi-process mode, we only use process_stats table
            // Individual shard stats are not needed since process_stats contains all the information

            // Prune rows from processes that stopped writing (45 minutes unwritten)
            if let Err(e) = db.cleanup_old_process_stats().await {
                warn!("Failed to cleanup old process stats: {}", e);
            }

            // Log summary for this process
            info!(
                "Process stats: {}/{} shards connected ({}-{}), {} servers, {:.2} MB memory",
                connected_shards.len(),
                shard_count + 1,
                shard_start,
                shard_start + shard_count,
                total_guilds,
                memory_usage
            );
        } else {
            // Single-process mode: Use existing shard_stats table
            let guilds_per_shard = if total_shards_in_process > 0 {
                total_guilds / total_shards_in_process as i32
            } else {
                0
            };

            // Process shards more efficiently
            let mut wrote_any = false;
            for &shard_id in &connected_shards {
                // Approximate guild distribution instead of expensive per-shard calculations
                let shard_guild_count = if shard_id.0 == 0 {
                    // Shard 0 gets any remainder
                    guilds_per_shard + (total_guilds % total_shards_in_process as i32)
                } else {
                    guilds_per_shard
                };

                // Only shard 0 reports memory usage to avoid duplication in database
                let shard_memory = if shard_id.0 == 0 { memory_usage } else { 0.0 };

                if let Err(e) = db
                    .update_shard_stats(shard_id.0 as i32, shard_guild_count, shard_memory)
                    .await
                {
                    error!("Failed to update shard {} stats: {}", shard_id.0, e);
                } else {
                    wrote_any = true;
                }
            }

            // expected_shards starts at 0 here, so shard 0's row (which holds
            // the memory figure) always stays
            if wrote_any && !stale_rows_removed {
                match db
                    .remove_shard_stats_outside(
                        i32::try_from(expected_shards.end).unwrap_or(i32::MAX),
                    )
                    .await
                {
                    Ok(()) => stale_rows_removed = true,
                    Err(e) => warn!("Failed to remove stale shard stats: {}", e),
                }
            }

            // Log summary every 15 minutes (same as stats collection interval)
            info!(
                "Stats summary: {}/{} shards connected, {} servers, {:.2} MB memory",
                connected_shards.len(),
                expected_shards.len(),
                total_guilds,
                memory_usage
            );
        }
    }

    info!("Statistics collection loop ended");
    Ok(())
}

/// Helper function to get the actual count of connected shards from the shard manager
async fn get_connected_shard_count(ctx: &Context) -> u32 {
    // Access the shard manager from the context data
    let data = ctx.data.read().await;

    if let Some(shard_manager) = data.get::<ShardManagerContainer>() {
        let runners = shard_manager.runners.lock().await;

        // Count shards that are actually in Connected state
        runners
            .values()
            .filter(|runner| runner.stage == serenity::gateway::ConnectionStage::Connected)
            .count() as u32
    } else {
        // Fallback if we can't access the shard manager
        warn!("Could not access shard manager to count connected shards");
        0
    }
}
