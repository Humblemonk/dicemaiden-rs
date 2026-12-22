# dicemaiden-rs

Discord dice-rolling bot in Rust (Serenity), a rewrite of the Ruby DiceMaiden, running on
500,000+ servers. Single binary, SQLite for shard statistics, slash commands `/roll`, `/r`,
`/help`, `/purge`. Correctness and backward compatibility of dice syntax outweigh cleverness:
**a silently changed roll result is the worst possible bug.**

## Commands

```
cargo clippy -- -D warnings && cargo fmt --check && cargo test    # all must pass before done
cargo test --test game_systems_tests <test_name>                  # one test while iterating
UPDATE_SNAPSHOTS=1 cargo test --test snapshot_tests               # regenerate golden snapshots
npx jscpd@3 --threshold 0 --min-lines 5 --min-tokens 50 --max-lines 20000 --max-size 10mb src tests
tools/diff-vs-release.sh HEAD                                     # every roll, working tree vs last commit
cargo test --test fuzz_tests -- --ignored --nocapture             # mutation fuzz: panics, hangs, long replies
```

- Tests need no Discord token. For live testing, set `GUILD_ID` in `.env` so slash commands
  register instantly.
- The clone standard is **zero**: the JSCPD command above must report 0 clones (5+ lines /
  50+ tokens) before done. `.github/workflows/gates.yml` enforces it on GitHub, alongside a
  fuzz run at three seeds and the release diff in the job summary; run all of them locally
  first. Keep the `--max-*` flags: without them JSCPD skips `roller.rs` and `parser.rs` and
  reports a clean run that means nothing.

## Architecture

Data flow: `dice/aliases.rs` (expands shorthand to a standard expression) → `dice/parser.rs`
(→ `Vec<DiceRoll>`) → `dice/roller.rs` (→ `Vec<RollResult>`) → `commands/roll.rs` (the
reply). Core types and result formatting live in `dice/mod.rs`; all randomness in `dice/rng.rs`;
the per-request dice cap in `dice/budget.rs`. `shard_env.rs` reads and checks the sharding
variables for `main.rs`.

## Parser Invariants (critical)

- Dice syntax is a public API. Never change the behavior of an existing expression unless
  explicitly asked; when in doubt, flag the compatibility question instead of deciding.
- The parser uses **prefix matching**. A new token that overlaps with or is a prefix of an
  existing one can silently break unrelated rolls — check every token in `roll_syntax.md` first.
- Multi-character prefixes (`ie`, `irg`, `irx`, `ir`, `km`, `kl`, `tl`, `rg`, `rx`) must
  match **before** their single-character counterparts (`e`, `r`, `k`, `t`). The
  `COMBINED_MODIFIER_PATTERNS`, `SPLIT_MODIFIER_PATTERNS`, and `MODIFIER_START_PATTERNS`
  statics are ordered `Vec<Regex>` for this reason. Never sort or dedupe them.
- **`adv#`/`dis#` drop before exploding; `d#`, `k#`, `kl#` and `km#` run after it.** Dice
  dropped by `adv#`/`dis#` never explode. Both orders are intentional and tested; do not
  change them.
- **Where math applies depends on the modifier, and only the roller knows.** Before the parser
  moves or groups math around a modifier, read that modifier's arm in `roller.rs`. Never infer
  from a name (`ModifierKind::System`, `find_target_modifier_positions`): both 1.8.2
  regressions came from that. Verified behavior:

  | Roll | Math written before the modifier | Math written after it |
  |---|---|---|
  | `k` `kl` `d` `e` `ie` `r` `adv` | total | total |
  | `t` `tl` `t#ds#` 2d20 test (`Modifier::sets_success_count`) | each die | success count |
  | `f#` without `t#` | each die | refused, leading number too |
  | `b#` without `t#` | each die | total; refused if math also comes before |
  | Between two targets | | refused |
  | Other game systems | read the arm; `validate_system_rolls` refuses what a system ignores | |

  A leading number (`4 + 4d10 t7`) goes on the success count of a success-counting roll, is
  refused on an `f#`-only roll and on an `f#`/`b#`-only roll with math before the target,
  and otherwise goes in front of the user's math. A roll's math is never silently dropped:
  the parser refuses what the roller would ignore.

## Real-Play Check

Before fixing or extending how a roll behaves, ask: **would a player of that game system type
this roll in an actual session?** Answer from evidence, not instinct: the documented syntax
(`roll_syntax.md`, the help text, the original Ruby DiceMaiden readme) and how the system's
rulebook modifies a roll (flat numbers, a bigger pool, rerolls).

