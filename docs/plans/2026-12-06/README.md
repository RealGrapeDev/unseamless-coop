# Fix plan, 2026-12-06 (build 22)

Owner, after build 21's live session (test 7: host = the owner, guest = a friend on another PC, about 28 minutes; both
games closed normally):

- "Spectating works properly. However the Ash of War / Skill still shows at their own, and not the player they are
  spectating."
- "Guest spawned in about 5 seconds after the cutscene, however the guest was invisible to the host. The guest could
  see the host, but not the other way around. Having the host teleport and reload themselves fixed the issue."
- "Neither the guest or the host could enter through a yellow boss fog wall. The prompt never appeared."
- "Merchant Kale and Princess Ranni look like ghosts to the guest. The guest is able to interact and speak with them,
  but they are visually ghosts."
- "Torrent is invisible for a brief moment before coming visible to both the host and guest."
- "The guest melina cutscene worked properly, no black screen. However the guest could not see Melina on the ground
  talking to the Host, nor could the guest hear Melina talking."
- "The guest is unable to touch the grace after pressing f10 to leave the game. This is fixed by the guest opening the
  map and teleporting to the grace, causing the prompt to reappear after they reload."
- "The guest had their own Melina cutscene when they went into their world, causing them to get the other dialogue
  where melina mentions they have the ring already, like it does in NG+."
- "After the guest rejoined the host, they got on Torrent, and they went invisible with torrent. They appeared to be
  spazzing out. When they got off torrent, the issue fixed. The issue was fixed for the host by the host teleporting
  to the grace and reloading."
- "The guest is unable to see the golden summon signs."
- "The guest experiences stamina regeneration significantly more slowly compared to normal."
- "The guest claimed they had to parry earlier than normal to get the timing off. They claimed the ping seemed more
  noticeable compared to playing on regular Seamless Coop. I noticed they when they got hit it was significantly more
  delayed than playing on Seamless Coop."
- "The movement visually was not very smooth. There were definitely moments where the guest seemed to be moving in
  30fps, or teleporting around. The nameplate also seemed to skip around a lot at times, either way it was not smooth
  visually."
- "Margit bossfight had some issues, the host experienced margit repeating his second phase transition voiceline over
  and over again, the guest did not experience this, but once the guest heard it once, it fixed it for the host."
- "When the Host died, margit spoke his dialogue to like the bossfight was over, margit spoke it again when the guest
  died as well."

