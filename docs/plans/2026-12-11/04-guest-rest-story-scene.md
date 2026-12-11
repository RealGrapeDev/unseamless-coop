# 04. The guest's rest at a Melina grace waits for a 0x68 that never comes; R5 cuts a started scene (item 1)

## Facts (host clock; the guest log reads +7.85 s)

- 22:47:27.94: the host answered ready to the guest's rest at grace 6 (1042372950, kinds 70 / 71). 22:47:28.55: on
  the guest, 950's "is my world" answered 1, 951 and 953 came on, and its own 950 ran 2002[3] (cutscene 60420005, key
  0x3b6). On a guest that step stores ONE wait and returns 1; only a host 0x68 {event id, key, cutscene} resumes it
  (the consumer `0x14058A4B0` matches id and key; a 0x68 for no running event plays directly; for a running event with
  no wait it stays queued). The host never sends a 0x68 for a guest's own 950, so nothing played: the guest sat at the
  grace ("stuck in grace").
- 22:47:32.67: the host pressed its own grace and rested; 22:47:33.74 its own 950 played and sent the 0x68; the guest's
  stored wait resumed (it survived the followed world reset) and played as a follower: 0x1, 0x491, 0x495, 0x8f, 0x8b,
  0xa3. 22:47:44.00 the host skipped; the guest went 0x2a3, then 0x621 (Finish: bit 0, no started bit 0x2).
- 22:47:44.58: R5 (`start_stall_frame`, core `cutscene::start_stalled`, 4 s since the play request) read the Finish
  state as a start that never came and closed the scene after 10.8 s ("The scene was skipped to keep you connected");
  the host's end came 100 ms later.

## The change

- Switch 241 (`rest_story_scene_ask`): boss_intro's bank-2002 hook, after the game's own handler ran a step of 950:
  - on a guest with a ready answer for its rest (`solo_rules::rest_story_ready_since`), not asked yet for that answer,
    and the wait stored for this very event and key: progress kind 79 (new; id 950, who `key cutscene`) to the host
    (core `melina::scene_ask_due`);
  - on the host: the time its own 950 reached its scene step.
- The host (flag_sync's dispatch, game thread) sends the 0x68 through the game's own send without playing it (the
  far-hold's `send_0x68`) when core `melina::scene_send` passes: its own switch on, event 950 with a 6042000N cutscene,
  an unused ready answer to this guest in the last 60 s (recorded by `on_rest_story`), no scene playing or queued here,
  its own 950 not at its scene in the last 60 s, and this guest the only other member (the send goes to every member:
  another guest's 950 would queue it, or play it directly once met). Each ready answer gets one send. It answers kind 79
  `sent <steam>` / `refused <steam>`.
- The guest's scene is a follower scene with no host scene behind it: on `sent`, the guest takes boss_intro's walker
  control (skip prompt when only the follower test fails, its press to the host, its phases to the host); the host sends
  the early 0x66 at the guest's start word, or 5 s after the 0x68 with no word (research 3 of 2026-12-08/04: an early
  0x66 only sets the bit the follower's end step reads), and a skip from that guest as 0x39 {id}.
- No double play: a guest that asked in the last 60 s drops a further 0x68 for 950 once its own wait is no longer
  stored (the host resting at its own grace later; core `melina::second_scene_dropped`). The first 0x68, the wait still
  stored, is never dropped.
- The guest's 8 s safety (`scene_safety_due`: 9001 / 9021 cleared, "Melina's meeting could not start.") still covers a
  refusal or a lost message; the wait then stays stored and a later host 0x68 resumes it, as in build 27.
- Switch 242 (`start_stall_after_start`): R5 keeps per scene whether bit 0x2 was seen (core `StartedSeen`) and never
  closes a scene once it was (`start_stall_close`); a scene that never starts is still closed at 4 s.

## Only logging

- Guest, every own 950 step: `this guest's own 950 2002[i] cutscene C key K: wait stored|NOT stored; host 0x68
  expected: ...; skip prompt: ...`. The host's answer, the dropped or kept second 0x68, and a skip prompt not given for
  the 950 scene (once a scene; "given" is the existing walker line).
- Host: each ask with its verdict, each 0x66, the guest's phases. R5: "left alone: its started bit (0x2) was seen
  earlier" once a scene where build 27 would have closed it.

## Switches

241 `rest_story_scene_ask` and 242 `start_stall_after_start`, both on. Off = build 27. 241 needs boss_intro's 2002 hook
(`intro_by_walker` on at start); the skip control also needs `intro_by_walker`.

## Unknown

- Whether a host 0x68 sent from flag_sync's tick (not from inside the 2002 handler) reaches the guest as the far-hold's
  does; whether the early 0x66 frees this follower's end (research 3 is static).
- What exactly held the guest "in the grace" while 950 waited, and what it sees after a refusal.
- Two 0x68 for 950 read in the same frame (the host's own and ours) are both read while the wait is stored; the second
  would queue. Not guarded.
- With two or more guests the host refuses (build 27 behaviour for them).
- R5: a second scene chained without bit 0 going off would inherit the first one's started mark.
