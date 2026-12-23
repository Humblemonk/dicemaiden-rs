# Contributing to Dice Maiden

Thanks for your interest in contributing! Dice Maiden is an open-source Discord dice rolling bot written in Rust. This guide covers everything you need to get started.

---

## Table of Contents

- [Getting Started](#getting-started)
- [Development Setup](#development-setup)
- [Project Structure](#project-structure)
- [Making Changes](#making-changes)
- [Adding a New Game System](#adding-a-new-game-system)
- [Testing](#testing)
- [Code Standards](#code-standards)
- [Submitting a Pull Request](#submitting-a-pull-request)

---

## Getting Started

1. **Fork** the repository on GitHub
2. **Clone** your fork locally:
   ```bash
   git clone https://github.com/YOUR_USERNAME/dicemaiden-rs.git
   cd dicemaiden-rs
   ```
3. **Create a feature branch**:
   ```bash
   git checkout -b my-feature
   ```

### Requirements

- Rust 1.95+ (see `rust-version` in `Cargo.toml`)
- A Discord bot token (for manual testing; not needed to run the test suite)
- SQLite (the bot creates the database automatically)

---

## Development Setup

```bash
# Copy the example environment file
cp env.example .env
# Edit .env and add your Discord bot token if you want to run the bot locally

# Build
cargo build

# Run all tests (no token required)
cargo test

# Run one test while iterating
cargo test --test game_systems_tests <test_name>

# Run with logging
RUST_LOG=debug cargo run
```

When running the bot locally for manual testing, set `GUILD_ID` in your `.env` to your test server's ID. This registers slash commands instantly to that guild rather than waiting up to an hour for global propagation.

---

## Project Structure

```text
src/
├── main.rs             # Entry point, Discord client setup, sharding
├── database.rs         # SQLite shard statistics — prepared statements only
├── guild_counts.rs     # Server/member counts for stats (no Serenity cache)
├── help_text.rs        # Shared help text for all help commands
├── shard_env.rs        # Sharding environment variables, checked before startup
├── lib.rs              # Exposes internals to the test suite
├── dice/
│   ├── mod.rs          # Core types (DiceRoll, RollResult, Modifier) and result formatting
│   ├── parser.rs       # Expression string → Vec<DiceRoll>; syntax validation
│   ├── roller.rs       # Roll execution and modifier application → Vec<RollResult>
│   ├── budget.rs       # Per-request dice cap (50,000)
│   ├── rng.rs          # Cryptographically secure RNG, multiple entropy sources
│   └── aliases.rs      # Game system shorthand → standard expression expansion
└── commands/
    ├── mod.rs          # Command exports, CommandResponse type
    ├── roll.rs         # Roll command and its reply
    ├── help.rs         # Topic-based help
    └── purge.rs        # Message purge with permission checking
tools/                  # Release diff and operator spot-check scripts
```

Test files live in `tests/` — see [Testing](#testing) below.

---

## Making Changes

### Before you write any code

**Dice syntax is a public API.** This bot runs on hundreds of thousands of servers, and a silently changed roll result is the worst possible bug. Never change the behavior of an existing expression unless the change is explicitly requested. If your change *might* alter existing behavior and you're unsure, raise the compatibility question in your PR or an issue instead of deciding yourself.

Read [`roll_syntax.md`](roll_syntax.md) to understand the existing dice syntax. The parser uses **prefix matching**, so new syntax identifiers must not overlap with — or be a prefix of — any existing ones. Conflicts are a real risk and can silently break unrelated rolls.

### Is anyone going to roll this?

Before you change how an input behaves, ask whether someone playing that game would actually type it at the table. The evidence is the documented syntax (`roll_syntax.md`, `/help`, the original Ruby DiceMaiden readme) and the game's own rules for modifying a roll. Documented forms, the game's normal rolls and the mistakes players genuinely make deserve a proper fix. Raw internal tokens that only alias expansion produces (`2d1 sw8`, `1d6 sil3`), and modifier combinations the game gives no meaning to, are not bugs unless they crash, hang or overflow, so don't go looking for them or spend time fixing them. If you are changing nearby code anyway, refuse them with a clear error rather than designing behavior for them. A number in an alias that the game's rules give no effect is not a bug either, when the roll is still correct by those rules and the reply shows what was rolled: `5hsh` rolls the 3d6 to-hit roll it says, and `wng w2 4d6 !soak` has no Wrath die because the rulebook gives soak rolls none. Math the user typed never counts as such a number, and neither does a number where another value would change the roll: `2hsn2` may be a typo of `2hsn1` and lose its half die, so it is refused, while `3hsh2` rolls exactly what `3hsh1` does. If it is unclear which side an input falls on, say so in your PR rather than building for it.

A change to how a game system rolls needs the publisher's rulebook or SRD behind it, read directly — fan wikis, transcriptions and search summaries have been wrong before. If you can't reach an official source, open an issue describing what you suspect instead of changing the code.

When you review code, look for the serious bugs before anything else. The worst kind can bring the bot down or be abused by a user: a roll that crashes or hangs, a startup that fails in one of the sharding modes, a reply that pings a whole server, or `/purge` deleting without permission. Next come rolls a player would really type that silently give the wrong result, and documented rolls that stop working. After those, minor bugs in rolls people do make, such as a misleading message, a wrong display or a stats figure that is off. Last of all are tidying and documentation. Inputs nobody would type aren't on this list at all, unless one crashes or hangs the bot, which puts it at the top. Wrong stats or display that only appears under contradictory sharding settings (`USE_AUTOSHARDING` together with `SHARD_START`) is operator misconfiguration, not a bug, unless it crashes shards or damages another process's data. Zero bugs means none of these known in rolls players actually make. Every finding names the roll a player would type and the evidence that they would (`roll_syntax.md`, `/help`, the Ruby readme, the rulebook); fuzz, grid and oracle output is a lead, not a finding, and from it only a crash or hang counts unless a player would type that roll. Deliberate design, feature requests, suspicions waiting on a rulebook and rules-correct rolls that ignore an alias number with no effect (see above) don't count. Neither does a refused roll whose error is true but general and doesn't hint at the fix (`1d20 + 5 # note` says "Unknown modifier: `#`"): that is an idea for a better message, listed separately, and it never stops a bug hunt from counting as clean. An error that is false or misleading, or suggests a roll that is itself refused, is still a bug. Another bot's syntax (Roll20, Avrae) isn't documented syntax, so it fails the check above. Mention the minor and last-place findings briefly, and agree on them before spending time on fixes.

If your PR changes how rolls are parsed, rolled or displayed, or touches startup or `/purge`, paste the output of `tools/diff-vs-release.sh` into the PR description along with what you meant the change to do. The reviewer judges the code from that evidence and the diff, so there's no need to argue that it's correct.

### Data flow

```text
src/dice/aliases.rs → src/dice/parser.rs → src/dice/roller.rs → src/dice/mod.rs (formatting) → src/commands/roll.rs → Discord message
```

Alias expansion happens **before** parsing — `aliases.rs` output is an ordinary expression
string that the parser treats no differently from one a user typed by hand.

### Display formatting constraints

Discord enforces a hard message length cap (2000 characters). If you touch formatting in `src/dice/mod.rs` or `src/commands/roll.rs`, output must stay within the cap even for large roll sets — prefer truncation with a notice over a failed send. Existing formatting code shows the established fallback pattern.

### Mandatory quality check

Run this before every commit and before opening a PR. All three must pass — no exceptions:

```bash
cargo clippy -- -D warnings && cargo fmt --check && cargo test
```

### Copypaste check (JSCPD)

The project standard is **zero** clones: any copy of 5 or more lines (50+ tokens) has to go. The `clones` job in `.github/workflows/gates.yml` enforces it on GitHub (super-linter's own JSCPD config only fails above 3% duplication); run the same check locally before opening a PR:

```bash
npx jscpd@3 --threshold 0 --min-lines 5 --min-tokens 50 --max-lines 20000 --max-size 10mb src tests
```

The `--max-*` flags matter — without them JSCPD skips `roller.rs` (too large) and `parser.rs` (too many lines), reporting a clean run that means nothing.

The fix is never to reword the copy — extract the shared part. See [Shared helpers](#shared-helpers) below.

---

## Adding a New Game System

Follow this sequence exactly — do not skip or reorder steps:

1. **`src/dice/aliases.rs`** — add the alias expansion function
2. **`src/dice/mod.rs`** — add the `Modifier` enum variant
3. **`src/dice/parser.rs`** — add parsing logic in `split_combined_modifiers` and `parse_modifiers_from_part`
4. **`src/dice/roller.rs`** — add roll execution logic
5. **`src/dice/mod.rs`** — add display logic to `RollResult`'s formatting, if the dice, total and notes the roller sets aren't enough
6. **`tests/game_systems_tests.rs`** — add tests following existing patterns
7. **`roll_syntax.md`** — document the new syntax

**Do not start by copypasting the nearest existing handler.** That is how this codebase accumulated 60 JSCPD clones. Start from the shared helpers below and write only what is genuinely specific to the new system.

### Shared helpers

Each of these exists because the same block had been pasted between 2 and 10 times. If you are about to write something resembling the left column, the right column already does it:

| Instead of writing | Call |
|---|---|
| The 30-field `RollResult { .. }` literal | `RollResult::from_dice(&dice)` — or `RollResult { field: x, ..RollResult::from_dice(&dice) }` when a field differs |
| A loop applying `+ - * /` to `result.total` | `apply_arithmetic_modifiers(&dice.modifiers, &mut result.total)` |
| `matches!(m, Modifier::Add(_) \| Modifier::Subtract(_) \| ...)` | `is_arithmetic_modifier(m)`, or `ArithmeticOp::from_modifier(m)?` when the operand is needed |
| Rolling `+2d6`-style operands into an expression | `apply_dice_operand(..)` / `apply_modifier_expression(..)` |
| A roll-and-explode-while-max loop | `roll_exploding_die(rng, sides)` |
| A `DiceGroup` literal | `push_dice_group(result, description, rolls, modifier_type)` |
| Keep/drop index bookkeeping | `indexed_rolls(result)` + `partition_kept_dice(result, &kept)` |
| A d10 crit/fumble explosion tail (Cyberpunk Red, Witcher) | `finalize_d10_explosion(..)` |
| Building `Set 1..N` copies, or roll-set parsing | `build_roll_set(..)` / `try_parse_roll_set(..)` |
| `result.total += x` once the user's math is applied | `result.total.checked_add(x).ok_or_else(result_too_large)?` — `+=` wraps silently in a release build |
| A loop that adds dice to a pool (explosions, implosions, rerolls) without a fixed bound | `budget::charge(n)?` before each draw: the request-wide 50,000-dice budget (`dice/budget.rs`). `roll_dice_with_rng` already charges the written count |
| A roller that reads only part of a roll (rolls its own dice, ignores keep/explode/targets, dice operands or `*`) | An entry in `system_roll` (`parser.rs`): `validate_system_rolls` refuses what the roller ignores, so nothing a user typed is silently dropped |

If a new system needs *almost* the same behavior as an existing helper, add a parameter rather than a second copy of the function — see `RerollDirection` (`r` vs `rg`) and `MathModifierRules` (standard vs post-division), each of which replaced a near-identical twin function. Document why the two paths differ; that difference is usually load-bearing.

### Modifier ordering rules

- **`adv#`/`dis#` drop before exploding; `d#`, `k#`, `kl#` and `km#` run after it.** Dice dropped by `adv#`/`dis#` never explode. Both orders are intentional and tested. Do not change them.
- Multi-character prefixes (`ie`, `irg`, `irx`, `ir`, `km`, `kl`, `tl`, `rg`, `rx`) must be matched **before** their single-character counterparts (`e`, `r`, `k`, `t`).
- The ordered pattern lists are the `COMBINED_MODIFIER_PATTERNS`, `SPLIT_MODIFIER_PATTERNS`, and `MODIFIER_START_PATTERNS` statics in `parser.rs`. They are ordered lists rather than sets because the order is load-bearing — never sort or dedupe them.
- **Math does not mean the same thing next to every modifier.** Next to `k`, `e`, `r` and friends it changes the total. Written before a success target (`t`, `tl`, `t#ds#`, the 2d20 test) it is added to each die; written after one it changes the success count. With `f#` alone, math after it and a number in front of the dice are refused, and with `b#` alone math after it is refused once math also comes before. Math between two counts is refused. Other game systems each decide for themselves, and `system_roll` refuses what they ignore. So before the parser moves math around a modifier, read how `roller.rs` handles that modifier — the names of enums and helpers are not a reliable guide, and two regressions in 1.8.2 came from trusting them. `AGENTS.md` has this as a table.

---

## Testing

Tests live in `tests/`:

| File | Purpose |
|---|---|
| `unit_tests.rs` | Core dice logic, parsing, rolling |
| `game_systems_tests.rs` | All game system tests |
| `integration_tests.rs` | End-to-end functionality |
| `performance_tests.rs` | Performance and limit testing, and the regex-hoisting lint |
| `snapshot_tests.rs` | Golden snapshots pinning observable behavior |
| `property_tests.rs` | Rules every roll must follow, checked on the whole corpus, and one-space slips in documented rolls |
| `database_tests.rs` | Statistics persistence |
| `fuzz_tests.rs` | Mutation fuzzer, run on demand (`--ignored`) and in CI |
| `release_diff.rs` | Roll dump used by `tools/diff-vs-release.sh` (`--ignored`) |
| `common/` | Helpers shared by `snapshot_tests.rs`, `property_tests.rs` and `release_diff.rs` |

### Snapshot tests

Dice syntax is a public API, and a silently changed roll result is the worst bug this project can ship. `snapshot_tests.rs` guards against that by pinning what users can observe for every expression in `tests/corpus/expressions.txt`:

- `snapshots/parse.snap` — the parsed form of every expression and every parse error, pinned exactly (parsing is deterministic)
- `snapshots/deterministic_rolls.snap` — for expressions whose dice cannot vary (`d1` pools), the full result *and* the formatted Discord output, pinned exactly
- `snapshots/outcomes.snap` — for randomly-rolling expressions, only what cannot vary with the dice: result count, success/failure, and exact error text
- `snapshots/seeded_rolls.snap` — every expression rolled at four fixed seeds, which pins the exact result for game systems whose dice are fixed by the rules rather than by what you type (Savage Worlds' trait die, Wrath & Glory's pool)
- `snapshots/ignored_numbers.snap` — expressions where adding a number changes nothing (`+ 0` and `+ 1000`, in front of the dice or after them, give the same output). The list is empty and must stay so: if your change adds a line, your change is dropping a number the user typed. Refuse a number the roller can't use rather than roll without it

**If you add or change syntax, add cases to `tests/corpus/expressions.txt`**: a happy-path expression, the boundary values of every numeric parameter, and a `d1` form (for example `4d1 k1`) so the roll is deterministic and lands in the exact-value snapshot. These tests only cover what the corpus contains — a keep-count bug at `k1` once slipped through because the corpus had `k2` but no `k1`.

If your change applies to a group of modifiers — anything matched by one predicate or one list of match arms — give each member of the group its own corpus line. A 1.8.2 bug affecting `f#` and `b#` went unnoticed because only `t#` was in the corpus.

If a snapshot fails, **read the diff before doing anything else**. Every changed line is a change your users will see. Once you have confirmed the change is intended:

```bash
UPDATE_SNAPSHOTS=1 cargo test --test snapshot_tests
```

Never regenerate a snapshot just to turn a red test green.

### Property tests

Snapshots pin what each corpus line does; they cannot say what it should do. `property_tests.rs` rewrites every corpus line in ways that must not change the roll and compares both from the same seed: a `! comment` added (the roll is unchanged and the comment shows as typed), capitals, extra spaces, glued math (`1d20+5`) and spaced math (`1d20 + 5`), a `; 1d1` part after it, a roll set of 3 (the first set rolls as the line alone), and `+ 7` (adds exactly 7 to the total or the success count, except in systems whose total is not the dice plus the math).

`snapshots/property_gaps.snap` lists every line that breaks a rule, with the rule and why. Like `ignored_numbers.snap` it is empty and must stay so: a new line is a roll your change broke, not a snapshot to regenerate. When you add a rule, fix each line it lists before checking it in.

The same file also takes every roll shown in `roll_syntax.md` and `/help`, alone and with `+ 2` after it, and adds or leaves out one space at each position. The slip must be refused, roll the same, or roll what it now says: a number on its own after a roll is `+ N`, and in front of one it is a roll set. `snapshots/space_slips.snap` lists the rest, which players would get as a wrong result without a warning (`gb 3 d8` once added a d20). A new line means your change, or a roll you documented, misreads a slip: refuse it or roll what was meant. A line may stay only when both words are documented on their own (`2d6 i e6` implodes and explodes) or the user accepts it.

Snapshots only see the corpus. To see everything a parser or roller change does, compare it against the last commit:

```bash
tools/diff-vs-release.sh HEAD      # or a release tag, e.g. v1.8.1; defaults to the latest v* tag
```

The script builds the other version in a temporary worktree and rolls the same expressions in both: the corpus, each corpus line with numbers and math around it, and a grid of modifier families with math before and after. It groups the differences by shape, most dangerous first (results that changed, then rolls that now fail, then rolls that now work), and exits 1 if a roll that worked in the other version now gives a different result or an error (2 means it couldn't build or roll one of the trees, and the reason is printed). Explain every changed shape in your commit message. Tag each release when it ships (`git tag -a v1.8.2`) so the next one has something to compare against. On a GitHub pull request, the `release-diff` job puts this report against the last tag in the job summary; it fails only if a tree can't build or roll, so read the summary.

Snapshots and the release diff only check expressions someone wrote down. To find the ones nobody did, run the mutation fuzzer before a release and after adding or changing a game-system handler:

```bash
cargo test --test fuzz_tests -- --ignored --nocapture    # FUZZ_ITERS=200000 FUZZ_SEED=2 to go deeper
```

It builds expressions from corpus lines (boundary numbers, spliced tokens, extra math) and reports panics, hangs and over-limit replies with the seed that reproduces each. A debug build traps integer overflow, so arithmetic that would wrap silently in production shows up as a panic. It is not part of `cargo test`, but CI runs it at three fixed seeds (`.github/workflows/gates.yml`). Adding a corpus line changes what it generates, so a CI fuzz failure can land on an unrelated change: it is still a real bug. Fix what it finds and add those expressions to the corpus.

`seeded_rolls.snap` is sensitive to the order dice are drawn from the generator, so an internal change that draws them in a different order rewrites it without altering anything a user sees. `deterministic_rolls.snap` is not sensitive to that. If both move, behavior changed; if only the seeded one moves, it did not.

Use **table-driven tests** — this is the established pattern in the project:

```rust
let cases = vec![
    ("4d6k3", expected_output_a),
    ("2d10e ! Fire damage", expected_output_b),
];
for (input, expected) in cases {
    // assert...
}
```

Write tests **before** or **alongside** your implementation — not after.

### What sufficient coverage looks like

New syntax or game systems need cases for **all** of the following:

- The happy path
- Combination with common modifiers
- Comments (`! text`)
- Roll sets
- Boundary and limit values

**Bugfixes must ship with the roll that exposed the bug**, added alongside the fix: a corpus line in `tests/corpus/expressions.txt`, or a test when the corpus can't state the rule.

### Every test must be able to fail

- If all you want to check is that an expression parses, fails, or produces a result, add it to `tests/corpus/expressions.txt` instead of writing a test. The snapshots pin that more precisely than an `is_ok()` ever could. Tests are for rules the corpus cannot express: an exact total, an order that must not matter, a note that must appear.
- Random dice make for tests that pass by luck. Roll at fixed seeds (`roll_across_seeds` in `game_systems_tests.rs`, `create_seeded_rng` elsewhere), assert on every result, and when a branch matters, assert the sweep reached it. A test that wraps its check in `if let Ok`, only prints, or asserts inside a branch the dice may never take checks nothing.

### Keep test loops out of the clone detector

The table changes between tests; the loop body usually does not. A pasted assertion loop is the most common source of JSCPD clones in this repository.

- `tests/game_systems_tests.rs` has a `HELPER FUNCTIONS` section at the top. Use it, and add to it rather than pasting a loop: `roll_one`, `assert_labelled_roll_sets`, `assert_alias_matches_expansion`, `assert_success_alias`, `assert_no_prefix_conflicts`, `assert_kept_and_dropped`, `assert_valid`, `assert_invalid`.
- Keep each test file to its own purpose. A game system's mechanics are tested in `game_systems_tests.rs` **only** — re-testing the same scenarios in `integration_tests.rs` creates a cross-file clone, and cross-file clones cannot be fixed with a local helper because each test file compiles as its own crate.

---

## Code Standards

### Required

- Write for Rust edition 2024 and use its features — no workarounds to keep code building on edition 2021
- Return `anyhow::Result<T>` from all fallible functions
- Use `?` for error propagation — avoid deep `match`/`if let` nesting
- Use `tracing::{info!, warn!, error!, debug!}` for all logging
- All randomness goes through `src/dice/rng.rs` — never instantiate ad-hoc RNGs elsewhere
- Hoist every regular expression into a `static NAME: Lazy<Regex>` (or `Lazy<Vec<Regex>>` for an ordered list) — see below

### Forbidden

| Forbidden | Use instead |
|---|---|
| `unwrap()` / `expect()` in production paths (a static regex's compile `expect` is fine) | `?` and `anyhow::Result` |
| `panic!()` outside tests | Propagate the error |
| `println!()` | `tracing::info!` |
| `todo!()` / `unimplemented!()` in final code | Implement it or leave it out |
| String concatenation in SQL | Prepared statements only |
| Ad-hoc RNGs (`rand::rng()`, etc.) | `src/dice/rng.rs` |
| Unnecessary `.clone()` | Prefer borrowing |
| `Regex::new` inside a function | A `static NAME: Lazy<Regex>` |
| Vendoring or `[patch]`-ing a crate to close a security advisory | Report it with the upstream fix; an accepted risk goes in `.cargo/audit.toml` with its reason |
| A copypasted block of 5+ lines | A shared helper (the JSCPD check must report 0 clones) |

### Why regexes must be hoisted

Compiling a regular expression costs roughly 35µs; matching with an already-compiled one costs about 1µs.
The parser evaluates ~20 patterns per input token, so compiling per call made a single legal
966-character roll cost 165ms of CPU. Because `parse_and_roll` runs synchronously on the
gateway runtime, that time held tokio worker threads and left Serenity's shard runners
unpolled until their heartbeats failed — taking every shard in the process offline.

`tests/performance_tests.rs` enforces this with a source lint. If you add a source file that
builds regexes, add it to the list in that test.

### Style

- Meaningful names: `dice_count` not `n`, `shard_id` not `id`
- A missed `Modifier` arm silently ignores a modifier, so a wildcard `_` is acceptable only when it cannot do that: a match that extracts particular variants (such as `ArithmeticOp::from_modifier`), or an arm that returns an error. The stage dispatchers in `roller.rs` (dice, keep/drop, game systems) do pass other stages' modifiers through `_`; there, the tests a new game system must add to `game_systems_tests.rs` are what fail when its roller arm is missing
- Delete replaced code — do not leave old and new implementations side by side
- No versioned function names (`process_v2`, `handle_new`)

### Docs to keep in sync

- `roll_syntax.md` — update with any syntax change. It shows what a user can type, so leave out notes about which inputs report an error
- `src/help_text.rs` — update the `/help` text when syntax a user would look up there changes
- `doc/CHANGELOG.md` and `version` in `Cargo.toml` — update for every release. The changelog is written for end users: skip dependency bumps unless one is a security fix they should know about
- `env.example` — update when adding or changing an environment variable
- `README.md` — update if your change affects env vars, commands, or deployment
- `AGENTS.md` — the same rules for coding agents; mirror any rule you change here

---

## Submitting a Pull Request

1. Ensure `cargo clippy -- -D warnings && cargo fmt --check && cargo test` all pass
2. Ensure `npx jscpd@3 --threshold 0 --min-lines 5 --min-tokens 50 --max-lines 20000 --max-size 10mb src tests` reports 0 clones
3. If you added a game system, confirm `roll_syntax.md` is updated
4. Keep your PR focused — one feature or fix per PR
5. Write a clear description of what you changed and why
6. Reference any related issues (e.g., `Closes #123`)

PRs that fail the quality check or lack tests for new functionality will be asked to revise before review.

---

## Questions?

- Open an issue for bugs or feature requests
- Join the [Discord community](https://discord.gg/AYNcxc9NeU) for discussion
- Check [`roll_syntax.md`](roll_syntax.md) for the full dice syntax reference
