# Changelog

## [2.3.3] - 2026-12-22

## Fixed

- `/purge` in a channel the bot can't see tells only you which permissions it needs. Before,
  it posted "An error occurred while executing the command." in the channel.
- `/help` says that each failure `f1` counts takes away a success, and that `b1` counts
  botches without changing the result.
- `/help mothership` says in plain words which roll advantage and disadvantage keep.
- Taking dice away from a roll that counts successes (`6d10 - 2d10 t7`) is refused with
  advice that fits. Before, the error suggested a roll that added the dice instead.

## Self-hosting

- The multiple-of-16 shard warning checks the bot's total shards, and is skipped with
  autosharding. Before, it checked each process, so a correct multi-process setup could
  trigger it.
- The startup log suggests multi-process sharding only when it can speed up the start, and no
  longer calls a bot verified or unverified.
- `env.example` says where top.gg now shows the API token.
- `env.example` and `topgg.sh` say that the script works only with multi-process sharding.

## [2.3.2] - 2026-12-22

## Fixed

- Bonus dice on a zero-dice Forged in the Dark roll (`fitd0 + 1`) show the roll to write
  (`fitd1`). Before, the error said to add `+ 1d6`, which was refused too.
- A modifier in front of a Wrath & Glory or Godbound pool (`wng e2 4d6`, `gb k2 3d8`) is
  refused with how to write it. Before, the roll added an extra die without a warning.

## [2.3.1] - 2026-12-20

## Fixed

- `1d20 advantage` no longer suggests `2d20 adv1`, which rolls three d20s and adds the top
  two. It now shows `1d20 adv1` (2d20, keep the higher), and a bare `adv` or `dis` says the
  same.
- `wng 4` says to write the pool as dice (`wng 4d6`). It suggested adding `+ 4d6`, which
  rolled 5 dice. A wrath count or difficulty written after the dice (`wng 4d6 dn3`) shows
  the roll with it moved in front (`wng dn3 4d6`). A difficulty written before the wrath
  count (`wng dn3 w2 4d6`) says to put the wrath count first (`wng w2 dn3 4d6`), instead of
  "Unknown modifier: `dn3`".
- A Wrath & Glory roll with no dice pool (`wng w2`, `wng dn3 !soak`) asks for one, like
  `wng w2 4d6`, instead of "Unknown modifier: `w2`". A pool split by a space (`wng w2 5 d6`
  or `wng w2 5d 6`) says to write `5d6`.
- Godbound damage dice split by a space (`gb 3 d8`) say to write `gb 3d8`. Before, the roll
  used a d20, dropped it, and showed the wrong damage without a warning. A space inside added
  dice (`gb 3d8 + 2 d6`, `wng 4d6 + 1 d6`) gets the same advice.
- Dice split by a space in a roll set (`6 4 d6 k3`) say to write `6 4d6 k3`. Before, the error
  suggested `6 d6 k3`, six sets of a single die. After a number in front (`10 + 2 d6`) they say
  to write `10 + 2d6`, instead of telling you to put the math after the dice. Dice added to an
  A5E roll (`a5e +5 ex1 + 1 d4`) get the same advice.
- Open Legend advantage or disadvantage written with a space (`ol5 d1 + 2`, `ol5 a1 + 2`) rolls
  the same as `ol5d1 + 2`. Before, `ol5 d1 + 2` dropped the d20 without a warning, and `ol5 a1 + 2`
  was refused. `ol5 d1` alone was right.
- Advantage and disadvantage on one Open Legend roll (`ol5a2 d1`) say to write what is left
  after they cancel out (`ol5a1`). Before, the roll dropped the d20 without a warning.
- An Earthdawn 4e step written with a space (`ed4 e22`) says to write `ed4e22`. Before, it
  rolled step 4 instead of step 22, without a warning.
- `2d10gbs` rolls straight Godbound damage, the same as `2d10 gbs`. Before, the error told you
  to move a flag you hadn't typed.
- Conan Focus or Complications written with a space (`conan tn12 f3`, `conan tn12 c19`) say
  to write them in one word (`tn12f3`). Before, Focus was refused as if Conan didn't take it.
- A Conan Target Number, Focus or Complication range out of bounds (`conan tn25`) says only
  what the bounds are. It also said to write `conantn25` in one word, which didn't roll either.
- Advantage on a Daggerheart roll (`dheart adv`) shows the d6 the rules add (`dheart + 1d6`)
  instead of suggesting `adv1`, which a Daggerheart roll doesn't take.
- A private roll set starts on the line below the request, as a public one does.
- A space slipped inside a pool or a modifier says to close it up: `6 yz` is `6yz`,
  `conan tn 12` is `tn12`, and `4d10 t 8` is `t8`. This now covers a game system's own
  numbers too: `wng dn 3 5d6` is `dn3`, `mm 2 e` is `2e`, `alien5 s 2` is `alien5s2`,
  `ww4 c 2` is `ww4c2` and `conan tn 12 f3` is `conan tn12f3`. Before, some of these
  blamed a part you wrote correctly (`wng w2 dn 3 5d6` said "Unknown modifier: `w2`") or
  gave advice that didn't fit, like writing a comment or moving a flag.
- The same slip after a word with a sign in front is caught: `+ess 1d8s` is `+ess1d8s` and
  `+d 20` is `+d20`. Before, the errors for `+ess` said to move the `s` or drop the `+`,
  which loses the specialization or the Edge.
- Marvel edges and troubles written with their number last (`mm e2`, `mm 2e t2`) show your
  roll with it first (`mm 2e 2t`). `mm 2e t2` blamed the `2e`, which was right.
- `ess1d8 s` also offers the specialization (`ess1d8s`). It only suggested `s ess1d8`, which
  rolls without it.
- An A5E bonus written with a space after its sign (`a5e + 3 ex2`) rolls. It was refused
  with an example bonus that wasn't yours.
- Other bots' rerolls show how to write them here: `2d6 ro1` is `r1`, Avrae's
  `2d6 rr<3` is `ir2` (rerolls 1s and 2s until none are left), and Roll20's `2d6 r<2` is
  `ir2` too. `2d6 ro<3` names both readings, since the bots differ: `r2` (2 or lower) or
  `r3` (3 or lower).
- A pool typed after its word says to put it first: `cod 5` is `5cod`, `yz 6` is `6yz`.
- Dice math in parentheses shows how to write it: `(2d6+3)*2` is `2d6+3 * 2`, since math
  runs left to right and parentheses mark a label. Before, it said "Type some dice" or "not
  `*`". `2 * (1d6 + 1)` is `1d6 + 1 * 2`.