Where this plan came from: the build 21 logs of both games (the host's own log, the guest's full log uploaded by its
launcher, the guest's two live-forwarded copies), two investigators per problem, a judge who re-checked their evidence
in the logs, the code and (read-only, with dumpbin and `scripts/port/peek.cjs`) the game executable, and a sweep of
both logs for everything else. The judges' full write-ups and listings stayed in the session scratchpad (not kept in
the repo; every fact the specs use is restated in them, in words and addresses). Nothing in these specs has been built
or run in the game.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796602075-21820.log` (H below), guest
`dist/session-logs/2026-12-07-00-36-32_Partner_<id>/logs/unseamless_coop-1796602088-24304.log` (G), the forwarded
copies `run/unseamless-coop/logs/unseamless_coop-forwarded-1796602075-21820-peer-k84fd21a4.log` and
`...-L2-peer-k84fd21a4.log`. **The guest's clock read 13.0-13.4 s ahead of the host's this run** (build 20: 5.6 s;
two investigators' 5.6 s and 2.7 s were wrong); the specs give each line in its own PC's clock. Spec 04 adds a
side-channel clock so the next logs carry the offset.

Status (2026-12-06): plan written, nothing built. Build 21 = commit 1a00456. Later the same day: specs 01-13 built,
reviewed and merged into the repo in spec order (uncommitted; static only, NOT run in game); each spec's plan ends
with its "Merge into the repo" note, and its PORT item with a "Merged" bullet. Then an independent review (5 fixes),
the owner's guest-first Melina rule (spec 06, `melina_share_guest_first`) and a test sheet with no switch edits
(owner: testers never edit the switch file). Published as build 22 on 2026-12-06 (DLL d8cb1fda), NOT run in game;
next run docs/SEAMLESS-TEST-8.md.

## What the session showed

Build 21's own fixes worked live: the guest's cutscene end wait (no black screen), door and lever prompts for the
guest (5 uses, each applied on the host), the Scion return (the guest back about 5 s after the host's cutscene) and
spectating at the death mark (15 ms after the game's mark on both games). No panics, no failed hooks, both games
closed normally, privacy clean.

### 1. No boss fog prompt, for anyone (high confidence; our own bug)

Our door probe's hook on the game's prompt-region function passed it 5 of its 7 arguments. The two missing ones (a
dummy-poly offset and a radius margin) were junk, so the fog's box landed at the asset's origin and never contained
the player; the prompt was never drawn. This hook is installed whatever its switch says, so every script prompt of
that kind (boss fogs, imp seals, script levers and lifts) has been dead since build 13. Doors use another path, which
is why build 21's door fix worked. → spec 01.

### 2. The guest invisible to the host after the Scion return (high confidence)

After any death that ends in an in-session respawn, the survivor's game keeps the game's death fade on its copy of the
dead player (alpha 0), and the game's own target rule then neither draws nor updates that copy. In vanilla the dead
phantom leaves, so nothing ever undoes it; the game's own restore runs only for enemies. Only the viewer's reload built
a new copy. It also hits the Margit deaths, in both directions. → spec 02 (revive the copy in place).

### 3. The guest invisible and "spazzing" on Torrent after the rejoin (medium confidence on the pattern)

All bad mounts were on copies the viewing game built while it was not loading (a join or rejoin seen from the host,
the guest's instant join); then the horse and rider are placed about 110 m up and tens of metres off, and the rider's
own updates fight it. Every mount on a copy built at the viewing game's own load was right. Which field is wrong is
not known. → spec 03 (probe; a fix in build 23). Workaround for testers: rest once after a join before riding.

### 4. Movement not smooth, the nameplate skipping (high confidence)

Our own every-frame player sync (60 updates/s) runs into the game's chase rule, which was built for about 12/s: each
missed frame is a stop and the next a double step, and on Torrent two steps in one frame make the game snap to the
target. Our nameplate dot follows the same position. → spec 04 (give the game's chase a two-frame time base; about
12-17 ms more lag, still about 80 ms below vanilla timing).

### 5. Parrying earlier, hits looking delayed (our transport: high confidence it is NOT the cause; the rest unknown)

Matching about 3,500 game messages between the logs: the game link's round trip is about 76 ms, one way 59-74 ms at
our fast tick; nothing is queued or relayed. Who decides a hit or a parry on the guest, and whether the guest's copy of
the enemy is late, are unmeasured. → spec 04's probes (a shared clock, hit/animation stamps) and a 2-minute
vanilla-timing phase in the next test.

### 6. The guest's slow stamina (high confidence)

Our own death debuff (Emaciation) cut the guest's stamina regen to a third. Only the guest got it from the Scion's
scripted loss, because the host is held at 1 HP there while the guest really dies; it lasted about 4 minutes until the
guest rested. The -30 value was a never-confirmed placeholder (every other tier is 10 %). → spec 05. If the friend
also noticed it during the Margit fight (no debuff then), a second cause exists; the probes would show it.

### 7. Melina: the guest's own repeat meeting and the NG+ line (high confidence); not seeing or hearing her (medium)

The guest's own save ended up with the whistle but none of the meeting or acceptance flags (three separate code
paths). At home its own first meeting then played and found the whistle already owned. Melina herself is a local
character the host's grace talk spawns, and her lines run on a talk object our talk relay never sees. → spec 06 (share
the host's acceptance whole; probes for seeing and hearing her).

### 8. Margit repeating his line, and his kill line at each death (high confidence)

Each game runs Margit's talk itself, but our talk relay forwarded his battle lines like a conversation: reports echoed
back and forth, a finished line was started again every 6.5 s, and the dying player's kill line was played on the
other game. The same restart fault repeated Kale's lines. → spec 07.

### 9. Kale and Ranni as ghosts on the guest (high confidence)

A game rule at character creation turns NPCs designed as wandering ghosts into phantoms when this game is a visiting
player (Client). → spec 08 (in a session, drop only that "Client" term).

### 10. No golden summon signs for the guest (high confidence on the cause; no fix yet)

The game's own sign scripts place NPC signs only in the player's own world; a session guest is a visitor, as a vanilla
phantom is. Letting the guest see and use the host's signs needs a request to the host and research. → spec 09
(probe).

### 11. Torrent invisible for a moment (high confidence)

On the guest, the host's horse waits up to 3 s for the host's next periodic reply to the guest's "wanted characters"
list; the short fade after that is the game's own (also in solo). → spec 10 (the block owner answers at once).

### 12. The spectate skill box (high confidence)

The skill box is filled by its own part of the HUD step, from the dead player's own weapons; our spectate features
swap only the items and the gauges. → spec 11.

### 13. No grace prompt after F10 (low confidence on the cause)

After the in-place leave everything flag- and event-related was back home, but no grace condition ran until a map
travel reloaded. The gate that refused it is unknown: every grace log is off outside a session. → spec 12 (probe, with
an A/B on the event restart).

### 14. Side findings (the sweep)

- A Golden Seed used at a grace gave the other player a free flask item: the grace menu uses the same give as an NPC
  gift, which we copy (a Sacred Tear may do worse). → spec 13 item 1, the most important side fix.
- The OS memory checks of our probes cost 6-10 ms each on the game thread (about one per 1.6 s on the guest). → 13.2.
- The forwarded guest log is still mostly noise and lost its first 32 records at the rejoin. → 13.3.
- The grace repair never takes; a guest kill right after a host rest gave the host no runes; leftovers. → 13.4-13.6.

## What gets built

Build order = spec order. Probes ship in the same build as the behaviour they support.

| spec | what | switches |
| --- | --- | --- |
| [01](01-boss-fog-prompts.md) | the region hook passes all 7 arguments; an arity check for every forwarding hook; the hook only with `door_watch` on at start | none new |
| [02](02-revive-remote-players.md) | a dead player's copy is revived in place once that player has loaded | `revive_players` |
| [03](03-horse-after-join-probe.md) | horse field and timing probes (log only) | `horse_origin_probe` |
| [04](04-smooth-partner-movement.md) | the chase's two-frame time base; clock ping, hit and animation stamps, frame attribution | `smooth_partner`, `smooth_partner_more` (probes under `net_watch`) |
| [05](05-stamina-death-debuff.md) | no debuff from a scripted loss; Emaciation a tenth; stamina probes; the SpEffect log by effect | `debuff_skip_scripted_loss`, `emaciation_tenth`, `stamina_watch` |
| [06](06-melina-shared-outcome.md) | the host's Melina acceptance reaches the guest's save whole; grace talk probes; a guest-first acceptance reaches the host too (owner, 2026-12-06) | `melina_share`, `melina_share_guest_first` (probes under `melina_watch`) |
| [07](07-boss-talk-and-echo.md) | boss lines stay local; no echo, no replay; the dying player's line quiet while a partner fights | `boss_talk_local`, `talk_no_echo`, `boss_death_line_quiet`, `talk_watch` |
| [08](08-npc-ghost-look.md) | wander-ghost NPCs solid on the guest | `npc_plain_look` |
| [09](09-summon-signs-probe.md) | sign placement and summon probes (log only) | `sign_watch` |
| [10](10-torrent-ready-sooner.md) | the wanted list answered at once; a summoned horse's handshake nudged | `quick_wanted_reply`, `horse_sync_nudge` |
| [11](11-spectate-skill-box.md) | the watched player's skill in the box | `spectate_skill` |
| [12](12-grace-after-leave-probe.md) | grace gate probes after an in-place leave (log only) | `leave_watch` |
| [13](13-session-side-fixes.md) | no grace-menu gift copies; an OS check budget; forward filter; repair and kill-share lines | `no_grace_gift_copy`, `os_check_budget` |

Files edited by more than one spec (build in spec order, keep each spec's part separate):
- `solo_rules.rs`: every spec's switches (append in spec order); 05 (SpEffect log), 07 (boss talk questions), 08 (the
  wander-ghost hook, `log_npc_look`), 12 (`log_talk_env`, `gate_grace_check`, `log_grace`), 13 (grace repair line).
- `horse_watch.rs`: 03 (probe lines, `CHECK_AT`), then 10 (nudges).
- `talk_sync.rs`: 06 (the grace talk poll), then 07 (the refactor). 07's pure `step` must keep 06's poll outside it.
- `flag_sync.rs`: 06 (the bundle, the seed, the double guard), 09 (watched flags), 13 (the grace gift rule).
- `spectate_hud.rs` / `spectate_items.rs`: 02 (`last_watching`), 11 (the skill hook).
- `partner_motion.rs` / `net_watch.rs` / `boss_rules.rs`: 04; `boss_rules.rs` also 05 (`scripted_loss_here`) and 07
  (`is_fight_boss`, `partner_alive`).
- `door_watch.rs`: 01 (the region hook), 13 (`readable` budget, `Known`).
- `scripts/port/check-source.cjs`: 01 (arity check), and every new `*_PROLOGUE`.

Shared numbers (assigned here; the implementer takes the next free one if the tree moved on)
- Progress kinds: 34 `KIND_SKILL` (11), 35 `KIND_MELINA_DONE` (06), 36 `KIND_TIME_PING` and 37 `KIND_TIME_PONG` (04).
  Still free after this: 38, 39, 41-43, 48 and up.
- PORT items: 107 (01), 108 (02), 109 (03), 110 (04), 111 (05), 112 (06), 113 (07), 114 (08), 115 (09), 116 (10), 117
  (11), 118 (12), 119 (13), in docs/PORT-2.7.2.0.md.

## Owner decisions (the defaults the specs use)

All defaults are the judges' recommendations.

| choice | default used |
| --- | --- |
| `door_watch` for test 8 / for a release | on for test 8 (the fog lines); a release may switch it off, and then the region function is not hooked at all |
| Ship the arity sweep of all forwarding hooks in the same build | yes (table test + port check) |
| Retest scope for every script prompt | one boss fog (host first, then the guest alone), one imp seal, one script lever or lift |
| `revive_players` on in build 22 | on, with the switch for rollback |
| The mod writes the fade/alpha/death fields of the other player's copy on this game | yes (its own game's drawing state; the remote player itself is untouched) |
| Remove-and-rebuild of a copy as a fallback | rejected, not kept (it causes the horse problem) |
| Testers' workaround for the horse after a join | rest once (or travel to a grace) after a join or rejoin before riding near each other; on the test sheet |
| Accept about 12-17 ms more partner display lag for smooth motion | yes, 2 frames, `smooth_partner` on; 3 frames by a second switch (the live file is on/off only) |
| A 2-minute vanilla-timing phase in the next test | yes |
| Fixed or adaptive floor | fixed |
| Send enemy sync more often for parry timing | no, not until the probes show the guest's copy of the enemy lags |
| The leftover reliable ping in session_probe | leave it |
| Death debuffs on by default | yes, now the same for both players and milder (ERSC has them on) |
| Emaciation size | 10 % (-5/s), floor at about half the regen |
| The stamina trace on in test 8 | yes, throttled |
| A guest whose save declined Melina at home gets the accepted state | yes |
| A guest-first acceptance writes into the host's save | no (the story goes host -> guest), until planned |
| A guest who joins after the acceptance gets a catch-up | no (item 85) |
| If Melina's body cannot be spawned safely on the guest (build 23) | voice and subtitles without her body |
| The dying player's own boss kill line while a partner still fights | quiet (`boss_death_line_quiet` on); a wipe keeps the last death's line |
| A dead spectator outside the boss's talk range hears its battle lines | no (vanilla: each game runs the boss's talk) |
| A boss whose bar has been gone over 10 s | its talk is shared as normal dialogue |
| Wander ghosts in a session | solid on the guest; an NPC-host ceremony (PMI +0x178) keeps its ghosts |
| Friendly NPCs become targetable for the guest (team 26) | yes, as for the host ("a guest can do by hand everything the host can") |
| Guest and NPC summon signs (build 23) | B: the guest sees the host's signs and touches them; the host's game summons |
| A guest touch with the host far from the sign (build 23) | yes, as a second step after the probe |
| Which signs were meant | assumed: Rogier at Margit's fog and a Stormhill field sign |
| Which horse flash was meant | the partner's horse on each screen (each player's own fade is vanilla) |
| `quick_wanted_reply` | on |
| The spectate skill box | the watched player's skill, grey and FP mark included |
| Before the watched game's first skill message | an empty box, never your own |
| Two F10 leaves in the next test, one with `leave_events` off | yes |
| If the grace probe shows "enemy near" after the in-place reset | keep the reset for now, decide after the probe |
| An automatic reload after F10 until the grace fix | no; the map travel stays the workaround |
| Grace menu gives (flask upgrades) shared | no: each player upgrades their own flasks |

## What only the next live run can prove

One session (SEAMLESS-TEST-8, written when build 22 is published), in this order:
- **01**: Margit's fog (or any boss fog): the host walks up first, `in region` and `verdict 0->1` on both games, the
  prompt shows; next fog the guest walks up alone and passes; one imp seal and one script lever or lift.
- **03** (right after the first join, before anyone reloads): each player mounts next to the other, both directions;
  then one rests and mounts again. The created / field lines name the wrong field.
- **02**: the Scion's scripted loss (the guest dies): the host sees the guest within about 2 s of the guest's load, no
  host reload; then one plain death each way with the other alive.
- **05**: no debuff after the Scion; the stamina lines read normal regen; one plain death: about 40-41/s.
- **10**: the host whistles near the guest: the guest sees the horse within about 0.35 s.
- **04**: the four 2-minute phases (a off, b 2 frames, c 3 frames, d vanilla timing), on foot and riding, a fight in b
  and d; the owner judges the smoothness.
- **06**: at Gatefront the host sits first and accepts: the bundle lines; the guest later F10s, rests at Gatefront at
  home: no scene.
- **12**: the two F10 leaves of the grace steps (rested grace, other grace, the map-travel control, then `leave_events`
  off).
- **07 and 11**: Margit: the phase line once per game; one player dies while the other fights: no kill line on the
  survivor, the spectator's skill box shows the living player's skill.
- **08**: Kale and Ranni solid on the guest; talk and shop work.
- **09**: the host touches Rogier's sign: the placed / summon lines.
- **13**: a Golden Seed at a grace by each player: not copied.

## Live switches of this batch

Appended after build 21's last switch (`forward_priority`, index 122, stamp `[defaults 2026-12-05j]`). Spec 01 adds
none.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 123 | `revive_players` | 02 | behaviour | on | `[defaults 2026-12-06a]` |
| 124 | `horse_origin_probe` | 03 | probe | on | `[defaults 2026-12-06b]` |
| 125 | `smooth_partner` | 04 | behaviour | on | `[defaults 2026-12-06c]` |
| 126 | `smooth_partner_more` | 04 | behaviour | off | c |
| 127 | `debuff_skip_scripted_loss` | 05 | behaviour | on | `[defaults 2026-12-06d]` |
| 128 | `emaciation_tenth` | 05 | behaviour | on | d |
| 129 | `stamina_watch` | 05 | probe | on | d |
| 130 | `debuff_messages` | 05 | behaviour | on | d |
| 131 | `melina_share` | 06 | behaviour | on | `[defaults 2026-12-06e]` |
| 132 | `boss_talk_local` | 07 | behaviour | on | `[defaults 2026-12-06f]` |
| 133 | `talk_no_echo` | 07 | behaviour | on | f |
| 134 | `boss_death_line_quiet` | 07 | behaviour | on | f |
| 135 | `talk_watch` | 07 | probe | on | f |
| 136 | `npc_plain_look` | 08 | behaviour | on | `[defaults 2026-12-06g]` |
| 137 | `sign_watch` | 09 | probe | on | `[defaults 2026-12-06h]` |
| 138 | `quick_wanted_reply` | 10 | behaviour | on | `[defaults 2026-12-06i]` |
| 139 | `horse_sync_nudge` | 10 | behaviour | on | i |
| 140 | `spectate_skill` | 11 | behaviour | on | `[defaults 2026-12-06j]` |
| 141 | `leave_watch` | 12 | probe | on | `[defaults 2026-12-06k]` |
| 142 | `no_grace_gift_copy` | 13 | behaviour | on | `[defaults 2026-12-06l]` |
| 143 | `os_check_budget` | 13 | behaviour | on | l |
| 144 | `melina_share_guest_first` | 06 (owner decision 2 reversed) | behaviour | on | `[defaults 2026-12-06m]` |

The final `LIVE_FILE_STAMP` is `[defaults 2026-12-06m]`; `LIVE_NAMES` and `LIVE_ON` grow from 123 to 145 entries
(merged 2026-12-06: spec 05 added a fourth switch, `debuff_messages`, so every index after 129 is one higher than this
table first said; the table above is the merged tree's; `melina_share_guest_first` was appended after the merge, when
the owner reversed spec 06's decision 2: off = build 22 as merged).
Existing switches whose meaning grows: `door_watch` (108: decides at start whether the region hook is installed),
`net_watch` (21: spec 04's probes, 13.5), `melina_watch` (120: spec 06's grace talk probes), `forward_priority` (122:
13.3), `npc_solo_look` (37: log only now; its rewrite never fired and is removed).

## Gates for the whole batch

`cargo test --workspace`, both clippy runs with `-D warnings` (as in build 21), the release build,
`node scripts/port/check-source.cjs "<eldenring.exe>"` exiting 0 with every new `*_PROLOGUE` listed as `matches` and
`arity ok`, no Cargo.lock change. Each spec's "Research before code" step is done first (read-only, listings only in
the session scratchpad) and its answer recorded in its PORT item; a research answer that breaks a spec's design stops
that spec and is reported, not worked around. The same process as build 21 applies before the owner publishes:
reviewers per spec, a fixer, an independent second review.
