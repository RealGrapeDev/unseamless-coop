//! Boss-story flags this character's own world missed in builds 23-28
//! (docs/plans/2026-12-28/16-the-missed-boss-story-flags-are-set.md, PORT item 201, live switch `story_flag_repair`). The rule and
//! the table are `unseamless_core::story_repair`.
//!
//! Once per load, in this character's own world and outside any session, [`settled_in_world`] after it (the co-op writes an
//! earlier run lost are back since the load, `home_pending`): a story flag that is off while its boss's defeat flag is on is
//! set with the quiet setter (`home_pending`'s own write: nothing queued to send, nothing reported). Nothing is ever turned
//! off. A session that starts first puts it off until it is over or the next load. The game's own saves keep it; until then
//! the next load does the same again.

use unseamless_core::story_repair::{self, PAIRS, Verdict};

use super::*;

/// The load handled last.
static DONE: AtomicU32 = AtomicU32::new(0);
/// The story flags whose line was written in this run.
static NAMED: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

/// Whether this flag has not had its line yet.
fn first_line(story: u32) -> bool {
    NAMED.lock().is_ok_and(|mut n| n.get_or_insert_with(HashSet::new).insert(story))
}

/// Per frame (flag_sync's tick).
pub(super) fn tick(lobby: Option<LobbyState>) {
    let load = crate::world_load::seq();
    if DONE.load(Ordering::Relaxed) == load
        || lobby != Some(LobbyState::None)
        || world_type() != 0
        || !settled_in_world()
        || !crate::solo_rules::live_story_flag_repair()
    {
        return;
    }
    DONE.store(load, Ordering::Relaxed);
    if !story_repair::past_the_start(flag_value(story_repair::REACHED_LIMGRAVE), home_pending::play_now()) {
        return;
    }
    for pair in &PAIRS {
        let (defeat, story) = (pair.defeat, pair.story);
        match story_repair::judge(pair, flag_value, crate::items_both::taken_record) {
            Verdict::Nothing => {}
            Verdict::Set { owed } => {
                set_flag_quiet(story, true);
                let took = flag_value(story) == Some(true);
                if first_line(story) {
                    let result = if took { "set" } else { "NOT taken" };
                    let gift = if owed { "; its reward was never taken, the game gives it now" } else { "" };
                    log::info!("flag_sync: repair: boss {defeat} is down, story flag {story} was off - {result}{gift}");
                }
            }
            Verdict::Leave(why) => {
                if first_line(story) {
                    log::info!("flag_sync: repair: boss {defeat} is down, story flag {story} is off - left off: {}", why.text());
                }
            }
        }
    }
}