- Two labels on one roll (`(Grog) (Attack) 1d20 + 5`) say to use one. Before, the error said to
  close a label that was already closed.
- `/help alias` showed `sw8` as `1d8 ie8 + 1d6 ie6 k1`, which adds both dice if typed. It
  now describes the roll: a d8 trait die and a d6 wild die, both exploding, keep the higher.

## [2.3.0] - 2026-12-18

## Added

- Math and added dice after an A5E roll: `a5e +5 ex1 + 1d4` adds Bless's d4 on top of the
  expertise die, and `+a5e +5 ex1 + 2` works too. Before, any math after it was refused.

## Changed

- Roll errors are shown only to you, so a typo no longer posts an error in the channel for
  everyone. Before, only a private (`p`) roll's error was hidden.
- Error messages are shorter and say how to write the roll. `sw2` now lists the Savage
  Worlds trait dice instead of "Invalid dice expression: sw2", `4d6 k0` says to keep 1 or
  more, a flag typed last shows your roll with it moved first (`p 2d6 + 3`), `ww4c4` says
  how many dice a cut can take, and two game systems in one roll say to split them with
  `;`. A space slipped before a roll's last letters says to close it up (`2lf4 f` is
  `2lf4f`, `4cod r` is `4codr`), and a d20 roll with an expertise die but no `a5e` word
  is shown as the A5E roll with your own bonus (`1d20 + 3 ex1` is `a5e +3 ex1`). A flag
  glued to the end (`1d20p`) is moved to the start (`p 1d20`), and a bonus glued to a
  Cyberpunk Red or Witcher roll (`cpr5`) shows it added (`cpr + 5`), and `4d6s` says D6
  System is written `d6s4` or simple output starts with `s`.
