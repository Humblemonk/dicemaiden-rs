# Dice Rolling Syntax

## Contents

- [Basic Usage](#basic-usage) — [Core Modifiers](#core-modifiers) · [How Modifiers Combine](#how-modifiers-combine) · [Special Flags](#special-flags) · [Advanced Features](#advanced-features)
- [Game System Aliases](#game-system-aliases)
- [System-Specific Examples](#system-specific-examples)
- [Help Commands](#help-commands)

### Jump to a Game System

| | | |
| --- | --- | --- |
| [Alien RPG](#alien-rpg-year-zero-engine) | [Brave New World](#brave-new-world-pool-system) | [The Broken Empires](#the-broken-empires-rpg) |
| [Conan](#conan) | [Cyberpunk Red](#cyberpunk-red) | [Cypher System](#cypher-system) |
| [D&D / Pathfinder](#ddpathfinder) | [D6 Legends](#d6-legends-success-based-with-wild-die) | [Daggerheart](#daggerheart) |
| [The Darkest House](#the-darkest-house-monte-cook-games) | [Dark Heresy 2e](#dark-heresy-2nd-edition) | [Essence20](#essence20-renegade-game-studios) |
| [Exalted](#exalted-white-wolf) | [Forged in the Dark](#forged-in-the-dark) | [Godbound](#godbound) |
| [Hero System 5e](#hero-system-5th-edition) | [Lasers & Feelings](#lasers--feelings) | [Level Up A5E](#level-up-advanced-5th-edition-a5e) |
| [Marvel Multiverse](#marvel-multiverse-rpg) | [Mothership](#mothership-rpg) | [Mutants & Masterminds](#mutants-and-masterminds) |
| [Open Legend](#open-legend) | [Savage Worlds](#savage-worlds) | [Silhouette](#silhouette-system-dream-pod-9) |
| [Vampire: The Masquerade 5e](#vampire-the-masquerade-5th-edition) | [Warhammer 40k W&G](#warhammer-40k-wrath--glory) | [Warhammer Fantasy 4e](#warhammer-fantasy-roleplay-4e) |
| [Wild Words / Wildsea](#wild-words-the-wildsea) | [Witcher d10](#witcher-d10-system) | [World of Darkness / CoD](#world-of-darkness--chronicles-of-darkness) |

Systems without a dedicated alias are listed under [Other Popular Systems](#other-popular-systems).

## Basic Usage
- `/roll 2d6` - Roll two six-sided dice
- `/roll 3d6 + 5` - Roll 3d6 and add 5
- `/roll 4d6 k3` - Roll 4d6, keep highest 3
- `/roll d%` or `/roll d100` - Roll percentile dice
- `/r` is short for `/roll`
- Capitals work too: `/roll 1D20`, `/roll 4d6 K3` (labels and comments keep theirs)

### Core Modifiers
- **Exploding**: `e6` (explode on 6 or higher), `e` (explode on max), `ie6` (explode indefinitely)
- **Imploding**: `i` (implode on 1), `i3` (implode on 3 or lower) — subtracts an extra die instead of adding one
- **Keep/Drop**: `k3` (keep 3 highest), `kl2` (keep 2 lowest), `km2` (keep 2 middle), `d1` (drop 1 lowest)
- **Advantage/Disadvantage**: `adv1` (roll 1 extra die, drop 1 lowest, *then* explode), `dis1` (roll 1 extra die, drop 1 highest, *then* explode)
- **Rerolls**: `r2` (reroll ≤2 once), `ir2` (reroll ≤2 indefinitely), `rg2` (reroll ≥ 2 once), `irg2` (reroll ≥ 2 indefinitely), `rx6` (reroll 6s once), `irx6` (reroll 6s until they stop coming up)
- **Success Counting**: `t7` (count successes ≥7), `tl6` (count successes ≤6), `f1` (count failures ≤1; each one takes away a success)
- **Double Success**: `t7ds10` (target 7+, double success on 10 or higher; defaults to target value), `tl6ds5` (target 6-, double success on 5 or lower)
- **Botch Counting**: `b1` or `b` (count botches ≤1, shown beside the result without changing it)
- **Math Operations**: `+5`, `-3`, `*2`, `/2`, worked out left to right: `1d6 + 2 * 3` adds
  2, then multiplies by 3. Numbers can also come first: `10 + 2 + 2d6` rolls 2d6 + 12. A
  negative number works after `+` or `-`: `1d20 + -2` is `1d20 - 2`
- **Number Divided by Dice**: `100/2d6` (100 divided by the dice total) — plain dice only,
  not with success counting or a game system
- **Additional Dice**: `+2d6`, `-1d4` (add/subtract dice rolls). Modifiers written after
  them apply to those dice alone: `1d20 + 5 - 2d6 k1` subtracts the higher d6

### How Modifiers Combine
Modifiers apply in stages, not in the order you type them:

1. `adv#` / `dis#` roll extra dice and discard, **before** anything explodes
2. Exploding, imploding and rerolls, applied in the order written
3. `k#` / `d#` / `kl#` / `km#` keep or drop from what remains
4. The dice are totalled, minus any imploded dice
5. Math (`+5`, `*2`, `+2d6`) applies to that total
6. Success counting (`t#`, `f#`, `b#`) counts the dice that survived stage 3

- On success counting, math written before `t#` applies to each die before counting
  (`4d10 + 1 t7`), and math after it applies to the success count (`4d10 t7 + 1`).
  A number in front of the dice goes on the success count: `4 + 4d10 + 1 t7` adds 1 to
  each die and 4 to the successes. With only `f#` or `b#` and no `t#`, math before them
  applies to each die, and math after `b#` to the total
- Dice added with `+2d10` join the pool the roll's `t#` counts (`6d10 t7 + 2d10` counts
  all 8 dice). Modifiers written after the added dice apply to those dice alone:
  `7d6 t4 + 1d6 t4f1ie6` counts the last die on its own (the D6 Legends wild die), and its
  successes and failures add to the roll's count
- The roll's `f#` and `b#` also count added dice that don't have their own:
  `6d10 t7 f1 + 2d10 t7` counts the 1s on all 8 dice, like `8d10 t7 f1`

- `k3` and `d1` run after exploding, so they can keep or drop an exploded die;
  `adv#` / `dis#` discard beforehand, so they never can
- Imploded dice never join the pool — they can't be kept, dropped, or counted
- `i#` therefore does nothing on a success-counting roll; use `f#` to make low
  dice cost successes

### Special Flags
- **`p`** - Private roll (only you see results)
- **`s`** - Simple output (no dice breakdown)
- **`nr`** - No results shown (just dice breakdown)
- **`ul`** - Unsorted dice results

### Advanced Features
- **Roll Sets**: `/roll 6 4d6` (roll 6 sets of 4d6, 2-20 sets allowed)
- **Multi-Roll**: `/roll 2d6 ; 3d8 ; 1d20; 4d10` (separate rolls, max 4)
- **Comments**: `/roll 2d6 ! Fire damage`
- **Labels**: `/roll (Attack) 1d20 + 5`. Parentheses only name the roll; they don't
  group math, which already runs left to right (`2d6 + 3 * 2` doubles 2d6 + 3)

## Game System Aliases

### Alien RPG (Year Zero Engine)
- `alien4` → 4d6 alien (4 base dice, count 6s as successes)
- `alien5s2` → 5d6 alien + 2d6 aliens2 (5 base + 2 stress dice)
- `alien6s3p` → alien6s4 (push roll - increases stress from 3 to 4)
- **Base Dice**: Roll d6s equal to attribute + skill, count 6s as successes
- **Stress Dice**: Add more dice but 1s trigger panic rolls
- **Push Mechanics**: Add 'p' to stress aliases to push (increases stress by 1)
- **Panic System**: Automatic 1d6 + stress level when 1s appear on stress dice
- **Stress Levels**: 1-10 maximum, higher levels = more effective but more dangerous

**Examples:**
- `alien4` → 4 base dice for attribute + skill roll
- `alien5s1` → 5 base dice + 1 stress die
- `alien3s2p` → Push previous roll (becomes alien3s3)
- `3 alien4s2` → Roll 3 sets of 4 base + 2 stress dice

**Panic Table Results:**
- 1-6: Keeping it together
- 7: Nervous Twitch (stress +1 for you and friendly PCs at SHORT range)
- 8: Tremble (AGILITY rolls suffer -2 until your panic stops)
- 9: Drop item (stress +1)
- 10: Freeze (lose next slow action, stress +1 for you and nearby friends)
- 11: Seek cover (next action must move you to safety)
- 12: Scream (lose next slow action, stress -1, others must panic roll)
- 13: Flee (flee to safety and refuse to leave it, stress -1, witnesses panic)
- 14: Berserk (attack the nearest person or creature, witnesses panic)
- 15+: Catatonic (collapse, unable to talk or move)

**Mechanics:**
- Success on 6s (Year Zero Engine standard)
- Stress dice add successes but risk panic on 1s
- Cannot push if stress dice show 1s
- Automatic panic interpretation with results

### Savage Worlds
- `sw4` → 1d4 trait + 1d6 wild, keep highest, both explode
- `sw6` → 1d6 trait + 1d6 wild, keep highest, both explode
- `sw8` → 1d8 trait + 1d6 wild, keep highest, both explode
- `sw10` → 1d10 trait + 1d6 wild, keep highest, both explode
- `sw12` → 1d12 trait + 1d6 wild, keep highest, both explode
- Snake Eyes: Critical failure when both the trait die and the wild die roll a natural 1

### D6 Legends (Success-based with Wild Die)
- `1d6l` → 1d6 t4f1ie6 (wild die only)
- `8d6l` → 7d6 t4 + 1d6 t4f1ie6 (7 regular + 1 wild)
- Regular dice: Roll d6, count successes on 4-6
- Wild die: Roll d6, count successes on 4-6, explode on 6, subtract 1 success for each 1
- Target number is always 4 (no variable difficulty)
- Used in DC Universe RPG, Hercules & Xena, and other D6 Legend system games

### Conan
- `conan` → the basic skill test: roll 2d20 and read the faces against your
  Attribute + Expertise
- `conan4` → 4d20 skill roll (Momentum or Doom spent for extra dice)
- `conan tn12` → skill test against Target Number 12 (Attribute + Expertise)
- `conan tn12f3` → Target Number 12 with Focus 3
- `conan tn12f3c19` → untrained test: Complications on 19-20
- `conan4 tn14f5` → 4d20 against Target Number 14 with Focus 5
- `conan2tn12f3` → same test written as one token
- `3 conan tn12` → three skill tests (a roll set)
- `cd` → 1d6 combat dice (default)
- `cd4` → 4d6 combat dice (massive damage)
- `conan3cd5` → 3d20 skill + 5d6 combat (combined attack)
- `conan3cd5 tn12f3` → combined attack scored against a Target Number

**Skill Tests**
- Each d20 at or under the Target Number scores 1 success
- Each d20 at or under the Focus scores 2 successes instead. Conan has no
  natural-1 rule, so without `f#` there are no criticals at all
- Each d20 at or over the Complication range (20 by default) causes a
  Complication. A Complication never turns a success into a failure, so a die
  can score *and* complicate
- Difficulty is the number of successes needed; successes beyond it are Momentum

**Limits**
- Dice: 1-9. A test uses at most 5d20, but assistance dice do not count toward
  that limit and add up to 4 more
- `tn`: 1-20 · `f`: 0-5 (the maximum Focus rating, and never above `tn`) ·
  `c`: 2-20

**Combat Dice**
- Special interpretation - 1=1 damage, 2=2 damage, 3-4=0 damage, 5-6=1 damage + special effect
- Damage is reported as damage, never as successes, so an attack shows the
  successes from its d20s and the damage from its d6s separately

### Silhouette System (Dream Pod 9)
- `sil` → 1d6 Silhouette (default)
- `sil3` → 3d6 Silhouette (skilled level)
- `sil5` → 5d6 Silhouette (superhuman level)
- `sil10` → 10d6 Silhouette (maximum variant)
- Roll skill dice, keep highest, each extra 6 adds +1
- Used in Heavy Gear, Jovian Chronicles, Tribe 8, Gear Krieg

### D&D/Pathfinder
- `dndstats` → 6 4d6 k3 (ability score generation)
- `attack +5` → 1d20 +5 (attack roll)
- `skill -2` → 1d20 -2 (skill check)
- `save +3` → 1d20 +3 (saving throw)
- `+d20` → 2d20 k1 (advantage)
- `-d20` → 2d20 kl1 (disadvantage)
- `+d%` → 2d10 kl1 * 10 + 1d10 - 10 (percentile advantage)
- `-d%` → 2d10 k1 * 10 + 1d10 - 10 (percentile disadvantage)

### Level Up Advanced 5th Edition (A5E)
- `a5e +5 ex1` → 1d20+5 + 1d4 (skill check with expertise level 1)
- `a5e +7 ex2` → 1d20+7 + 1d6 (skill check with expertise level 2)
- `a5e +3 ex3` → 1d20+3 + 1d8 (skill check with expertise level 3)
- `+a5e +5 ex1` → 2d20 k1+5 + 1d4 (advantage with expertise)
- `-a5e +3 ex2` → 2d20 kl1+3 + 1d6 (disadvantage with expertise)
- `a5e ex1` → 1d20 + 1d4 (expertise without modifier)
- `a5e + 5 ex1` → the bonus can be written with a space after its sign
- `a5e +5 ex1 + 1d4` → 1d20+5 + 1d4 + 1d4 (math and added dice go after the expertise die, like Bless's d4)
- `a5e +2 ex6` → 1d20+2 + 1d6 (explicit d6 expertise die)
- `a5e +1 ex8` → 1d20+1 + 1d8 (explicit d8 expertise die)
- `a5e +3 ex10` → 1d20+3 + 1d10 (house rule: d10 expertise)

**Expertise Die Levels:**
- `ex1` → d4 (Level 1 expertise)
- `ex2` → d6 (Level 2 expertise)
- `ex3` → d8 (Level 3 expertise)
- `ex4`, `ex6`, `ex8`, `ex10`, `ex12`, `ex20`, `ex100` → Explicit die size

### World of Darkness / Chronicles of Darkness
- `4cod` → 4d10 t8 ie10 (Chronicles of Darkness)
- `4cod8` → 4d10 t8 ie8 (8-again rule)
- `4cod9` → 4d10 t8 ie9 (9-again rule)
- `4codr` → 4d10 t8 ie10 r7 (rote quality)
- `4wod8` → 4d10 f1 t8 (World of Darkness, difficulty 8)
- `4wod8c` → 4d10 f1 t8 c (10s cancel 1s)

### Vampire: The Masquerade 5th Edition
- `vtm7h2` - 7 dice pool with 2 hunger dice
- `vtm5h0` - 5 dice pool with no hunger
- Critical Success: Pairs of 10s = 4 successes each pair
- Messy Critical: Critical success with hunger dice showing 10s
- Bestial Failure: Failed roll with hunger dice showing 1s
- Regular Failure: Failed roll without hunger 1s

### Cyberpunk Red
- `cpr` → 1d10 cpr (critical success on 10, critical failure on 1)
- `cpr + 5` → 1d10 cpr + 5 (with modifier)
- Critical Success (10): Roll another d10 and add to total
- Critical Failure (1): Roll another d10 and subtract from total
- Each explosion happens only once per roll
- The same die built by hand is `1d10 i1 e10` (implode on 1, explode on 10)

**Damage rolls**
- `cpd3` → 3d6 cpd (weapon damage, plain sum)
- `cpd4 + 2` → 4d6 cpd + 2 (with modifier)
- `cpd2 * 3` → autofire: 2d6 multiplied by 3
- `cpd3 * 2` → aimed head shot: damage doubled
- `5 cpd6` → area attack: each target's damage and Critical Injury rolled separately
- Critical Injury: two or more 6s on the damage dice, whether or not any damage
  got through the target's armor
- A Critical Injury rolls 2d6 for the table (Body by default, Head on an aimed
  head shot) and deals 5 bonus damage **direct to Hit Points**
- The 5 bonus damage is not added to the roll total: it ignores armor SP and hit
  location, while the total is what armor is subtracted from

### Cypher System
- `cs 1` - Level 1 task (target 3+, simple)
- `cs 3` - Level 3 task (target 9+, demanding)
- `cs 6` - Level 6 task (target 18+, intimidating)
- Special Results: 1=GM Intrusion; on a success, 19=Minor Effect, 20=Major Effect; 17-18=+1-2 damage on an attack

### Hero System 5th Edition
- `2hsn` → 2d6 hsn (normal damage)
- `3hsk` → 3d6 hsk (killing damage; STUN = BODY × 1d6-1, minimum 1)
- `2.5hsk` → 2d6 hsk + 1d3 (fractional killing damage)
- `2hsk1` → 2d6 hsk + 1d3 (alternative fractional notation)
- `2hsn1` → 2d6 hsn + 1d3 (the same notation for normal damage)
- `3hsh` → 3d6 hsh (to-hit roll, roll-under)
- `hsn`, `hsk` → 1d6 hsn, 1d6 hsk (single die versions)
- `hsh` → 3d6 hsh (a to-hit roll is always 3d6)

### Godbound
- `gb` → 1d20 gb (damage chart: 1-=0, 2-5=1, 6-9=2, 10+=4)
- `gbs` → 1d20 gbs (straight damage, no chart)
- `gb 3d8` → 3d8 gb (3d8 with damage chart)
- `gb d8` → 1d8 gb (one die, as `d8` is anywhere else)
- `3d8 k2 gb` → keep, explode and other modifiers go before `gb`
- `gbs 2d10 +5` → 2d10 straight damage +5
- `gb 1d8 + 2 + 1`, `gbs 1d8 * 2`, `gb 1d10 + 1d6`, `gb 1d8 + d6` → math and extra dice work as they do after `3d8 gb`

### Forged in the Dark
- `fitd1` → 1d6 FitD (1 die action roll)
- `fitd2` → 2d6 FitD (2 dice action roll)
- `fitd0` → zero dice: roll 2d6 and take the lowest
- Result System: Roll pool of d6s, take highest single die
- 1-3: Failure (bad outcome)
- 4-5: Partial Success (consequences)
- 6: Success (you do it well)
- Multiple 6s: Critical Success (extra advantage)
- Zero Dice: Roll 2d6, take the lowest; a zero-dice roll can't be a critical

### Brave New World Pool System
- `bnw3` → 3-die pool: roll 3d6, take highest die, 6s explode
- `bnw4 + 2` → 4-die pool with +2 modifier applied to final result

### Warhammer 40k Wrath & Glory
- `wng 4d6` → 4d6 with wrath die and success counting
- `wng w2 4d6` → 4d6 with 2 wrath dice (unbound psyker powers)
- `wng dn3 5d6` → 5d6 with difficulty 3 (shows SUCCESS/FAILURE)
- `wng w2 dn3 6d6` → 6d6 with 2 wrath dice and difficulty 3 (wrath count first)
- `wng w0 4d6` → 4d6 with no wrath die (Initiative)
- `wng 4d6 !soak` → 4d6 Determination (soak) roll: counts Icons, no wrath die
- `wng 2d6 !dmg` → 2d6 Extra Damage dice: counts Icons, no wrath die
- `wng dn4 6d6 !exempt` → 6d6 test without wrath die

### Warhammer Fantasy Roleplay 4e
- `wfrp67` → 1d100 against a Characteristic or Skill of 67
- `wfrp67 + 20` → Easy test: the modifier adjusts the target, giving 87
- `wfrp67 - 30` → Very Hard test, target 37
- `3 wfrp45` → three separate tests
- Success if the roll is equal to or lower than the target
- Success Levels: tens digit of the target minus tens digit of the roll
- The result shown is the SL, and the note carries the verdict; `+0` scraped a
  success while `-0` missed on the ones digit alone
- Rolls of 01-05 always succeed (at least +1 SL), 96-00 always fail (at most -1 SL)
- Doubles (11, 22 ... 99, 00) are an Astounding Success or Failure: a Critical
  Hit or Fumble in combat
- The die is rolled 1-100, with 100 standing in for 00

### The Broken Empires RPG
- `tbe65` → 1d100 against a skill of 65
- `tbe110` → skills over 100 are valid; there is no game-rule ceiling
- `3 tbe45` → three separate skill tests
- Success if the roll is equal to or lower than the effective skill
- The result shown is the SL, and the note carries the verdict
- A TBE test cannot be combined with another game system's modifier

**Difficulty:**

| Difficulty | Modifier |
| --- | ---: |
| Simple | +20 |
| Easy | +10 |
| Medium | +0 |
| Challenging | -10 |
| Hard | -20 |
| Severe | -30 |

- `tbe60 hard` → Hard test, effective skill 40
- `tbe60 - 15` → custom modifier, effective skill 45
- `tbe60 hard + 5` → Hard (-20) and a custom +5 combine, effective skill 45

**Favor (`favor#`):**
- `tbe60 favor2` → spend 2 Favor for +20, effective skill 80
- `tbe60 hard favor2` → Hard (-20) and Favor (+20), effective skill 60
- Spend 1-3 Favor per roll, at +10 effective skill each
- Difficulty, custom modifiers, and Favor may follow the skill in any order:
  `tbe60 favor2 + 5 hard` is the same as `tbe60 hard + 5 favor2`

**Expertise (`e#`):**
- `tbe65e4` → a success scores at least 4 SL
- Attach `e#` directly to the skill, before any other options
- Expertise never turns a failed test into a success
- Expertise and Critical Success SL do not add; the higher result applies. With
  Expertise 4 a roll of 12 scores 4 SL; with Expertise 2 a critical 11 scores 4 SL

**Success Levels:**
- A successful roll's tens digit is its SL; 01-09 scores at least 1 SL
- An effective skill over 100 adds the tens digit of the excess to every success,
  minimum +1 SL: `tbe105` rolling 83 scores 9 SL, and `tbe120` adds +2 SL
- A failed test scores 0 SL; there are no negative SL
- Rolls of 01-05 always succeed, 99-00 always fail

**Criticals:**
- A successful double, 05, or exact effective-skill match is a Critical Success
  and adds +3 SL
- A failed double is a Critical Failure
- 99 is a Critical Failure below effective skill 99, and 00 below 100

### Marvel Multiverse RPG
- `mm` → 3d6 Marvel Multiverse basic roll
- `mm e` → 3d6 with 1 edge (reroll lowest die, keep higher)
- `mm 2e` → 3d6 with 2 edges
- `mm t` → 3d6 with 1 trouble (reroll highest die, keep lower)
- `mm 3t` → 3d6 with 3 troubles
- `mm 2e 3t` → 3d6 with 2 edges and 3 troubles (net 1 trouble)
- Fantastic: Marvel die (middle) showing 1 becomes 6
- Edges and troubles cancel each other out

### Witcher d10 System
- `wit` → 1d10 wit (basic Witcher skill check)
- `wit + 5` → 1d10 wit with +5 modifier
- Critical Success (10): Roll another d10 and add to total
- Critical Failure (1): Roll another d10 and subtract from total
- Indefinite Explosions: After a 10, each further 10 rolls and adds another d10. After a 1,
  each further 1 rolls and subtracts another d10

### Dark Heresy 2nd Edition
- `dh 4d10` → 4d10 ie10 (righteous fury on natural 10s)

### Lasers & Feelings
- `2lf4` → 2d6 target 4 (generic - defaults to Lasers)
- `2lf4l` → 2d6 target 4 Lasers (success on ≤4)
- `2lf4f` → 2d6 target 4 Feelings (success on ≥4)
- **Target Range**: 2-5 (character's number from the game)
- **LASER FEELINGS**: Rolling exactly the target number gives special insight
- **Lasers** (science/tech): Count successes on rolls ≤ target
- **Feelings** (intuition/social): Count successes on rolls ≥ target

### Daggerheart
- `dheart` → Hope & Fear dice with display and summary
- `dheartgm` → GM d20 roll (standard d20)
- Modifiers add to the total: `dheart + 3`, `dheart + 1d6` advantage, `dheart - 1d6` disadvantage

### Wild Words (The Wildsea)
- `ww3` → 3d6 ww (basic Wild Words roll)
- `ww4c2` → 4d6 wwc2 (roll 4d6, cut 2 highest before evaluation)
- **Results based on highest remaining die:**
  - **6 = Triumph** (complete success)
  - **4-5 = Conflict** (success with drawback)
  - **1-3 = Disaster** (failure with complication)
- **Twist**: doubles among the remaining dice add a twist — a narrative
  complication that may be good or bad. Triples add nothing beyond doubles
- **Cutting**: Remove highest dice before evaluation (simulates difficulty); the cut
  dice show struck through
- The Wild Words engine by Felix Isaacs, used by The Wildsea. The `ww` alias
  keeps its name from an earlier release

### Mutants and Masterminds
- `mnm` → 1d20 mnm (basic check vs DC 10)
- **Degree System**: Every 5 points above/below the DC counts as one degree of success/failure
  - **0-4 above DC**:   1 degree of success
  - **5-9 above DC**:   2 degrees of success
  - **10-14 above DC**: 3 degrees of success
  - **1-5 below DC**:   1 degree of failure
  - **6-10 below DC**:  2 degrees of failure
  - **11-15 below DC**: 3 degrees of failure

### Open Legend
- `ol5` → 1d20 ie20 + 2d6 ie6 (action roll for attribute score 5)
- `ol5a2` → 1d20 ie20 + 2d6 ie6 adv2 (advantage 2)
- `ol5d1` → 1d20 ie20 + 2d6 ie6 dis1 (disadvantage 1)
- `ol0` → 1d20 ie20 (attribute score 0 — no attribute dice)

**Attribute Dice Table:**

| Score | Dice | Score | Dice |
| --- | --- | --- | --- |
| 0 | none | 6 | 2d8 |
| 1 | 1d4 | 7 | 2d10 |
| 2 | 1d6 | 8 | 3d8 |
| 3 | 1d8 | 9 | 3d10 |
| 4 | 1d10 | 10 | 4d8 |
| 5 | 2d6 | | |

**Advantage and Disadvantage (`adv#` / `dis#`):**
- Roll one extra die per level, then discard that many dice — the **lowest** for
  advantage, the **highest** for disadvantage
- The discard happens **before** exploding, so dice gained from explosions are never
  discarded, and a die that survives the discard still explodes normally
- Advantage and disadvantage cancel each other out: `adv2 dis1` is the same as `adv1`
- These are generic modifiers — `2d6 ie6 adv1` works outside Open Legend too
- Contrast with `d1` / `k3`, which are applied **after** exploding and can therefore
  drop exploded dice

**Attribute score 0:** advantage/disadvantage applies to the d20 itself and is capped
at level 1, so `ol0a3` is treated as `ol0a1` (`1d20 ie20 adv1`).

**Examples:**
- `ol5a1` → Roll 1d20 + 3d6, drop the lowest d6, then explode what remains
- `ol7d2` → Roll 1d20 + 4d10, drop the 2 highest d10, then explode what remains
- `3 ol5` → Roll 3 separate Open Legend action rolls
- `ol5a1 ! Attack the ogre` → Advantage roll with a comment

### Essence20 (Renegade Game Studios)
- `ess1d8` → 1d20 + 1d8 (skill test with a d8 skill die)
- `ess1d8s` → 1d20 + the d8/d6/d4/d2 ladder, keeping the highest (specialization)
- `+ess1d8` → Edge: roll 2d20, keep the higher, then add the skill die
- `-ess1d8` → Snag: roll 2d20, keep the lower, then add the skill die
- `ess1d8 + 3` → skill test with a flat +3
- The dice count may be omitted for single-die ranks: `essd8` is `ess1d8`

**Skill Die Ladder:**

| Rank | Die | Rank | Die |
| --- | --- | --- | --- |
| 1 | d2 | 5 | d10 |
| 2 | d4 | 6 | d12 |
| 3 | d6 | 7 | 2d8 |
| 4 | d8 | 8 | 3d6 |

**Specializations (`s` suffix):**
- Roll your skill die *and every die below it on the ladder*
- Only the highest single result is added to the d20; the rest are shown struck through
- The 2d8 and 3d6 ranks count as one result each — their dice are summed

**Critical Success:** any rank that comes up all-maximum is a critical success, even when a
different rank was the one added — a d4 showing 4 crits while the d8 supplies the total.
Every skill die counts, down to the d2 on a 2; 2d8 and 3d6 crit only on 16 and 18. The d20
is not a skill die and cannot crit, so a natural 20 is reported separately.

**Examples:**
- `ess1d8s ! Swimming` → specialization roll with a comment
- `3 ess1d10` → three separate skill tests
- `+ess3d6s + 2` → Edge with a 3d6 specialization and a +2 modifier

### The Darkest House (Monte Cook Games)
- `tdh4` → 2d6 + Rating 4, plus the House Die
- `tdh4b` → Boon: roll 3d6, discard the lowest, then add the Rating
- `tdh4n` → Bane: roll 3d6, discard the highest, then add the Rating
- `tdh4 +1` → any flat modifier (proficiency, equipment, …) folds into the Rating
- `tdh4c` → call upon the house (see below)

**Task Resolution:** roll 2d6 and add your Rating, aiming for 7 plus the Rating of the task
or opponent. A task rated 6 or more below you succeeds automatically; 6 or more above you
fails automatically.

**The House Die:** every action roll — never a damage roll — is accompanied by an extra d6.
It has no effect on success or failure, but if it is **higher** than the dice used for the
action, the house acts. A tie is not higher, so the house waits. With a Boon or a Bane only
the two dice actually used count; the discarded die is ignored.

**Calling Upon the House (`c`):** adds the House Die to your result. The house then acts
automatically and your character gains 1 Doom. Combines with Boons and Banes: `tdh4bc`.

**Damage:** `Wound Rating = 1d6 + attack Rating − defense Rating`, with no House Die. Use
plain dice syntax — `1d6 + 4 - 2` — and `adv1` / `dis1` for a Boon or Bane on the damage die
(`1d6 adv1 + 4 - 2`). A result of 0 or less is a scratch with no mechanical effect.

**Examples:**
- `tdh4 ! Pick the lock` → rating check with a comment
- `3 tdh4` → three separate checks, each with its own House Die
- `tdh4nc` → Bane, calling upon the house

### Mothership RPG
- `ms`    → 1d100 roll-under (default target 50)
- `ms45`  → 1d100 roll-under Strength 45
- `ms30`  → 1d100 roll-under Speed 30
- `ms45 + 10` → Strength 45 with a Trained Skill (+10): roll under 55
- `+ms45` → Advantage: roll twice, keep the better result
- `-ms45` → Disadvantage: roll twice, keep the worse result
- `3 ms45` → three checks; each shows the number rolled, and the Total counts the successes
- **Crit System**: Doubles (11, 22, 33, ..., 99, 00) are critical rolls; 00 is always a Critical Success and 99 always a Critical Failure
- **Better and worse**: from best to worst, Critical Success, Success, Failure, Critical Failure (a failure plus a Panic Check). Between two results of the same kind, advantage keeps the lower roll and disadvantage the higher

### Exalted (White Wolf)
- `ex5` → 5d10 t7 t10 (5 dice, target 7+, 10s count double)
- `ex5t8` → 5d10 t8 t10 (5 dice, custom target 8+, 10s count double)
- `ex10` → 10d10 t7 t10 (10 dice, default target 7+)
- `ex3t6` → 3d10 t6 t10 (3 dice, easier target 6+)

**Exalted Success Mechanics:**
- **Standard Target**: 7+ = 1 success (default for most rolls)
- **Double 10s**: Rolling 10 = 2 successes (Exalted signature mechanic)
- **Custom Targets**: Use `exNtX` to set target number (e.g., `ex5t6` for easier rolls)
- **Dice Pool**: N dice = Attribute + Ability + modifiers
- **Specialty**: Use custom target for specific situations (e.g., `ex8t6` for specialty rolls)
- **Rerolling a number until it stops appearing**: `ex10 irx6` rerolls every 6 until it lands on something else

**Double Successes Below 10:**
- `ex7d8` → 7d10 t7ds8 (each 8 or higher counts double)
- `ex5ds9` → 5d10 t7ds9 (the same, written with `ds`)
- `ex5t8d9` or `ex5t8ds9` → 5d10 t8ds9 (custom target and double)
- `ex10d8t6` → 10d10 t6ds8 (double first, then target)

**Examples:**
- `ex5` → Roll 5d10, each 7-9 = 1 success, each 10 = 2 successes
- `ex5t8` → Roll 5d10, each 8-9 = 1 success, each 10 = 2 successes
- `ex12t6` → Roll 12d10, target 6+ (stunts or charms lowering difficulty)
- `3 ex5` → Roll 3 separate sets of 5d10 (e.g., multiple attacks)

**Edition Notes:**
- Works for Exalted 1st, 2nd, and 3rd editions
- 3rd Edition: Default target remains 7, but some charms modify it
- Use custom target syntax for difficulty adjustments from stunts/charms

### Other Popular Systems
- **Shadowrun**: `sr6` → 6d6 t5 (6th edition)
- **Fudge/FATE**: `3df` → 3d3 fudge (shows +/blank/- symbols)
- **AGE System**: `age` → 2d6 + 1d6 (Dragon dice)
- **Year Zero**: `6yz` → 6d6 t6
- **Warhammer 40k/AoS**: `3wh4+` → 3d6 t4
- **Earthdawn**: `ed15` → Earthdawn step 15 (ed1 through ed50)
- **Earthdawn 4e**: `ed4e15` → 4th edition step 15
- **Double Digit**: `dd34` → 1d3*10 + 1d4 (d66-style)
- **Storypath**: `sp4` → 4d10 t8 ie10, `sp4t6` → 4d10 t6 ie10 (custom target)
- **Sunsails**: `snm5` → 5d6 ie6 t4
- **D6 System**: `d6s4` → 4d6 + 1d6 ie6 (wild die)
- **Plotweaver/Cosmere RPG**: `dp` → 1d6 plot die; `3dp` → 3d6 plot dice (faces: 1 shows C+2, a Complication worth +2; 2 shows C+4, a Complication worth +4; 3-4 show _, a blank; 5-6 show Opp, an Opportunity)

## System-Specific Examples

### Percentile Systems (Call of Cthulhu, etc.)
```text
/roll +d%    # Advantage: keep lower tens digit
/roll -d%    # Disadvantage: keep higher tens digit
/roll d%     # Standard percentile roll
```

### Fudge/FATE Dice
```text
/roll 3df    # 3 Fudge dice: + (plus), (blank), - (minus)
/roll 4df    # Standard FATE roll
```

### Hero System Damage
```text
/roll 2hsn      # 2d6 normal damage
/roll 3hsk      # 3d6 killing: shows BODY and STUN (BODY × 1d6-1, min 1)
/roll 2.5hsk    # 2d6 + 1d3 killing damage
/roll 3hsh      # 3d6 to-hit (roll under 11 + OCV - DCV)
```

### Godbound Damage
```text
/roll gb        # d20 with damage chart conversion
/roll gbs       # d20 straight damage (no chart)
/roll 3d8 gb    # Each die converted: 1-=0, 2-5=1, 6-9=2, 10+=4
/roll 2d10 gbs  # Straight damage total
```

### Wrath & Glory Tests
```text
/roll wng 4d6              # Standard test with wrath die
/roll wng dn3 5d6          # Difficulty 3 test
/roll wng 4d6 !soak        # Determination (soak): Icons, no wrath die
/roll wng 2d6 !dmg         # Extra Damage dice: Icons, no wrath die
/roll wng dn2 6d6 !exempt  # Test without wrath die
```

### Marvel Multiverse Examples
```text
/roll mm                   # Basic 3d6 Marvel Multiverse roll
/roll mm e                 # 3d6 with 1 edge (reroll lowest)
/roll mm t                 # 3d6 with 1 trouble (reroll highest)
/roll mm 2e 3t             # 2 edges + 3 troubles = net 1 trouble
```

### Complex Examples
```text
/roll 10d6 e6 k8 +4                                # 10d6, explode 6s, keep 8 highest, +4
/roll p 3d6 + 2d4                                  # Private roll
/roll s 4d6 k3                                     # Simple output (total only)
/roll (Fireball) 8d6 ! AOE                         # Labeled roll with comment
/roll 6 4d6                                        # 6 sets of 4d6
/roll 4d100 ; 10d6 e6 k8 +4; 3d10 k2; ul 3d100     # Four separate rolls
/roll 4d10 t8 ie10 f1                              # Count 8+, explode 10s, each 1 takes away a success
/roll 4d6 i1 e6 + 2                                # 4d6, 1s subtract a die, 6s add one, +2
```

## Help Commands
- `/roll help` or `/help` - Basic dice syntax help
- `/roll help alias` or `/help alias` - Game system aliases
- `/roll help system` or `/help system` - Detailed system examples
- `/roll help a5e` or `/help a5e` - Level Up Advanced 5E expertise dice
- `/roll help aliens` or `/help aliens` - Alien RPG stress and panic
- `/roll help mothership` or `/help mothership` - Mothership RPG stat checks
- `/roll help ol` or `/help ol` - Open Legend advantage/disadvantage
- `/roll help ess` or `/help ess` - Essence20 skill dice and specializations
- `/roll help tdh` or `/help tdh` - The Darkest House and the House Die
- `/roll help cpr` or `/help cpr` - Cyberpunk Red skill checks and damage
- `/roll help wfrp` or `/help wfrp` - Warhammer Fantasy Roleplay 4e tests
- `/roll help tbe` or `/help tbe` - The Broken Empires tests
- `/roll donate` - Support information
- `/purge X` - Purge the last X messages in the channel (2-100)