- **Passes**: documented syntax and alias forms, the system's own rolls with the modifiers its
  rules use, and mistakes players really make (a typo, math they'd expect to work). Fix it
  properly.
- **Fails**: internal tokens only aliases produce (`2d1 sw8`, `1d6 sil3`, `3d6 mme2`) and
  combinations the system gives no meaning (`k1` on a keep-highest pool, `t7` on VtM, two
  targets on one roll, `2.9hsn`). Not a bug unless it panics, hangs or overflows (P0): don't
  hunt, report or fix it. When nearby code changes anyway, refuse it with a clear error
  rather than design behavior for it.
- An alias's number that the game's rules give no effect is not a bug when the roll is still
  rules-correct and the reply shows what was rolled (`5hsh` is the 3d6 to-hit it says;
  `wng w2 4d6 !soak` has no Wrath die by the rulebook). Math the user typed never qualifies,
  nor a number where another value does change the roll: `2hsn2` may be a typo of `2hsn1` and
  lose the half die, while `3hsh2` rolls what `3hsh1` does.
- Borderline? Report the finding with its verdict and let the user decide before building.
  Code reviews should give each finding a verdict too.
- Change how a game system rolls only from the publisher's rulebook or SRD, read directly.
  Fan wikis, transcriptions and search summaries don't count. With no official source, report
  the suspicion and leave the code alone.

## Code Review

**Severity.** Code reviews hunt for P0 and P1 first and rank findings by severity:

- **P0**: takes down shards or the bot, or lets a user abuse it: a panic or hang reachable from
  `/roll`, a startup failure in any sharding mode, mass pings, `/purge` acting without
  permission.
- **P1**: a silently wrong result, or a broken documented roll, on input that passes the
  real-play check.
- **P2**: a minor bug on input that passes the real-play check: a misleading message, wrong
  display or stats, a wrong result only in a rare corner of a real roll.
- **P3**: cleanup, docs and style. Input that fails the real-play check is not on this scale
  unless it panics, hangs or overflows, which is P0. Wrong stats or display that needs a
  contradictory sharding env (`USE_AUTOSHARDING` plus `SHARD_START`) is operator misconfig, not
  a bug, unless it crashes or hangs shards or damages another process's data.
- List P2 and P3 briefly; don't fix either without asking.

**Zero bugs** means zero known P0–P3 on rolls players actually make. Every finding names the
roll a player would type and the evidence that they would (`roll_syntax.md`, `/help`, the
Ruby readme, the rulebook). Fuzz, grid and oracle output is a lead, not a finding: from it
only a P0 counts, unless a player would type that roll. Not bugs: by-design decisions, feature
requests, operator misconfig, suspicions blocked on a rulebook, and a rules-correct roll whose
alias number has no effect (both in the Real-Play Check). **Ideas**, listed apart and never
counted against a clean hunt: a refused roll whose error is true but general, lacking a hint
toward the fix (`1d20 + 5 # note` says "Unknown modifier: `#`"). An error that is false or
misleading, or suggests a roll that is itself refused, is still a bug. Another bot's syntax
(Roll20, Avrae) is not documented syntax and fails the real-play check. A fix is the likeliest
source of new bugs (2.2.6's fixes brought in a P1 and a P2), so a P3 fix refuses rather than
redesigns. After two whole-codebase hunts in a row find nothing new, stop hunting; from then
on only a user report, a failing gate or a property gap starts bug work.

**Independent review.** Review a change to `parser.rs`, `roller.rs`, `aliases.rs`, roll output
in `dice/mod.rs` or `commands/roll.rs`, `main.rs` or `shard_env.rs` startup, `/purge`, or a release in a session
that didn't write it: give it the diff, the intent, and the evidence
(`tools/diff-vs-release.sh` output, the snapshot diff, fuzz results), not the author's
conclusions about whether the code is right. Docs- or test-only changes can skip this.

Pick the review's effort level from what the change can break, and always name it
(`/code-review <level>` in Claude Code); an omitted level silently reuses the last one typed.
Use only `low`, `medium` or `high`, never `xhigh`, `max` or `ultra`.

| Change | Level |
|---|---|
| A release (diff against the last `v*` tag); new or changed tokens (a new game system included), prefix matching, modifier order, where math applies; `main.rs`/`shard_env.rs` sharding startup; `/purge` permissions | `high` |
| Any other change to the files above: a fix inside one handler's arm, roll output formatting, a refactor `tools/diff-vs-release.sh` shows changes nothing | `medium` |
| Code outside those files, when you choose to review it | `low` |

Go up to `high` when `tools/diff-vs-release.sh` exits 1 or the snapshot diff has a line the
intent doesn't explain. Never go below `medium` on the files above.

## Adding a Game System

In order, no skipped steps: `aliases.rs` → `Modifier` variant in `dice/mod.rs` → `parser.rs`
(`split_combined_modifiers` and `parse_modifiers_from_part`) → `roller.rs` → result formatting in
`dice/mod.rs`, if notes aren't enough → `tests/game_systems_tests.rs` → `roll_syntax.md`.

**Do not start by copying the nearest handler** — that is how this codebase accumulated 60
JSCPD clones. Build from the shared helpers and write only what is specific to the new system:

- `RollResult::from_dice(&dice)`, `push_dice_group` — never hand-write those struct literals
- `apply_arithmetic_modifiers`, `is_arithmetic_modifier`, `ArithmeticOp::from_modifier` — `+ - * /`
- `apply_dice_operand`, `apply_modifier_expression` — `+2d6`-style dice operands
- `roll_exploding_die` — reroll while the die shows its maximum
- `indexed_rolls` + `partition_kept_dice` — keep/drop bookkeeping
- `finalize_d10_explosion` — d10 crit/fumble tails (Cyberpunk Red, Witcher)
- `build_roll_set`, `try_parse_roll_set` — roll sets and their parsing
- `checked_add(..).ok_or_else(result_too_large)?` — any arithmetic on `result.total` after the
  user's math is in it; a plain `+=` wraps in release (`1d6 + 2147483646 ess3`)
- `budget::charge(n)?` — before any draw that grows a pool without a fixed bound; one request
  may draw 50,000 dice (stacked `e` doubled the pool per `e` and took down the process)
- `system_roll` (`parser.rs`) — declare what the new roller ignores (other dice, keep/explode/
  targets, dice operands, numbers); `validate_system_rolls` refuses it instead of dropping it

`CONTRIBUTING.md` § Shared helpers is the canonical list; update it if a helper changes.
Behavioral variants belong in a parameter, never a twin function (see `RerollDirection`,
`MathModifierRules`) — and document *why* the paths differ.

## Testing

- `tests/snapshot_tests.rs` pins observable behavior for every expression in
  `tests/corpus/expressions.txt`. **When you add or change syntax, add corpus lines**: the
  happy path, the boundary values of every numeric parameter, and a `d1` form so the roll is
  pinned deterministically. (A `k1` bug once slipped through because the corpus only had `k2`.)
- When a change goes through a set of modifiers (a predicate, a list of match arms), add a
  corpus line for **every member**, not only the one you were fixing. The 1.8.2 `f#` bug hid
  behind corpus lines that only used `t#`.
- What each snapshot in `tests/snapshots/` pins: `parse.snap` — parsed form and every parse
  error, exactly; `deterministic_rolls.snap` — full result and Discord output of `d1` pools;
  `outcomes.snap` — for random rolls, only result count, success/failure, and error text;
  `seeded_rolls.snap` — exact results at four fixed seeds (covers systems with fixed dice,
  e.g. Savage Worlds, Wrath & Glory).
  `ignored_numbers.snap` lists every expression where an added `+ 0` vs `+ 1000` (leading or
  trailing) changes nothing. It is empty and must stay so: a line is a number your change
  started dropping; fix the change, don't regenerate.
  `property_gaps.snap` (`tests/property_tests.rs`) lists every corpus line that breaks a rule
  all rolls follow (a `! comment`, capitals, spacing, glued math, a `;` part, a roll set, or
  `+ 7` must not change the roll beyond the obvious). Same rule: it is empty, keep it so.
  `space_slips.snap` (same file) lists every documented roll that rolls something else with one
  space too many or too few (`gb 3 d8`). Refuse the slip or roll what was meant; a new line may
  stay only when both words are documented on their own (`i e6`) or the user accepts it.
- After regenerating snapshots, **read the diff** — every changed line is a change a user
  will see. Never regenerate just to turn a red test green.
- For any parser or roller change, run `tools/diff-vs-release.sh HEAD` and account for every
  changed shape in the commit message; it exits 1 when a roll that worked now differs or
  errors. It rolls the corpus plus generated variants (math
  around every line, a grid of modifier families) at fixed seeds in both trees. Before a
  release, run it against the last `v*` tag, and tag the release (`git tag -a vX.Y.Z`) when it
  ships.
- Run the fuzz test before a release and after adding or changing a game-system handler
  (`FUZZ_ITERS=200000` sweeps deeper). It mutates corpus lines and reports panics (debug builds
  trap the integer overflow release would wrap), hangs, and replies over the limit, each with a
  seed that reproduces it. CI runs 20,000 per seed at seeds 1, 7 and 13; a corpus edit
  reshuffles what it generates, so a CI fuzz failure can surface on an unrelated change and is
  still real. Fix each finding and add it to the corpus, which remains the regression guard.
- Signal: if only `seeded_rolls.snap` moved, RNG draw order changed but behavior did not; if
  `deterministic_rolls.snap` moved too, behavior changed.
- Tests are **table-driven** (`vec![(input, expected), ...]`). The table changes; the loop body
  does not. Use and extend the HELPER FUNCTIONS section at the top of `game_systems_tests.rs`
  instead of pasting assertion loops.
- New syntax needs cases for: happy path, common modifiers, comments (`! text`), roll sets,
  and boundary values. Write tests alongside the implementation.
- A bugfix ships with the roll that exposed it: a corpus line, or a test when the corpus
  can't state the rule.
- A roll that only has to parse, error, or give a result is a **corpus line, not a test**:
  the snapshots already pin it exactly. Write a test for a rule the corpus can't state.
- A test on random dice rolls at fixed seeds (`roll_across_seeds`, `create_seeded_rng`) and
  asserts on every outcome. Never `if let Ok`, a print, or a check that runs only on lucky dice.
- Game-system mechanics are tested in `game_systems_tests.rs` **only**. Repeating them in
  another test file creates a cross-file clone that no local helper can fix.

## Rust Rules

- Edition 2024 only: use its features (let chains) and never add edition-2021 workarounds,
  not even so an old release builds under `tools/diff-vs-release.sh`.
- Fallible functions return `anyhow::Result<T>`; propagate with `?`; avoid deep nesting.
- No `unwrap()`/`expect()` in production paths (a static regex's compile `expect` is fine), no
  `panic!()` outside tests, no `todo!()`/`unimplemented!()`, no `println!()` (use `tracing`).
- A `_` arm on `Modifier` only where it can't silently ignore one: in matches that pick out
  specific variants (`ArithmeticOp::from_modifier`, `net_advantage_level`), or an arm that
  errors. The roll-pipeline dispatchers in `roller.rs` skip other stages' modifiers with `_`;
  a new modifier with no arm there is caught by its own `game_systems_tests.rs` tests, so
  never skip them.
- SQL uses prepared statements only. Randomness goes through `rng.rs` only.
- Prefer borrowing; justify every `.clone()`. Meaningful names; delete replaced code; no
  versioned names (`process_v2`).
- **Never call `Regex::new` inside a function.** Hoist into `static NAME: Lazy<Regex>` (or
  `Lazy<Vec<Regex>>`). Per-call compilation once made one roll cost 165ms of CPU and dropped
  every shard in the process. `tests/performance_tests.rs` enforces this; add any new
  regex-bearing file to its list.

## Operational Constraints

- `main.rs` and `shard_env.rs` startup must keep all three sharding modes working: single process
  (`SHARD_COUNT`), autosharding (`USE_AUTOSHARDING`), and multi-process
  (`SHARD_START` + `TOTAL_SHARDS`).
- Roll output (`dice/mod.rs`, `commands/roll.rs`) must fit Discord's message limit even for
  large roll sets; truncate with a notice rather than fail the send.
- `/purge` checks permissions before acting — never weaken or bypass this.
- Never vendor or `[patch]` a crate to close a security advisory. Report the exposure and the
  upstream fix; an accepted risk goes in `.cargo/audit.toml` with its reason.

## Docs to Keep in Sync

- `roll_syntax.md` — any syntax change. It lists what a user can type: no error-case notes
  ("X reports an error"), and their absence is not a review finding.
- `src/help_text.rs` — the `/help` text, when syntax a user would look up there changes
- `README.md` and `env.example` — env vars, commands, deployment
- `doc/CHANGELOG.md` and `version` in `Cargo.toml` — every release. The changelog is for end
  users: no dependency bumps, except a security fix they should know about.
- `CONTRIBUTING.md` — mirror any rule changed here