- Notes under a roll are shorter. Explanations repeated on every roll are gone (the Savage
  Worlds, D6 System and Fudge legends, Mothership's "chosen" line), charts read in words
  (`Damage chart: 1 or less = 0, 2-5 = 1, 6-9 = 2, 10+ = 4`), Mothership spells its verdicts
  **SUCCESS** and **FAILURE** like the other systems, a Broken Empires test shows its sum
  (`skill 60 - 20 + 20 Favor = 60`), and the Alien push hint names your own roll, with
  any dice you added and a private flag (`p alien5s2p + 1d6`). Wrath & Glory's difficulty
  check says **SUCCESS** or **FAILURE** with the icons counted, the Alien stress reminder
  no longer shows on every roll, and Vampire's messy critical and bestial failure say which
  Hunger die caused them.

## Fixed

- A target, failure or botch count on a game system that reads its own result is refused
  instead of ignored or misread: Forged in the Dark (`fitd2 t5`), Godbound (`gb t5`),
  Daggerheart, Wild Words, Witcher, Cyberpunk Red, Hero System (`3hsh tl12` counted every
  die) and plot dice. Before, `fitd2 t5` and `gb t5` rolled as if it wasn't there.
- An exploding die on Daggerheart, a zero-dice Forged in the Dark roll, Witcher and
  Cyberpunk Red is refused. Before, `dheart e` rolled until a die came up at its maximum,
  then failed with an error. Plot dice with math and a target (`dp + 2 t5`) failed the same
  way on some rolls. A keep or drop on Daggerheart (`dheart k1`) is refused too: it took
  the Fear die off the total while the note still read both dice.
- A second target after a success-counting roll is refused: `4cod t5`, `sr6 t5`, `6yz t5`,
  `2lf4 t5` and `alien4 t5` added both counts together. A custom target the alias takes in
  its word is pointed there: `sp4 t6` asks for `sp4t6`.
- A slipped space in a game-system roll is refused instead of misread. `4cod 8` (meant as
  `4cod8`, 8-again) added 8 to the success count, and now asks for `4cod8` or `4cod + 8`;
  the success-counting aliases that take math do the same with a number after them and no
  `+` or `-` (`sr6 2`, `ex5 8`); Vampire still adds it. `tdh4 b` counted botches instead
  of rolling a Boon, with the Rating added to each die, and now asks for `tdh4b`. The
  Darkest House refuses target, failure and botch counts (`tdh4 t5`).
- A space slipped inside added dice is refused instead of read as a drop. `1d20 + 5 + 1 d4`
  dropped the d20 and showed 6, and `6d10 t7 + 2 d10` counted one die of the six; both now
  ask for `+ 1d4` / `+ 2d10`. A drop goes before the math: `4d6 d1 + 2`.
- A Hero System roll with its dice count after it is refused with the right spelling:
  `hsn 6` rolled one die plus 6, and now says to write `6hsn`.
- Edge and Snag rolls take math like the plain roll: `+ess1d8 + 1d4` and
  `+ess3d6s + 2 + 2` roll as `ess1d8 + 1d4` does. Before, they said "Invalid dice
  expression: +". As a roll set, `3 +ess1d8+1d4` rolled one test plus 3 without its Edge;
  it now rolls three Edge tests. A keep or explode after one (`+ess1d8 kl1`) is refused,
  as after `+d20`.
- A label shows once. A label in each part of a `;` roll (`(Attack) 1d20 + 5; (Damage)
  1d8 + 3`), or after a flag (`p (Attack) 1d20 + 5`), was shown in the request line as
  well as the label, and a private `;` roll's first line repeated every label but the
  first.
- A number in front of `dndstats` (`9 + dndstats`) is refused, as anything after it is.
  Before, it rolled one `4d6 k3` and added the set count to the number.
- Essence20 and The Darkest House refuse dice after `*` or `/`, as they refuse a number
  there: `ess1d8 * 1d4` multiplied the d20 alone and then added the skill die.
- Clearer messages for a number in front of a game-system roll (`2 + 6yz`), a malformed
  A5E, Broken Empires, Cypher or Warhammer roll (`a5e +5 ex5`, `tbe60 hard + 5 + 2`,
  `cs 3 + 1d6`, `3wh4+ + 2`, `3wh4+ -1`), a Conan roll set with math (`3 conan tn12 + 2`),
  and advantage with a modifier after a number (`5 + +d20 kl1`). Each named a valid word as
  invalid before.
- A game-system roll with a space in the wrong place says how to write it: `alien 4`,
  `sw 8` and `vtm 7h2` ask for `alien4`, `sw8` and `vtm7h2`, and `cs3`, `wng4d6` and
  `gb3d8`, which need a space, ask for `cs 3`, `wng 4d6` and `gb 3d8`. Before, they said
  "Invalid dice expression: alien".
- A Warhammer roll with anything after it (`10wh3+ r1`) names your own pool, and shows how
  to write it out for re-rolls: `10d6 t3 r1` re-rolls 1s.
- A Hero System damage roll with a digit other than `1` after it (`2hsn2`, `2hsk2`) is
  refused with the half-die spellings, `2hsn1` or `2.5hsn`. Before, `2hsn2` rolled plain
  `2hsn` and dropped the digit.
- A word after a roll without `!` (`1d20 + 5 fire`, `1d20 +5 to hit`) says to write
  comments after `!`. Before, it was read as a modifier: "Invalid failure value in 'fire'".
- Digits from other scripts (`４d6`) are refused as an invalid roll. Before, they gave
  wrong messages such as "Maximum 500 dice allowed", and `2hsn１` rolled plain `2hsn`.
- Vampire: The Masquerade refuses added dice and exploding, imploding, reroll and
  advantage modifiers, as it already refused keep and drop. Before, it rolled its own pool
  and dropped them without a word:
  `vtm5h1 + 2d10` counted 5 dice, and `vtm5h1 e` never exploded. Put bonus dice in the
  pool: `vtm7h2`.
- Game systems that read each die as a d6 roll and take only d6s: Wild Words, Lasers &
  Feelings, Forged in the Dark, Alien, Shadowrun, Wrath & Glory and Hero System. Before, a
  d10 was read as a d6: `ww3 + 1d10` failed only when it came up 7 or more, `fitd2 + 1d10`
  could say UNKNOWN, and `4d10 hsk` counted each d10 as BODY. Hero System also takes a d3,
  its half die (`2hsn + 1d3` is `2.5hsn`).
- Hero System takes only plain added dice: subtracted, multiplied and divided dice are
  refused, and so are modifiers on added dice. Normal damage also refuses multiplying,
  dividing, keep, drop and advantage. All of these got BODY wrong: `2hsn - 1d6` added the
  subtracted die's BODY, `2hsk * 1d6` multiplied BODY by the die, `2hsn * 2` doubled STUN
  but not BODY, `4d6 hsn kl2` counted the dropped dice's BODY, and `2hsn + 1d6 hsn` showed
  the damage twice.
- `kh3`, `dl1` and `dh1`, the keep and drop spellings of other dice bots, point to this
  bot's: `4d6 kh3` says to write `k3`, and `2d20 dh1` to write `2d20 kl1`. Before, the
  error didn't name this bot's spelling.

## [2.2.8] - 2026-12-16

## Fixed

- Game-system rolls written with a space before their number roll like the one-word
  form: `ms 45` is `ms45`, `cd 4` is `cd4`, `conan 4` is `conan4`, `sil 3` is `sil3`,
  `conan 3 cd 5` is `conan3cd5`, and `ex7 t8`, `ex7 d8` and `ex7 ds8` are `ex7t8`,
  `ex7d8` and `ex7ds8`. Before, the number was silently treated as a bonus or
  ignored: `ms 45` rolled against 50, `cd 4` rolled one die plus 4, and `ex7 d8`
  dropped six dice.
- A cancel written before the failure count now works: `4d10 t8 c f1` rolls like
  `4d10 t8 f1 c`. Before, the cancel did nothing.
- A bare `e` or `b` written after added dice applies to those dice, like `e6` and `ie`
  already did: `2d6 + 1d6 e` explodes the d6. Before, it exploded the 2d6. A botch
  count on added dice needs a count on the whole roll, so `4d10 + 2d10 b` now asks for
  `4d10 b + 2d10`.
- Dice dropped from added dice on a Conan roll show struck through
  (`conan3cd5 + 2d6 k1`), as they do on other rolls. Before, only the kept die showed.
- Imploded dice now come off the total when math is written before a botch count
  (`4d1 i1 + 1 b1` is 4, not 8), and imploded dice from added dice now show:
  `1d20 + 2d6 i5` reads `[17] + [6, 5] - [5]`.
- A flag written after a label works: `(Attack) p 1d20` rolls privately. Before, it
  gave an error. `3 (Attack) ex5` rolls a set of three.
- Several numbers written without spaces in front of the dice work: `20/2/2d1` rolls
  like `20 / 2 / 2d1`.
- An empty label (`() 1d6`) no longer shows as `****:`, and a comment made only of
  invisible direction marks no longer leaves an empty `Reason:`.
- A long roll shortened to fit Discord keeps its comment, and a shortened `nr` roll no
  longer shows a total.
- Clearer messages: a Conan roll with more than 9 dice (`conan 12` suggests `tn12`),
  a Silhouette or Exalted number out of range (`sil 11`, `ex7d8t9`), a Mothership
  stat with a decimal (`ms 45.5`), `0d6l`,
  `3 3 1d6`, `3 dndstats k2`, `+d20 k1`, and a target written on added dice
  (the advice now uses that target, not always `t7`). "1 die" where it said "1 dice".
- The input limit counts characters, as its message says. Labels in other scripts or
  with emoji hit it early before.

## Changed

- Parts of a roll that a game system can't use now give an error that says what to
  write, instead of being silently ignored or giving a wrong result:
  - dice written in front of a game-system word that rolls its own (`5d6 sil`,
    `6d10 sw8`, `4d6 dh`) or after it (`hsh 3d6`, `sil 3d6`, `mm 3d6`, `conan 2d20`,
    `dh 2d10 k1`, `wng 4d6 k3`)
  - keep, explode, reroll and target modifiers on Conan, Mothership, Warhammer
    Fantasy, Silhouette, Savage Worlds, Brave New World, Marvel Multiverse, Mutants &
    Masterminds and D6 System rolls (`conan t12`, `sw8 ie4`, `mm e6`), and keep,
    target and cancel modifiers on Vampire rolls (`vtm7h2 t7`)
  - added dice on Mothership, Warhammer Fantasy, Conan combat dice and Fudge rolls
    (`cd4 + 1d6`, `4df + 1d6`), added dice other than combat d6s on a Conan roll
    (`conan tn12 + 1d20` showed the die but never scored it, and `conan3cd5 + 1d20`
    added it to the damage; write extra d20s in the count, `conan3 tn12`), and `gb`
    written on added dice (`1d8 + 1d6 gb`; write `gb 1d8 + 1d6`)
  - extra math on Mothership and Warhammer Fantasy beyond the bonus on the target
    (`ms45 * 2`, `wfrp67 + 20 + 10`), and math on a Conan skill test (`conan tn12 + 2`)
  - `*` and `/` on Fudge, plot dice, Witcher, Cyberpunk Red, Essence20 and The
    Darkest House rolls, which gave wrong totals (`wit + 3 * 2` added 3 to a doubled
    die)
  - math after a failure count with no target (`4d10 f1 + 5`), math between two counts
    (`4d10 t7 + 2 t8`), and math both before and after a botch count with no target
  - a number in front of `dd` or percentile advantage (`5 + dd66` multiplied the 5 by
    10; write `dd66 + 5`), and in front of an advantage roll (`5 + +d20 + 1`; write
    `+d20 + 6`)
  - `dndstats` with anything after it (`dndstats + 2` rolled one `4d6 k3`), a
    game-system word written twice (`ms45 ms30` rolled against 45), and two different
    game systems on one roll (`1d6 sil3 bnw` ignored `sil3`); roll them separately with
    `;`
  - `f0`, `b0`, a cancel with no failure count, a second cancel or second set of
    combat dice, implode on Hero System and Wild Words rolls or on dice after `*` or
    `/`, and `s` together with `nr`

## Self-hosting

- `SHARD_COUNT=0` without multi-process sharding now stops startup with a message.
  Before, it started no shards.
- In multi-process mode, the "all shards ready" log line and the multiple-of-16 warning
  count the shards the process runs (`SHARD_COUNT` + 1).
- `GUILD_ID=0` is ignored. Before, it stopped slash commands from registering.

## [2.2.7] - 2026-12-15

## Fixed

- Marvel Multiverse edges and troubles written between two bonuses now apply:
  `mm + 5 e + 2`, `mm +5 e+2` and `mm + 1d6 e - 1d4` roll with the edge. Before, the
  edge was silently dropped whenever more math followed it, and `mm + 5 t + 2` gave an
  error.
- Marvel Multiverse edges and troubles written one word at a time all count: `mm e e e`
  rolls with 3 edges, like `mm 3e`. Before, three or more were silently ignored, and
  `mm t t t` gave an error.
- Roll sets of a game-system roll with its options written after it work:
  `3 conan tn12`, `3 ex10 irx6` and `3 ex10 irx6 + 1` roll three times. Before, they
  gave the error "Invalid dice expression: 3".

## [2.2.6] - 2026-12-14

## Fixed

- Marvel Multiverse edges and troubles now apply when the bonus is written without
  spaces: `mm e +5`, `mm e+5` and `mm 2e -1d4` roll like `mm e + 5`. Before, `mm e +5`
  silently dropped the edge and rolled a plain `mm` plus the bonus, and `mm 2e -1d4`
  gave an error. A Marvel roll with a bonus followed by more `;` rolls (`mm + 5; 1d20`,
  `mm + 5 ! hit; 1d20`) now rolls every part; before, it gave an error or dropped the
  later parts. A comment after a Marvel bonus keeps its capitals (`mm e + 5 ! Agility`).
  Edges and troubles written after the bonus apply too (`mm + 5 e`); before, they were
  silently dropped.
- The Marvel die's Fantastic result shows as `M`. It showed as `**M**`, with the
  asterisks visible.
- D6 Legends rolls take math written with spaces: `8d6l + 2` rolls like `8d6l+2`.
  Before, it gave an error.
- A negative number after `+` or `-` works: `1d20 + -2` rolls `1d20 - 2`, and
  `1d20 - -2` rolls `1d20 + 2`. Before, it gave an error.
- An operator with no number or dice after it now says so (`` `+` needs a number or
  dice after it ``), and a number too large says it is too large. Both said
  "Invalid modifier '+' - contains operator".
- Results and notes count one thing in the singular: "1 success", "1 failure",
  "1 botch", "1 die botched", "Cut 1 highest die", "Wild die exploded 1 time",
  "1 pair of 10s", "1 special effect",
  "1 failure (1s) cancelled by 1 success (10s)".
- Wild Words dice removed by a cut (`ww4c2`) now show struck through. Before, only the
  note said which were cut.
- A comment mark with no text (`1d20 !`) no longer shows an empty `Reason:`.
- `/purge` refusals (no permission, a count outside 2-100, or the bot lacking
  permission in the channel) are now shown only to the user who ran it. Before, the
  whole channel saw them.
- `/roll help` with an unknown topic lists the topics. Before, it gave the error
  "Invalid dice expression: help".
- Roll sets of a game-system roll with a bonus now roll: `3 ex5 + 2`, `2 age + 3`,
  `2 sil3 + 1`, `3 2hsk + 1`. Before, they gave the error "Invalid dice expression: 3".
- When one part of a `;` roll has a comment and a later part has an error, the request
  shown with the error now includes every part: `1d20+5 ! attack; 2d6 x3` shows
  `1d20+5; 2d6 x3`. Before, it showed only `1d20+5`. Private multi-rolls show every part
  in their header the same way.
- The Open Legend help now says to net advantage and disadvantage yourself (advantage 2
  and disadvantage 1 is `ol5a1`). It described combining `a2` with `d1`, which no roll does.
- Startup now stops with an error when a multi-process shard range runs past
  `TOTAL_SHARDS` (for example `SHARD_START=48 SHARD_COUNT=16 TOTAL_SHARDS=64`, which
  would boot a shard 64 that doesn't exist and retry it forever).

## [2.2.5] - 2026-12-13

## Fixed

- Dice the roll drops now show struck through beside the roll's own dice, not after
  added dice: `2d20 k1 + 1d4` shows `[11, 3]` ~~[3]~~ + `[1]`. Before, it showed
  `[11, 3]` + `[1]` ~~[3]~~, which looked like the d4 had dropped a 3.

## [2.2.4] - 2026-12-12

## Changed

- Keep, drop, explode and reroll modifiers written after subtracted, multiplied or
  divided dice now apply to those dice, as they already did after added dice:
  `4d6 - 2d6 k1` subtracts the higher of the 2d6. Before, the `k1` went on the 4d6
  and kept only one of them. Write keep or drop before the subtracted dice to apply it
  to the main roll: `2d20 k1 - 1d4` (`2d20 - 1d4 k1` now keeps one d4). Spacing no
  longer changes the result (`1d20 -2d6 k1` and `1d20-2d6k1` now agree), and those
  dice's notes ("2 dice exploded") now show too. A cancel or game-system modifier
  after subtracted, multiplied or divided dice now gives an error (`4d1 - 2d1 c`,
  `1d20 - 1d6 gb`); before, these rolled with the modifier on the main roll or
  ignored it.
- `dh` on its own rolls like `dh 1d10`: a natural 10 explodes and brings Righteous Fury.
- A label on a roll set names each set: `(Attack) 2 1d20 + 5` shows **Attack 1** and
  **Attack 2**. Before, the label was dropped and the sets showed as Set 1 and Set 2.
- Plot dice only take more plot dice (`dp + 1d6`). Other dice added to a plot roll
  (`dp + 1d20 + 5`) now give an error; roll them beside it: `1d20 + 5; dp`.

## Fixed

- A private roll (`p`) inside a roll set stays private when a label or another flag
  comes first: `(Stats) 6 p 4d6 k3` and `s 3 p 1d20` were posted publicly. Its error
  is private too, when it has a typo. The other flags (`s`, `nr`, `ul`) inside a roll
  set are kept the same way: `p 3 ul 4d6` now shows its dice unsorted.
- `dh d10` and `wng d6` roll one die, like `dh 1d10`; before, `dh d10 + 4` always
  came out as 4.
- `nr` on a roll set no longer shows the Total.
- A die that drops to -1 after a penalty (`6d10 - 2 t7`) shows as -1, not as the
  Marvel logo.
- The Silhouette note counts the extra 6s correctly ("1 extra 6 adds +1").
- `vtm2h3` explains that Hunger can't be more than the pool.
- Very long chains of drops (`d1d1d1…`) no longer slow the bot down.

## [2.2.3] - 2026-12-09

## Changed

- **No change to dice syntax, roll results, or output.** This release is internal
  maintenance only.

## [2.2.2] - 2026-12-06

## Changed

- Godbound, Fudge and plot dice take one modifier per set of dice: `3d8 gb gb`, `4df df`
  and `3dp plot` now give an error. Before, repeating one could stall the bot, and a
  second `df` or `plot` on the same dice changed the total again.

## Fixed

- Dividing a number by dice no longer crashes the bot when the result is too large;
  it gives an error instead.
- `/help alias`, `/help system` and `/help aliens` show their full page again; their
  last lines were cut off.
- An error on a long roll typed with accented or non-Latin characters now shows the
  roll you typed; before, it showed only the error.

## [2.2.1] - 2026-11-28

## Changed

- **No change to dice syntax, roll results, or output.** This release is internal
  maintenance only.

## [2.2.0] - 2026-11-27

## Changed

- One `/roll` can now use at most 50,000 dice, counting roll sets, `;` parts and
  explosions. A bigger request gives an error instead of stalling the bot.
- A threshold of 2,147,483,648 or more (`4d10 t4294967295`) now gives an error. Before, it
  wrapped around and gave a wrong result.
- Dice and modifiers can be typed in uppercase (`1D20`, `4d6 K3`, `P 1d20`).
- A success target written only on added dice (`1d20 + 1d4 t7`) now gives an error that
  shows how to write it. Before, the target was ignored.
- Godbound: dice after `gb` or `gbs` that the shorthand can't read (`gb 1d8 k1`) now give
  an error. Before, they rolled a hidden d20.

## Fixed

- D6 Legends with two or more dice (`8d6l`) now takes a success off when the wild die
  shows a 1, as `1d6l` and the syntax guide say.
- Success, failure and botch counts on added dice now count: `6d10 t7 + 2d10 f1`,
  `6d10 t7 + 2d10 b1` and `6d10 t7 + 2d10 t8` all count every die.
- Shadowrun: the glitch check counts added dice as part of the pool, so `sr6 + 2d6` and
  `sr6 + 2d6 t5` glitch exactly as `sr8` does.
- Godbound: `gb d8` rolls one d8. Before, it rolled a d20 and always dealt 0 damage.
  Damage with math or extra dice (`gbs 1d8 * 2`, `gb 1d10 + 1d6`, `gb 1d8 + d6`) no longer
  adds a hidden d20.
- Hero System: `2hsn1` rolls its half die, and `0hsk1` rolls ½d6 killing damage.
- `+d20+5+1d4`, `1d20 +d4 +5` and `3 +d20+1d4` now roll as written.
- `5 + dh 4d10` gives an error instead of rolling an extra d10.
- A private roll (`p`) followed by a non-breaking space is now private.
- Alien: a pushed roll no longer offers another push.
- Mothership: a passed check now shows the number rolled, as a failed one does, instead of
  "1 successes". A roll set's Total counts the passes ("Total: 2 successes").
- Forged in the Dark and Mutants & Masterminds roll sets: the Total now counts successes
  instead of adding up die values.
- `;` rolls whose parts are all roll sets (`3 4d6 k3; 2 1d20`) now show each part with its
  own request. Before, they merged into one list with a single Total that added the parts
  together.
- Daggerheart: your `! comment` is kept; the Hope/Fear result stays in the roll's note.
- Lasers & Feelings: the note counts added dice.
- Replies close to Discord's limit keep every total and keep your comment, and say
  "Simplified roll due to character limit" when shortened.
- `;` rolls echo each part as you typed it, and a label with `!` in it (`s (Hit!) 1d20`)
  is echoed whole.
- Markdown in your display name no longer breaks the reply, and right-to-left control
  characters are removed from replies.
- Clearer errors for advantage with modifiers (`+d20 e20`), Godbound flags typed at the
  end (`gb 3d8 ul`), and failure or botch counts on added dice.
- Bot hosts: a `SHARD_COUNT`, `SHARD_START` or `TOTAL_SHARDS` that can't be read now stops
  the bot at startup and names the variable. Before, the bot quietly started in another
  sharding mode, which Discord rejects. A malformed `.env` line is now logged (without
  its contents), and stats for shards no longer in use are cleared.

## [2.1.4] - 2026-11-15

## Changed

- **No change to dice syntax, roll results, or output.** This release is internal
  maintenance only.

## [2.1.3] - 2026-11-10

## Changed

- **No change to dice syntax, roll results, or output.** This release is internal
  maintenance only.

## [2.1.2] - 2026-11-09

## Fixed

- When Discord rejects the bot's connection for good (an invalid or reset token, or a
  gateway intent the bot isn't allowed), the bot now exits with the error instead of
  staying up with no connection. A supervisor such as Docker's restart policy (set in
  `docker-compose.yml`) or systemd can then restart it, and the failure is easy to spot.
  Before, the process kept running while the bot showed offline everywhere.

## [2.1.1] - 2026-10-30

## Fixed

- `/help mothership` now says that 00 is always a Critical Success and 99 always a Critical
  Failure, and shows a Skill bonus (`ms45 + 10`). Both have worked since 2.0.0.
- `roll_syntax.md` now lists the Exalted forms that count dice below 10 double: `ex7d8`,
  `ex5ds9`, `ex5t8d9` and `ex10d8t6`.

## Security

- The emSign root certificates are trusted again (RUSTSEC-2026-0382, fixed in 2.0.4). The
  patched copy of the trust store has been removed; the gateway gets the real fix with
  serenity 0.13.

## [2.1.0] - 2026-10-25

## Added

- `irx#` rerolls any die showing exactly # until it shows something else, and `rx#`
  rerolls it once. Exalted charms that reroll 6s until 6s fail to appear are
  `ex10 irx6`: a reroll that lands on 7+ scores, and a 10 still counts double. The
  existing rerolls only covered ranges (`ir#` at or below, `irg#` at or above).

## [2.0.4] - 2026-10-21

## Security

- Fixed RUSTSEC-2026-0382: the private keys of some emSign intermediate certificates are
  public, and the bot's TLS libraries accepted certificates signed through them. Someone
  able to intercept the bot's traffic could have posed as Discord's gateway and captured
  the bot token. The bot no longer trusts any emSign root certificate, and its HTTP
  connections use the fixed rustls-webpki 0.103.16. The gateway library has no fixed
  release yet, so the trust list is patched in this repository (`vendor/webpki-roots`);
  self-hosters building from source need nothing extra.

## [2.0.3] - 2026-10-20

## Added

- The statistics task warns every 15 minutes about any shard in its process that is not
  connected, naming each one. A dropped shard shows the bot offline in every server on it
  and stops `/roll` there, but it never appeared in the logs. The stats summary line now
  shows how many of the process's shards are connected (`15/16 shards connected`).

## [2.0.2] - 2026-10-18

## Fixed

- `/help` described the `nr` flag backwards: it shows the dice and hides the total.
- `/help a5e` showed advantage as `2d20 kh1`; the roll is `2d20 k1`.
- `/help alias` pointed Silhouette to `/help system`, which has no Silhouette section.
- The README's `docker run` mounted the volume where the database is not kept, so
  statistics were lost with the container, and its systemd unit could not write the
  database at all.

## [2.0.1] - 2026-10-15

## Changed

- A roll can ping the users it names again, as in `/roll (@player) 1d20`. `@everyone`,
  `@here` and role mentions still never ping.

## [2.0.0] - 2026-10-15

A full bug hunt: every game system's handler, the parser and the bot's own operations were
reviewed, every roll that changes was checked against 1.8.2, and a new fuzz test rolled over
a million random expressions without a crash, hang or oversized reply. Rules fixes follow
the publishers' own texts.

## Fixed

- **Marvel Multiverse** (checked against the Roll20 compendium): a trouble rerolls the M
  first, as "an M is always considered to be the best die number"; it could reroll a plain
  6 instead. A rerolled Marvel die that shows the logo is an M (worth 6, Fantastic), and a
  trouble that rerolls the M away no longer leaves it shown as Fantastic. A 6 M 6 is an
  ultimate Fantastic success and ignores trouble.
- **Wrath & Glory** (Core Rulebook v2.1): `wng 4d6 !soak`, `!dmg` and `!exempt` never
  reached their mode; they now count Icons with no Wrath Die, as Determination and damage
  rolls do. A one-word comment such as `wng 4d6 !hi` is no longer lost. Total mode
  (`wngt + 2`) keeps the `+ 2`, and `wngw1t` no longer drops its `t`.
- **Mothership** (Player's Survival Guide): a Skill bonus adds to the Stat you roll under,
  so `ms45 + 10` rolls under 55; the bonus used to be ignored. A roll of 00 is always a
  critical success and 99 always a critical failure; 00 used to count as a critical failure.
  With advantage the dropped die was shown twice.
- **Cypher System** (Cypher System Reference Document): `cs 3 + 2` judged success on the
  bare die; it now uses the total. Natural 19 and 20 are minor and major effects only on a
  success, and 17 and 18 add 1 or 2 damage on an attack instead of being called effects.
- `dh 4d10 + 2` and `wng 4d6 + 1` rolled an extra die with the wrong pool; they keep the
  dice you asked for.
- `2hsk1` (Hero System) worked out killing damage from the half die alone.
- An A5E bonus without a sign (`a5e 5 ex1`) became part of the dice (`1d205`).
- `dndstats` with a flag, label or comment (`p dndstats`, `dndstats ! new character`)
  rolled one stat instead of six.
- On success-counting rolls, `-`, `*` and `/` with dice added the dice to the pool:
  `2d1 t1 - 1d1` counted 3 successes. These now report an error; `+ 1d10` still adds a die.
- Godbound treated `* 1d2` and `/ 1d2` as extra damage dice instead of applying them.
- Dropped dice shown struck through now include math applied to each die
  (`4d6 k2 + 1 t5`), so they match the dice listed beside them.
- Savage Worlds, D6 System, Brave New World, Silhouette, Mutants & Masterminds and Marvel
  Multiverse ignored dice added with `+ 1d6`; those dice are now rolled.
- Huge numbers could crash a roll or hang the bot: `1d6 + 1d4000000000`, `d6s4294967295`,
  very large Marvel edges, and modifiers near two billion on several game systems. Dice
  operands and pools now share the 500-dice and 1000-sides limits, and results too large to
  hold report "Result is too large". A dice count too large to read (`99999999999d6`) used
  to roll one die.
- A label, comment or nickname containing `@everyone`, `@here` or a role could ping the
  server through the bot. Replies no longer ping anyone.
- An error about a very long expression could exceed Discord's message limit and fail to
  send. Every reply is now kept within the limit.
- `/purge` in a channel where the bot lacks Manage Messages sent up to 100 failing requests
  and then reported "Successfully deleted 0". It now says which permission is missing, and
  reports how many messages it actually deleted.
- `bot-info` (and the top.gg server count) counted a restarted process twice for up to half
  an hour. Memory between 1000 and 1024 MB showed as "0.99 GB".
- The bot could fail to start if Discord's API briefly failed during startup.

## Changed

- Math on systems that count dice or read the highest die (Alien, Forged in the Dark, Wild
  Words, Lasers & Feelings, and Wrath & Glory tests) was silently ignored; `alien4 + 2`
  rolled four dice. It now reports an error that suggests adding dice instead
  (`+ 2d6`), which these systems treat as a bonus.
- Rolls beyond the dice limits that used to roll anyway now report an error: a dice operand
  over 1000 sides, a D6 System pool over 500 dice, and Marvel edges or troubles left over
  500 after cancelling.
- A bare `3d6 mme` or `3d6 mmt` is now one edge or trouble, as `mm e` is; it was none. Using
  more than one Marvel modifier token in a roll is an error; use `mm 2e 1t`.
- `/purge` is no longer offered in DMs.
- A push at Alien stress 10 (`alien4s10p`) explains that stress can't go higher, instead of
  an error about a roll you never typed.
- `3 dndstats` reports an error: `dndstats` already rolls six sets.

## [1.8.2] - 2026-10-12

## Fixed

- A leading number with math before a target, as in `4 + 4d10 + 1 t7`, was added to every
  die along with the `+ 1`. It now goes on the success count, as it does in `4 + 4d10 t7`:
  the `+ 1` still applies to each die, and the 4 is added to the successes. With only `f#`
  or `b#` and no `t#` (`4 + 4d10 + 1 f1`) there is no success count to put the number on,
  so that now reports an error instead of adding the number to every die.
- Wild Words (`ww`) on anything but d6 (`3d20 ww`) crashed the roll with no reply. It now
  reports "Wild Words only works with d6 dice".

## [1.8.1] - 2026-10-11

## Fixed

- Multiplying by zero was ignored: `3d6*0` returned the dice total and `3d6*0-5` returned
  the total minus 5. `*0` now gives 0, then applies anything after it.
- A roll like `2d6*0+6` was read as `6/2d6` and divided 6 by the dice. It now returns 6.
  Rolls that start with a number divided by dice, such as `100/2d6`, are unchanged.
- A number divided by dice only ever divided on plain dice. In front of success counting or
  a game system it added the number instead (`100/3df` gave the Fudge total + 100,
  `100/4cod` reported 100 successes). Those rolls, such as `100/3d10 t7`, `100/4cod` and
  `100/+d%`, now report an error.
- Only the first of several numbers in front of the dice was used: `10 + 2 + 2d6` rolled
  2d6 + 10 and `2 * 3 + 1d6` rolled 1d6 + 2. The numbers are now worked out left to right
  first, the same order as math after the dice, so these roll 2d6 + 12 and 1d6 + 6.
  Left to right means `2 + 3 * 1d6` rolls 5 × 1d6, not 2 + 3d6, just as `1d6 + 2 * 3` is
  already (1d6 + 2) × 3.
- A number in front of the dice with more math after them (`5 + 1d6 + 2`, `4 + 4d10 - 1`)
  failed with "Unable to parse combined modifier". It now rolls as written: 1d6 + 7.
  Spacing doesn't change the result: on a success-counting roll the leading number adds to
  the success count whether you write `4 + 4d10t7` or `4 + 4d10 t7`.
- Anything else between a leading number and the dice was dropped, leaving a stray `+N`:
  `100/gb 3d8` rolled 3d8 + 100, and `100 - -d%` rolled a plain d100 without the
  disadvantage. These now report an error naming the part that could not be read.
- Very large modifiers (`3d6*2147483647`) could wrap round to a negative total. They now
  report "Result is too large". A roll set whose results add up past that limit
  (`2 1d1 +2147483646`) now shows the real `Total:` instead of a negative one.
- A private roll with a very long result could fail to send. It now falls back to a
  simplified result, as public rolls already did.
- A private roll (`p`) that failed posted its error, with the expression, publicly in the
  channel. The error is now shown only to the person who rolled.
- `/purge` could report "interaction failed" after deleting the messages when Discord
  rejected the bulk delete (messages over 14 days old) and the bot deleted them one by
  one. The bot now acknowledges the command straight away and posts the result when done.
- `bot-info` showed one shard too many at the end of a process's range ("80 to 96" for
  shards 80-95). The startup log had the same mistake.
- Manual sharding (`SHARD_COUNT` without `SHARD_START`) also started one shard past the
  total, which Discord rejects. It now starts exactly `SHARD_COUNT` shards.

## Changed

- `bot-info` reads only the bot's own memory instead of scanning every process on the host.
- The statistics task no longer holds the shard list locked while it writes to the database.
- Documented that in multi-process mode `SHARD_COUNT` is one less than the number of shards
  each process runs, because Serenity's `start_shard_range` treats the end of the range as
  inclusive. The readme and `env.example` examples are corrected to match.

## [1.8.0] - 2026-10-04

## Changed

- Much lower memory use. The bot kept a full copy of every server's channels, roles and
  emojis (about 50 KB per server, ~1.4 GB per 30k servers) only to report server and member
  counts. It now keeps just those two numbers. Server and user totals in `bot-info` and the
  statistics database are counted the same way as before, except that a server that is
  briefly unavailable during a Discord outage keeps its member count instead of dropping
  to 0.
- The "Listening to /roll" status is now sent when each shard connects, instead of as a
  separate update after every reconnect.
- Removed the unused `standard_framework` Serenity feature.

## [1.7.0] - 2026-10-02

## Added

- The Broken Empires RPG skill tests: `tbe65` rolls 1d100 against a skill of 65 and reports
  Success Levels, with Critical Success (+3 SL) and Critical Failure. Add a difficulty
  (`tbe60 hard`), a custom modifier (`tbe60 - 15`), Favor (`tbe60 favor2`), and Expertise
  (`tbe65e4`) in any order after the skill. `/help tbe` covers the rules.

## Changed

- The container image now checks that the bot can run on the image's own system libraries.
  It is compiled on a newer Linux than it runs on, so a dependency update could produce an
  image that built cleanly and then failed at startup. That now fails the build instead.

## [1.6.6] - 2026-10-01

## Security

- Updated rustls to 0.23.45 for RUSTSEC-2026-0285, along with rand and other dependencies.

## [1.6.5] - 2026-09-05

## Fixed

- Daggerheart discarded every modifier added to a duality roll: `dheart + 3` and
  `dheart + 1d6` rolled the extra dice, showed them, then reported the two d12s on their
  own. The total now carries the trait modifier and any added dice, while Hope vs Fear
  stays decided by the two d12s alone.

## [1.6.4] - 2026-09-01

## Added

- Conan skill tests against a Target Number: `conan tn12` counts each d20 at or under 12,
  your Attribute + Expertise. `conan tn12f3` adds your Focus, so dice at or under 3 score
  two successes. A 20 reports a Complication without cancelling a success, and `c19` widens
  that to 19-20 for an untrained test.
- Conan skill pools of 1 to 9 dice, up from 2 to 5.

## Fixed

- Conan reported the number of dice rolled as the success count, so `conan` always said
  "2 successes" whatever the d20s showed.
- Combat dice reported damage as "successes", and a combined attack added that damage into
  the d20 count. The two are now separate, and `cd4 + 3` applies the `+3`.
- Alien RPG's panic table was shifted a row from 7 upward: Nervous Twitch was missing, every
  result read one step too severe, and it ended in a "Heart Attack" that is not in the game.
  It now matches the rulebook, and the panic roll reads `1d6` however many stress dice
  came up 1.
- Hero System killing damage used the 6th Edition STUN multiplier of 1d3. 5th Edition rolls
  1d6-1 with a minimum of 1, so `3hsk` reaches 90 STUN again instead of stopping at 54.
- Mothership advantage could hand you the worse of two rolls by preferring a critical failure
  to an ordinary one. Disadvantage had the mirrored problem and shielded you from critical
  failures.

## Changed

- `/roll conan` with no Target Number now shows just your 2d20 faces, to read against your
  own sheet. No other game system changed.

## [1.6.3] - 2026-08-31

## Changed

- **No change to dice syntax, roll results, or output.** Every expression rolls exactly as
  it did in 1.6.2. This release is internal work, versioned on its own because of how much
  of it there is.
- Consolidated 60 blocks of duplicated roll-handling code that had built up as game systems
  were added one at a time, for a net reduction of about 640 lines. Each behavior now lives
  in one place, so a fix reaches every game system at once instead of only the copies
  someone remembers to update.
- Adding a new game system now takes noticeably less repetitive setup, which should shorten
  the turnaround on requests for new systems.
- An expression that adds dice together, such as `1d20 + 2d6 + 1d8`, now uses a single
  random number generator instead of building a separate one for each part. Dice behave
  identically — this was checked by rolling 100,000 of each and comparing the results — and
  each roll costs the bot slightly less work.

## Added

- A regression suite covering 2,223 dice expressions, which pins everything you can see:
  how each expression is interpreted, and for every one that rolls, its exact result and
  exact Discord output. The 358 that are invalid have their exact error message pinned
  instead. A change that would alter any of it now fails the build rather than reaching
  your server.
- Every game system is included. Systems whose dice are fixed by the rules rather than by
  what you type — Savage Worlds' trait die, Wrath & Glory's pool — are now pinned exactly
  too, which previously was not possible.
- Before release, the whole suite was run against both 1.6.2 and this version and the two
  compared: identical interpretation and error messages for all 2,223 expressions, and
  identical results for the 1,088 whose dice cannot vary. The rest were checked by rolling
  each one thousands of times on both versions and confirming the outcomes matched.

## [1.6.2] - 2026-08-28

## Fixed

- Replaced the unmaintained `dotenv` crate with `dotenvy` (RUSTSEC-2021-0141); no change to `.env` handling
- Upgraded `sqlx` to 0.9 and `sysinfo` to 0.39; minimum supported Rust version is now 1.95

## [1.6.1] - 2026-08-25

## Fixed

- Substantially improved dice parsing performance across the board. Every roll is resolved
  faster, and long or modifier-heavy expressions that previously took a noticeable amount of
  time now complete almost instantly.
- Fixed an issue where sustained roll traffic could make the bot stop responding on a group
  of servers until it was restarted manually. Rolls no longer consume enough processing time
  to interfere with the bot's connection to Discord.

## Changed

- `/roll bot-info` now requires the Administrator permission. It reports process and server
  statistics intended for bot operators, and gathering them is expensive enough that it is no
  longer available on the public roll path.

## [1.6.0] - 2026-08-20

## Added

Finally caught up on over 2+ years of feature requests!

- Added Warhammer Fantasy RPG system
- Added syntax update to cyberpunk red

## [1.5.6] - 2026-8-19

## Added

- Added imploding dice (`i` / `i#`): the mirror of exploding dice, subtracting an extra die from the total (#145)

- Fixed Cyberpunk Red and Witcher critical failures displaying the subtracted die as a negative (e.g. `[1] - [-5]`), or as the Marvel logo when a 1 was subtracted

## [1.5.5] - 2026-08-16

## Added

- Added support for The Darkest House

## [1.5.4] - 2026-08-12

## Added

- Added support for Essence20 System

## [1.5.3] - 2026-08-09

## Added

- Added support for Open Legend System

## [1.5.2] - 2026-03-21

## Added

- Plotweaver: added Cosmere RPG plot die support (based on PR #180)

## [1.5.1] - 2026-02-24

## Added

- Resolved an issue related to fractional dice rolls with the Hero System
- Resolved an issue with manual startup of single shard deployments
- Added support for auto creation of databases
- Hero System normal damage (`hsn`) now displays calculated BODY and STUN values
- Fixed advantage/disadvantage rolls with modifiers failing when a comment was included (e.g. `+d20+5 ! testing`) (#175)

## [1.5.0] - 2025-08-24

## Added

- Enhanced dice randomness with cryptographically secure RNG using multiple entropy sources (OS, time, thread, process, memory)
- Support for Daggerheart
- Support for Wild Worlds
- Support for Mutants and Masterminds
- Support for Mothership
- Support for additional Exalted dice rolls

## [1.4.0] - 2025-07-05

## Added

- Made help commands respond in private message to reduce chat spam
- target lower modifier (tl) 
- keep middle modifier (km)
- double success modifier (t{num}ds{num})
- reroll greater (rg) and reroll greater indefinite (irg) modifiers
- DoS validation checks
- Guarantee of Discord 2000 character message limit compliance 
- Support for Cyberpunk RED
- Support for Witcher d10
- Support for additional wrath dice for wrath and glory
- Support for Cypher System
- Support for Brave New World
- Support for Conan
- Support for Silhouette
- Support for D6 Legends
- Support for World of Darkness Homebrew 10s cancel 1s
- Support for Vampire 5e
- Support for Laser and Feelings
- Support Level up D&D 5th Edition
- Support for Forged in the Dark
- "stability and performance improvements"

## [1.3.0] - 2025-07-03

## Added

- Added support for Marvel Multiverse game system

## [1.2.2] - 2025-07-02

## Added

- Resolved an issue related to WoD/CoD roll syntax

## [1.2.1] - 2025-06-29

## Added

- Resolved an issue with the d6 system alias

## [1.2.0] - 2025-06-29

### Added

- Start of new feature development!
- New alias added : Savage worlds /roll sw8
- Added critical glitch reporting to shadowrun

## [1.1.1] - 2025-06-28

### Added

- Updated to rust 2024

## [1.1.0] - 2025-06-23

### Added

- Bot is now at feature parity with the previous ruby version

## [1.0.0] - 2025-06-21

### Added

- Initial Commit :)
