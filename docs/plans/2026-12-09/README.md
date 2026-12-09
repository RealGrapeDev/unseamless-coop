# Fix plan, 2026-12-09 (build 25, the third normal playthrough) -> build 26

Build 25 (HEAD fde2920; plan `docs/plans/2026-12-08/` specs 01-14, PORT 143-157; live switches 185-208, reserved 191
`copy_flip_rebuild`, 195 `boss_start_distance`, 196 `far_boss_on_guest`) was played by the owner (host) and a friend
(guest) for about 41 min (2026-12-09 about 00:41-01:23 UTC): the Chapel's Grafted Scion, Limgrave, Melina and Torrent,
graces, the Roundtable, an NPC sign, spirit ashes, Margit, crits and parries, Torrent rides, a death with spectating.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796776885-20204.log` and the guest's forwarded lines
(`...-20204-*peer*.log`); the guest's upload `dist/session-logs/2026-12-09-01-22-59_Partner_<id>/` (log and launcher.log);
the host's upload `dist/session-logs/2026-12-09-01-23-03_Host_<id>/`. Clock: times are the host's (= the shared clock);
the guest's own log reads about 4.4 s ahead (checked on the 950 scene and the 0x4E tallies).

Status (2026-12-09): plan written; nothing built or run. Each fact in the specs is restated in words and addresses;
listings stayed in the session scratchpad.

## What the session showed, item by item

### 1. Torrent: a guest's rest never starts Melina's first meeting (high) -> spec 01

Melina's first-meeting event runs only in the host's world and checks only the host's player. When the guest sat, the
host's check failed and nothing happened; only when the host sat did the scene play, and Melina's Torrent offer came on
the host. The guest-side design (2026-12-05b spec 05, direction B) was never built. Spec 01 lets the guest's own game run
the meeting as the walker, with the host's game answering ready or busy. What the guest's "pan" was is not logged (low).

### 2. Margit never starts when the guest walks up (high on the cause) -> spec 02

Margit's start is a distance test against "this game's player"; build 25 kept that kind of start reserved (195), so only
the host's body counts. Region starts by a guest work live. Spec 02 builds 195: the guest's game reports its own verdict,
the host starts the fight, and the guest is the walker. The guest's walk-in itself is the owner's report only.

### 3. The host's spirit summons are invisible to the guest (high) -> spec 03

The spirit-create message arrives (byte tallies match) but the game's reader drops any element outside the three
Colosseum maps. Deletes have no such check, which is why only deletes got through. Spec 03 lifts that check, both ways.

### 4. A parried attack still hurt the guest (high) -> spec 04

The host's game left the guest's parry to the guest, as designed, but the force-parry block (left vanilla in build 25)
parried anyway from the host's late copy; the boss staggered, and the guest's own game, past its parry window, took the
hit. Spec 04 hands the force parry to the parrier's game too (an owner decision: it reverses 2026-12-08/05 decision 5).

### 5. Crit co-op: no hits during the riposte, and a stagger loop (high / medium-high) -> spec 05

The other player's swings never reach the damage apply while the enemy is thrown; every opened hit came on the last frame
or in the 3 s tail. Those tail hits take stance, so the boss broke stance 6 times in 70 s. Spec 05 lets hits through the
hit test's thrown filter in the crit only, ends the window with the get-up, and keeps opened hits from taking stance.

### 6. The Chapel: the host drops, both go to the graveyard (high on the mechanism) -> spec 06

Nobody died: the scripted loss holds the host (world owner) at 1 HP and moves both games on; the guest has no such floor
and would really die. Spec 06 makes the host die like the guest (held, spectating) while a partner fights on; the story
move comes at the end (a win or a wipe). Alone: vanilla.

### 7. A guest's NPC sign needs the host nearby, and our "host's world" text (high / certain) -> spec 07

Our sign code shows and answers a guest's sign only while the host's game shows it, and the sign is placed by the host's
own region test. Spec 07 lets the guest's presence count, answers by availability, and shows the game's own summon text
instead of ours.

### 8. Graces: LOST GRACE DISCOVERED replays on the host; the guest cannot sit at The First Step (high / medium / low) -> spec 08

The game marks a partner's grace "touched" only on a Client, so the host replays the discovery when it walks up. On the
guest, a host-lit grace misses the list byte the sit test reads. Spec 08 uses the game's touch request on both games,
brings our short text back after a near banner (owner), and stops an unloaded Roundtable grace from answering usable.
The "Table of Lost Grace" prompt near The First Step is a guess (low); a press probe names it next time.

### 9. Talk not heard: the Roundtable and a late Melina (medium-high / medium) -> spec 09

Two scripts share one talk key in the Roundtable, so each line was sent with its END in the same frame (silence), and
lines were absorbed as "both play it". Melina's relayed line started on a script with no character before her mirror
existed. Spec 09 keys talk by its owner, ends a key only when all its scripts stop, and starts Melina's lines on her
mirror.

### 10. Melina's mirror late and motionless (high / high; facing low) -> spec 10

The mirror's arming used up the right grace's try while the watcher was out of range, so she came 22 s late; and nothing
mirrors her gestures. The facing complaint contradicts the log (her yaw matched); probes first.

### 11. A riding partner: no jump on/off, seated before the horse, a stuttering nameplate (high / medium-low / medium) -> spec 11

Our dismount resync cuts the jump-off 75-84 ms in; the mount likely resolves before the horse copy is active; a riding
copy snaps on about 2/3 of its updates (none on foot). Spec 11 lets the dismount play, mounts after the horse is active,
and keeps the rider from snapping.

### 12. Spectating: no swap highlight, the spectator's own arrows (high / medium-high) -> spec 12

Only four slots go through our watched-items path, and the HUD's change animation is started elsewhere. Spec 12 adds the
watched player's ammo and triggers the game's own swap effect.

## What gets built

Build 26 = these specs, in order (what hurts play most first). Each spec's research is done first, read-only, its answer
in its PORT item. A research-gated part stopped by its stop rule keeps its switch index: `LIVE_NAMES` text "reserved: not
built in build 26 (see PORT item N)", `LIVE_ON` true, one install line, its probes ship.

| spec | key | what | switches | PORT |
| --- | --- | --- | --- | --- |
| [01](01-guest-rest-starts-the-story.md) | `guest_rest_story` | a guest's rest runs Melina's first meeting on its own game | 209 (reserved: stopped, probes ship) | 158 |
| [02](02-a-guest-walks-in-on-margit.md) | `boss_start_distance` | distance starts by any player (Margit) | 195 built | 159 |
| [03](03-spirits-seen-on-both-games.md) | `spirit_create` | the Colosseum-only create check lifted; unloaded blocks wait | 210 (reserved: stopped, probes ship) | 160 |
| [04](04-force-parry-one-verdict.md) | `force_parry` | the force parry left to the parrier's game | 211 | 161 |
| [05](05-crit-coop-hits-and-stance.md) | `crit_coop` | hits on a thrown enemy; the window ends with the get-up; no stance from opened hits | 212-213 | 162 |
| [06](06-chapel-loss-for-both.md) | `scripted_loss` | the host dies like the guest in the Chapel's scripted loss | 214 | 163 |
| [07](07-guest-signs-without-the-host.md) | `npc_signs` | a guest's sign without the host near; the game's own summon text | 215 | 164 |
| [08](08-graces-touched-the-games-way.md) | `grace_touch` | the touch request on both games; banner then text; unloaded graces unusable | 216-217 | 165 |
| [09](09-talk-heard-on-both-games.md) | `talk_sync` | talk keyed by owner; END when all scripts stop; Melina lines on her mirror | 218-219 | 166 |
| [10](10-melina-mirror-on-time-and-moving.md) | `melina_mirror` | arming waits for range; her animations mirrored | 220, 221 reserved (stopped, probes ship) | 167 |
| [11](11-a-riding-partner-looks-right.md) | `riding` | dismount plays; mount after the horse; no rider snaps | 222-224 | 168 |
| [12](12-spectating-shows-ammo-and-swaps.md) | `spectate_items` | watched ammo; the game's swap effect | 225, 226 reserved (stopped, probes ship) | 169 |

Merged on purpose: crit (a)+(b) (one gate), grace (a)+(c) (one touch request), Roundtable talk + Melina's relay (one
`talk_sync` start), mount + dismount + nameplate (one rider/horse copy).

New progress kinds (after 69 `KIND_SPIRIT_SLOT`): 70 `REST_STORY`, 71 `REST_STORY_ANSWER` (01), 72 `DISTANCE_START` (02),
73 `SIGN_AVAILABLE`, 74 `REGION_IN` (07), 75 `MELINA_ANIM` (10). The items message (kind 28) gets version 2 (12).
As built: 72, 73 and 74 are used; 70, 71 and 75 stay unused (01 and 10's animation part stopped by their stop rules).
A build 25 peer logs 72-74 as unknown kinds and cannot read an items message version 2.

## Owner decisions (defaults the specs use)

Nothing needs an answer before the build.

| choice | default |
| --- | --- |
| 1. A guest gets Melina's first meeting (and Torrent) even if the host already met her (01) | yes (what happens to the host happens to the guest) |
| 2. In the guest's Melina meeting, who skips the scene; does a far host see it (01) | the guest skips; a far host sees nothing |
| 3. A guest who walks up to a distance-start boss controls its scene (02) | yes (the walker rule) |
| 4. The parrier's game decides every parry, force parry included (04; reverses 2026-12-08/05 decision 5) | yes |
| 5. Crit co-op window = while the enemy is thrown and still getting up (no fixed 3 s tail); opened hits take HP but no stance (05) | yes, yes |
| 6. In the Chapel, a host who drops first really dies and spectates while the guest fights on (06) | yes |
| 7. Our summon texts removed; the game's own summon texts shown on the guest; failure texts without "host" (07) | yes |
| 8. A near partner's discovery: the game's banner, then "<who> discovered <place>" 2 s later (08) | yes |

## Live switches of this batch

| index | name | spec | default | stamp |
| --- | --- | --- | --- | --- |
| 195 | `boss_start_distance` (reserved -> built) | 02 | on | none |
| 209 | `guest_rest_story` | 01 | on | `[defaults 2026-12-09a]` |
| 210 | `spirit_create_any_block` | 03 | on | `[defaults 2026-12-09b]` |
| 211 | `force_parry_sole` | 04 | on | `[defaults 2026-12-09c]` |
| 212 | `crit_thrown_hits` | 05 | on | `[defaults 2026-12-09d]` |
| 213 | `crit_stance_kept` | 05 | on | `[defaults 2026-12-09d]` |
| 214 | `scripted_loss_host_dies` | 06 | on | `[defaults 2026-12-09e]` |
| 215 | `npc_sign_anywhere` | 07 | on | `[defaults 2026-12-09f]` |
| 216 | `partner_touch_request` | 08 | on | `[defaults 2026-12-09g]` |
| 217 | `grace_unloaded_unusable` | 08 | on | `[defaults 2026-12-09g]` |
| 218 | `talk_key_owner` | 09 | on | `[defaults 2026-12-09h]` |
| 219 | `talk_on_mirror` | 09 | on | `[defaults 2026-12-09h]` |
| 220 | `melina_rearm_in_range` | 10 | on | `[defaults 2026-12-09i]` |
| 221 | `melina_anim_mirror` | 10 | on | `[defaults 2026-12-09i]` |
| 222 | `dismount_waits` | 11 | on | `[defaults 2026-12-09j]` |
| 223 | `mount_after_horse` | 11 | on | `[defaults 2026-12-09j]` |
| 224 | `rider_no_snap` | 11 | on | `[defaults 2026-12-09j]` |
| 225 | `spectate_ammo` | 12 | on | `[defaults 2026-12-09k]` |
| 226 | `spectate_swap_highlight` | 12 | on | `[defaults 2026-12-09k]` |

As built, 209, 210, 221 and 226 are reserved (stopped by their stop rules: `LIVE_NAMES` "reserved: not built in build 26
(see PORT item N)", on, one install line, gate nothing; their probes ship). 195 `boss_start_distance` went from reserved
to built (02). The merged table ends at 226 (227 entries), stamp `[defaults 2026-12-09k]`. Parallel copies use the 2026-12-08 rule
(each copy appends from 209 with stamp a; the merge renumbers to this table). 191 and 196 stay reserved.

## What normal play will show (no test sheet)

- A guest rest at a first-meeting grace (as built: probes only): "melina_story: guest rest at grace ..." and the 950
  verdict line (01).
- Any distance-start boss: the guest's edge line and the host's "started" (02).
- Any spirit summon (as built: probes only): "0x4E element read: ... the game's check passes|refuses it" and the block
  of each create sent (03).
- Parries: "force parry left to" then a claim (04). Crits: slot-7 hits while thrown, "took 0" stance (05).
- The Chapel with the host down first: "vetoed", held death, the end reason (06).
- A guest sign use: "region tested yes", "available", "joined" (07).
- Every grace find: "touch request set" on the other game; every press: the press probe (08).
- Every NPC talk: owners per key, no same-frame END (09); the next Melina mirror: range waits, animation lines (10).
- Every mount/dismount and riding window: node sequences, snaps near 0 (11); the next spectate: ammo and highlight lines (12; as built the highlight is probes only: "watched slot ... changed" and "own slot ... changed").

Still unknown after this batch, by design answered by lines: the "pan" at the guest's rest (01); 3[23]/3[0] (02); the
Chapel copy's trigger (06); where a far-host NPC appears (07); the Table prompt (08); one or two Roundtable speakers (09);
Melina's facing (10); the other ride ends and the tag's position (11); the highlight's trigger (12).

## Gates for the whole batch

`cargo test --workspace`, `cargo clippy --release -- -D warnings`, the release build, `node scripts/port/check-source.cjs
"<eldenring.exe>"` exiting 0 with every new prologue and landmark `matches` (and `arity ok` for each new returning hook),
no Cargo.lock change. Research first (read-only, listings only in the session scratchpad), answers in PORT 158-169.
Before the owner publishes: reviewers per spec, a fixer, a second review, build 26 committed and published from a clean
tree.
