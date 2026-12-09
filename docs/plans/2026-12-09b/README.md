# Fix plan, 2026-12-09b (build 26, the fourth normal playthrough) -> build 27

Build 26 (HEAD 2c056b9; plan `docs/plans/2026-12-09/` specs 01-12, PORT 158-169; live switches 209-226, reserved 209,
210, 221, 226; stamp `[defaults 2026-12-09k]`) was played by the owner (host) and a friend (guest) on 2026-12-09 about
04:40-05:03 UTC: the Chapel, Melina and Torrent, rides, an NPC sign, Margit with parries. The host's game crashed after
22 min 20 s.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796791251-22440.log` and the guest's forwarded lines
(`...-22440-*peer*.log`); the guest's upload of its first run `dist/session-logs/2026-12-09-04-49-05_Partner_<id>/`
(it ended in Alt+F4; a later run's Alt+F4 is not uploaded); the host's upload `dist/session-logs/2026-12-09-05-03-17_Host_<id>/`.
Clock: the host's; the guest's own log reads about 4.65 s ahead.

Status: plan written (specs 01-07, then 08-15 from the check of build 26's own fixes and the open items, then 16 from
the owner's pouch request). Built 2026-12-09, NOT run in game: all 16 specs, switches 227-236 as the table below,
209/210/221/226 built, 191 still reserved (spec 07 R4 not answered), PORT items 170-185; each spec's "Implementation
notes" give its research answers and deviations. Notes from the log reading are in the session scratchpad (play13).

## What the session showed, item by item

### 1. The host's game crashed when it quit to the title (high on the mechanism) -> spec 01

Quitting to the title is a map exit, and our "stay connected" code stops the game's own leave at every map exit (it has
to, for warps). So the title tore down a session that was still connected, and the guest's next packet reached an object
already being destroyed on a game network thread. This is old (19 identical crashes since 12-01); it needs the partner
still connected, which is why some quits were fine. Spec 01 leaves the session properly first on a quit, host or guest.
Not build 26's fault; no switch to turn off. One question for the owner (decision 1).

### 2. The Chapel still ended for both when the host dropped (high) -> spec 02

Build 26 vetoed the wrong thing. The host's HP floor is not the effect 4290 but the event's "make the player immortal",
which runs only in the host's world. Spec 02 skips that one instruction instead, under the same switch 214.

### 3. The guest's walk-in on Margit was refused as "elsewhere" (high) -> spec 03

The host read the guest's map block from a field the game fills only for its own player, so it was always "unknown",
treated as "another block". Spec 03 reads a field the game keeps for copies, falls back to the guest's own word, and lets
the guest send again after a refusal.

### 4. No "Summoning cooperator" text on the host (high) -> spec 04

The game sent the text; our co-op text filter hid it, because only the guest opened a let-through window, and the window
had one slot. Spec 04 opens windows on the host too, several at a time.

### 5. Margit staggered after one parry (low-medium) -> spec 05

A parry is not counted twice; each guest parry gave one full stagger. Most likely the host's apply asks for the reaction
once where vanilla asks twice. Spec 05 adds the missing first request (research first) and traces vanilla parries.

### 6. The guest's black screen at Melina (high on what, unknown on why) -> spec 06

The guest's copy of the scene never finished starting; while it hung, the host's traffic filled the guest's receive pool
and the network library dropped the link; the trip home then stopped before loading the map. Spec 06 closes a hung scene
start, slows our own sends to a guest in a scene, and never leaves a silent black screen (a message at worst).

### 7. Riding: invisible, stuttering, no whistle, "two of me" (high / medium-low) -> spec 07

Not build 26's switches. A horse copy built mid-world sits at the wrong origin (100 m up or 358 m away) and drags its
rider there; a whistle given mid-world only worked after a load; after a ride end a copy flipped between two spots and
our watch missed it (its trigger was too high). Spec 07 fixes the origin before the summon, ends a far ride so the rider
stays visible, widens the flip watch, and tells the player when the whistle will work if the missing step is not found.

### Build 26's own fixes, checked in the logs (not reported by the owner)

Worked: 212/213 crit co-op (one crit with host hits, stance kept, window closed right), 216 grace touch (no replayed
banner, the guest sits at host-found graces), 219 talk on Melina's mirror, 220 Melina armed on time, 224 no rider snaps
on good copies, 225 watched ammo (hidden path). Fired with no harm, case not reached: 217 (no Roundtable trip). Not
exercised: 218 (no Roundtable talk), 220's rearm paths, 225's shown-ammo path.

### 8. A crit hit by the other player ended Margit's throw early (medium-low, one sample) -> spec 08

The opened hit most likely released the thrown enemy (the apply resets the throw state for hits with one damage byte
set), so he got up 0.65 s early. Spec 08 clears that byte on opened hits (switch 234), with a fallback that waits for
the riposte damage.

### 9. Two grace banners when both players found it at once (low, cosmetic) -> spec 09

Our banner decided 0.5 s after the partner's report, before this game's own touch went out. Spec 09 waits for the own
touch after a recent press (under 216).

### 10. Talk keys keep dead scripts (latent, not seen) -> spec 10

One character's scripts share one owner tag and the registry never drops old ones. Spec 10 drops stale scripts and
counts live same-owner ones (under 218).

### 11. A guest's rest never starts Melina's meeting (high on the cause) -> spec 11

The guest's 950 failed only "is my world" when joined in place, and in the host's world it never starts at all: common
event 0 ends at its own-world guard before it starts 950. Spec 11 answers that guard for event 0 on a client load and
skips every other start but 950 (209 built), with a fallback that runs the meeting's steps.

### 12. The host's spirit summons invisible on the guest (not seen this session) -> spec 12

The game's 0x4E reader refuses the message somewhere (parse, check, leftovers) or the create pointer is null. Spec 12
adds probes for each step and a fallback that creates the spirit from our copy of the host's record (210 built).

### 13. Melina's mirror does not gesture (high on the cause) -> spec 13

Her gestures come with each line on the talker's game. Spec 13 sends each animation change and plays it on the mirror
with the game's own event animation request (221 built).

### 14. Melina's mirror faces the other player; voice unconfirmed (high on the facing) -> spec 14

The mirror copies the sender's yaw. Spec 14 turns her toward this game's player (switch 235) and logs whether relayed
lines are voiced.

### 15. No swap highlight while spectating (low) -> spec 15

Found (static): the flash is a one-frame "select byte" the HUD's own d-pad component sets from this game's presses
(`hud + 0x4E68..0x4E6D`), passed as the slot formatter's second argument and stored at slot +0x143 (1 = "Normal" on the
slot's Flash clip). Spec 15 hands 1 to that formatter call on a watched change (226 built); our cue only if the
read-back fails.

### 16. The watched player's pouch while spectating (owner request) -> spec 16

Owner: "when the spectated player holds their pouch button, the [spectating] player should be able to see their pouch".
Found (static): the pouch panel is one 0/1 byte the HUD step writes every frame from this game's own pouch button
(`hud + 0xC0`; the view shows ItemPanel2 on 1), and its four slots (`hud + 0x9E8`, stride 0x150; pouch slots 0-3) go
through the same slot formatter spectate_items already hooks. Spec 16 sends the watched pouch and its held state as a
new progress kind 76 (kind 28 stays as build 26 reads it), hands the four descriptors to the formatter and writes the
byte after the step (switch 236); fallback: the pouch items in the four normal slots while held.

## Regressions and switches turned off

None. No build 26 switch caused a reported problem: 222 never acted, 223 never replayed (inert), 224 is fine on good
copies, 195/214/215 failed inside their own code (fixed in specs 02-04, same indexes), 211 was idle. Nothing ships off.
If a spec's stop rule fails at build time, that switch ships reserved (`LIVE_NAMES` "reserved: not built in build 27 (see
PORT item N)", on, gates nothing, probes ship); 214 alone would ship OFF (build 25) with a stamp bump (spec 02 stop rule).

## What gets built

Build 27 = these specs in order. Research first, read-only, answers in PORT items 170-185.

| spec | key | what | switches | PORT |
| --- | --- | --- | --- | --- |
| [01](01-quit-to-title-leaves-first.md) | `title_leave` | a quit to title leaves the session first (the crash) | 227 | 170 |
| [02](02-chapel-immortality-skipped.md) | `scripted_loss` | skip 10010031's 2004[12] on the host, not 4290 | 214 kept | 171 |
| [03](03-margit-reads-the-copy-block.md) | `boss_start_distance` | the copy's block from a kept field; re-arm on refusal | 195 kept | 172 |
| [04](04-summon-texts-on-the-host.md) | `npc_signs` | let-through windows on the host, several at once | 215 kept | 173 |
| [05](05-margit-needs-two-parries.md) | `parry_claims` | the vanilla two-request order in a claim's apply | 228 | 174 |
| [06](06-melina-scene-stall-and-trip-home.md) | `cutscene` | close a hung start; trip-home watch; pause sends to a busy guest | 229-231 | 175 |
| [07](07-riding-copies-in-place.md) | `riding` | horse origin before the summon; flip watch; whistle | 232-233, 191 if R4 | 176 |
| [08](08-crit-hit-keeps-the-throw.md) | `crit_coop` | an opened crit hit keeps the throw (release byte cleared) | 234 | 177 |
| [09](09-own-grace-press-wins.md) | `grace_touch` | a recent own press waits for the own touch: one banner | 216 kept | 178 |
| [10](10-talk-registry-drops-stale-scripts.md) | `talk_sync` | stale scripts leave the registry; same-owner probe | 218 kept | 179 |
| [11](11-guest-rest-starts-the-story.md) | `guest_rest_story` | event 0 starts only 950 on a client; the rest handshake | 209 built | 180 |
| [12](12-spirits-created-from-the-kept-record.md) | `spirit_create` | reader probes; a fallback create from the kept record | 210 built | 181 |
| [13](13-melina-gestures-mirrored.md) | `melina_mirror` | her animation changes sent and played on the mirror | 221 built | 182 |
| [14](14-melina-faces-this-player.md) | `melina_mirror` | the mirror faces this game's player; voice line | 235 | 183 |
| [15](15-spectate-swap-cue.md) | `spectate_items` | the game's swap flash via the formatter's select byte | 226 built | 184 |
| [16](16-spectate-pouch.md) | `spectate_items` | the watched pouch: kind 76, the formatter, the panel byte | 236 | 185 |

## Owner decisions (defaults the specs use)

Nothing needs an answer before the build.

| choice | default |
| --- | --- |
| 1. At about 05:03:08 (host clock), did you choose Quit Game / Return to Title? (01; a one-line answer, confidence only) | assumed yes |
| 2. In the Chapel, if the guest dies while the host is still alive, the host is made immortal again (vanilla's scene) (02) | yes; fallback the graveyard |
| 3. Show the game's "<NPC> has died" text on the host too (04) | yes |
| 4. Margit needs his vanilla number of parries from a guest's parry (05) | yes |
| 5. A guest's hung scene start is skipped to keep the link (06) | yes, with a short message |
| 6. A stalled trip home shows "close the game and start again - nothing is lost" after 10 s (06) | yes |
| 7. A horse copy that will not sit under its rider ends the ride on that game, so the rider stays visible (07) | yes |
| 8. Until the whistle fix is found: "Torrent will answer your whistle after your next rest or travel" (07) | yes |
| 9. The other player's hit during a riposte takes HP but never ends the riposte early (08) | yes |
| 10. A grace both players find at the same moment shows only the game's banner, no "discovered" text (09) | yes |
| 11. A guest's rest gets Melina's first meeting and Torrent on its own game, also in the host's world (11; 2026-12-09/01 decisions 1-6 stand) | yes |
| 12. When the game drops the host's spirit summon on the guest, the mod creates it from the host's record (12) | yes |
| 13. Melina's gestures play on the other game's copy of her (13) | yes |
| 14. On the watching game Melina faces that game's player (14) | yes |
| 15. A watched swap plays the game's own slot flash; the slot blinks empty for 0.1 s only if that fails (15) | yes |
| 16. While spectating, the watched player's pouch opens on your HUD while they hold its button; your own pouch button opens nothing then (16) | yes |

## Live switches of this batch

| index | name | spec | default | stamp |
| --- | --- | --- | --- | --- |
| 227 | `title_leave` | 01 | on | `[defaults 2026-12-09l]` |
| 228 | `parry_two_requests` | 05 | on | `[defaults 2026-12-09m]` |
| 229 | `cutscene_start_stall` | 06 | on | `[defaults 2026-12-09n]` |
| 230 | `trip_home_watch` | 06 | on | `[defaults 2026-12-09n]` |
| 231 | `scene_busy_pause` | 06 | on | `[defaults 2026-12-09n]` |
| 232 | `horse_origin_fix` | 07 | on | `[defaults 2026-12-09o]` |
| 233 | `whistle_after_share` | 07 | on | `[defaults 2026-12-09o]` |
| 191 | `copy_flip_rebuild` (reserved -> built only if spec 07 R4 answers; R4 not answered: stays reserved) | 07 | on | none |
| 234 | `crit_hit_no_release` | 08 | on | `[defaults 2026-12-09p]` |
| 235 | `melina_face_here` | 14 | on | `[defaults 2026-12-09q]` |
| 236 | `spectate_pouch` | 16 | on | `[defaults 2026-12-09r]` |
| 209 | `guest_rest_story` (reserved -> built) | 11 | on | none |
| 210 | `spirit_create_any_block` (reserved -> built) | 12 | on | none |
| 221 | `melina_anim_mirror` (reserved -> built) | 13 | on | none |
| 226 | `spectate_swap_highlight` (reserved -> built) | 15 | on | none |

214, 195, 215, 216 and 218 keep their index, name, default and off meaning (214's text changes; 216 and 218 gain rule
tweaks). The merged table ends at 236 (237 entries), stamp `[defaults 2026-12-09r]`. Parallel copies use the 2026-12-08
rule (each copy appends from 227 with stamp l; the merge renumbers to this table). 209, 210, 221 and 226 keep their
index; each ships reserved again ("reserved: not built in build 27 (see PORT item N)") if its spec's stop rule fails.
196 stays reserved.

## What normal play will show (no test sheet)

- Any Quit Game or Return to Desktop: "return to title detected" (or the fallback), the partner's "left the world", no
  crash; every warp still "suppressed" (01).
- The Chapel with the host dropping first: "immortality ... skipped", "fired by dead", held, spectating (02).
- Any guest walk-in on a distance boss: "copy place ... used chr|word", then "started" (03).
- Any guest NPC summon: two "let through" lines on the host (04).
- Any parry: the reaction trace on both games (05).
- Any scene from the host's world on a guest: the 950 read line; pool counts; a stall closed by R5; every trip home
  either loads or logs and shows the message (06).
- The first ride after a join: "horse_origin_fix" distances; any whistle: its outcome; any flip: the alternating line (07).
- Any crit with the other player hitting: the opened-hit line with the throw state before and after (08).
- Any grace both reach together: the "own press ... waiting" line, then "skip(own touch)" (09).
- A Roundtable visit: the talk key lines (live same-owner scripts, dropped stale ones) (10).
- A guest's first rest at a 950 grace: "950 started" at its load, kinds 70/71, the scene and Torrent (11).
- Any spirit summon: the reader/parse verdicts on the other game, and the fallback create if needed (12).
- Any Melina talk: "animation sent" / "played on the mirror", the facing line, the voice line (13, 14).
- Any spectating swap: the own-swap fields and the watched-slot highlight or cue (15).
- Any spectating while the watched player holds the pouch button: "pouch sent ... held 1" there, "pouch shown" here (16).

Still unknown after this batch, answered by lines: the destroyed object in the crash (01, not needed); the 2004 skip's
later steps (02); copy fields in m10 (03); the guest's own summon texts (04); where Margit's two-parry rule lives (05);
why the scene start stalled and what the trip home waits on (06); the whistle's missing step, the flip's second spot,
the jump-on lever (07); whether the 0.65 s early get-up was the release (08); which reader step drops the 0x4E (12).

## Still open (no workable design yet; the next session's logs answer these)

- Melina's voice on the other game: the relayed lines start on her script on time, but whether they are heard is not
  logged. Spec 14's listener line (voice id / lip-sync 0.5 s in) answers it; a guest's Melina heard on the host needs a
  guest rest (spec 11).
- Same-owner talk scripts alive together: spec 10's key line answers it; if yes, the e<entity>.<n> tag next build.
- The game's own swap flash on the spectator (spec 15, trigger found statically): whether one forced frame shows it.
- Not exercised in build 26, kept on, no change: 217 at the Roundtable exit trip (the Table prompt), the seat at The
  First Step / Roundtable after a shared touch, 218's owner path, 220's out-of-range and next-candidate paths, 225's
  shown ammo (watching a player holding a bow). Their existing lines answer them whenever the owner plays those spots.

## Confidence, honestly

Crash: high on the mechanism (20 of 20 crashes, 2 clean contrasts), medium-high that it was a quit to title. Chapel,
Margit walk-in, summon text: high. Black screen: high on what happened, low on why the scene hung. Riding origin: high;
whistle and flip: medium-low. Parry count: low-medium. Crit release: high on the static path, medium-low that it caused
the one early get-up. Double banner: high. Guest rest story: high on the cause, medium on design B (the bank 2000 hook
and its "done" value were read statically this plan). Spirit drop: medium-high on where, medium-low on the fallback.
Gestures: high on the cause, medium on the fix (the game's own request found). Facing: high. Swap highlight: low.
Pouch: high on the byte, slots and formatter (static, end to end), medium-high that the forced byte opens the panel.

## Gates for the whole batch

`cargo test --workspace`, `cargo clippy --release -- -D warnings`, the release build, `node scripts/port/check-source.cjs
"<eldenring.exe>"` exiting 0 with every new prologue and landmark `matches` (and `arity ok` for each new returning hook),
no Cargo.lock change. Research first (read-only, listings only in the session scratchpad), answers in PORT 170-185.
Before the owner publishes: reviewers per spec, a fixer, a second review, build 27 committed and published from a clean
tree.
