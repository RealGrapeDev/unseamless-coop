//! PlayStation button pictures in the game's own prompts: the pure part (docs/plans/2026-12-04/
//! 06-playstation-button-icons.md). The game names a prompt's button picture `KG_<button>`; its PC layout also
//! lists a `KG_PS4_<button>` and a `KG_PS5_<button>` set. Everything here is names, indexes and decisions; the
//! cdylib (`pad_glyphs.rs` there) does the hooks and asks the live layout whether a name exists.

/// Which button pictures a pad's prompts show.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PadStyle {
    #[default]
    Xbox = 0,
    DualShock4 = 1,
    DualSense = 2,
}

/// The entries of the game's "Device for On-Screen Prompts" row once ours are added.
pub const MENU_COUNT: i32 = 4;

/// The pad buttons, in the order of the game's ids 2001..2021 (public PC name table): `KG_` + each is a picture.
pub const PAD_SUFFIXES: [&str; 21] = [
    "R_R", "R_D", "R_U", "R_L", "L_U", "L_D", "L_L", "L_R", "L_UD", "L_LR", "L_UDLR", "L1", "R1", "L2", "R2", "L3", "R3",
    "LS", "RS", "Back", "Start",
];

/// The index of Back in [`PAD_SUFFIXES`]: the PlayStation sets have the touchpad there.
const BACK: usize = 19;

/// The text of the one bad-config message for the player.
pub const BAD_CONFIG_MESSAGE: &str = "pad_glyphs in unseamless_coop.toml is not a known pad style.";

/// The longest text proven on the game's message line (a session log); every message here stays within it.
pub const MESSAGE_MAX: usize = 60;

impl PadStyle {
    /// Anything but 1 or 2 is Xbox.
    pub fn from_u8(v: u8) -> PadStyle {
        match v {
            1 => PadStyle::DualShock4,
            2 => PadStyle::DualSense,
            _ => PadStyle::Xbox,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    /// The word in the config file, the sidecar file and the logs.
    pub fn key(self) -> &'static str {
        match self {
            PadStyle::Xbox => "xbox",
            PadStyle::DualShock4 => "dualshock4",
            PadStyle::DualSense => "dualsense",
        }
    }

    /// The name in log and message text.
    pub fn label(self) -> &'static str {
        match self {
            PadStyle::Xbox => "Game Pad",
            PadStyle::DualShock4 => "DualShock 4",
            PadStyle::DualSense => "DualSense",
        }
    }

    /// A style from text a person wrote: case, spaces, `-` and `_` do not matter. `None` for unknown text.
    pub fn parse(text: &str) -> Option<PadStyle> {
        let word: String =
            text.trim().chars().filter(|c| !matches!(c, ' ' | '-' | '_')).map(|c| c.to_ascii_lowercase()).collect();
        match word.as_str() {
            "" | "xbox" | "gamepad" | "xinput" => Some(PadStyle::Xbox),
            "dualshock4" | "dualshock" | "ds4" | "ps4" => Some(PadStyle::DualShock4),
            "dualsense" | "ds5" | "ps5" => Some(PadStyle::DualSense),
            _ => None,
        }
    }

    /// The row entry that stands for this style (1 is the game's "Keyboard and Mouse").
    pub fn menu_index(self) -> i32 {
        match self {
            PadStyle::Xbox => 0,
            PadStyle::DualShock4 => 2,
            PadStyle::DualSense => 3,
        }
    }

    /// The style a row entry stands for; `None` for Keyboard and Mouse (1) and anything out of range.
    pub fn from_menu_index(index: i32) -> Option<PadStyle> {
        match index {
            0 => Some(PadStyle::Xbox),
            2 => Some(PadStyle::DualShock4),
            3 => Some(PadStyle::DualSense),
            _ => None,
        }
    }
}

/// The text of a row entry (log text only).
pub fn menu_label(index: i32) -> &'static str {
    match index {
        0 => "Game Pad",
        1 => "Keyboard and Mouse",
        2 => "DualShock 4",
        3 => "DualSense",
        _ => "?",
    }
}

/// Which pad button a standard picture name is: `Some(i)` exactly when it is `KG_` + [`PAD_SUFFIXES`]`[i]`.
/// Keyboard, mouse, texture and already swapped names give `None`.
pub fn pad_index(name: &str) -> Option<usize> {
    let suffix = name.strip_prefix("KG_")?;
    PAD_SUFFIXES.iter().position(|s| *s == suffix)
}

/// The standard picture name of pad button `i` (`i` below 21).
pub fn generic_name(i: usize) -> String {
    format!("KG_{}", PAD_SUFFIXES[i])
}

/// The style's picture name of pad button `i` (`i` below 21); `None` for the Xbox style, which is the standard name.
pub fn ps_name(style: PadStyle, i: usize) -> Option<String> {
    let set = match style {
        PadStyle::Xbox => return None,
        PadStyle::DualShock4 => "KG_PS4_",
        PadStyle::DualSense => "KG_PS5_",
    };
    let suffix = if i == BACK { "TP" } else { PAD_SUFFIXES[i] };
    Some(format!("{set}{suffix}"))
}

/// What the row's "which entry has this value" question answers when the mod decides it: the game's value 0 (a
/// pad) is the entry of the current style. Value 1 is left to the game's own loop, which finds it at index 1.
pub fn find_answer(value: u8, style: PadStyle) -> Option<i32> {
    (value == 0).then(|| style.menu_index())
}

/// What a pick of row entry `index` means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pick {
    /// The new style, when the pick changes it.
    pub style: Option<PadStyle>,
    /// What the game writes to its own setting for this entry: 1 for Keyboard and Mouse, else 0.
    pub game_value: u8,
    /// Whether that differs from the setting's value before the pick (the game runs its on-change only then).
    pub game_changes: bool,
}

/// `before` is the game's setting before the pick, `current` the style before it.
pub fn pick(index: i32, before: u8, current: PadStyle) -> Pick {
    let game_value = u8::from(index == 1);
    Pick {
        style: PadStyle::from_menu_index(index).filter(|s| *s != current),
        game_value,
        game_changes: before != game_value,
    }
}

/// Where the style in use came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The pick made in the game's options row (the sidecar file).
    Menu,
    /// `[input] pad_glyphs` in the config file.
    Config,
}

/// The style in use. The sidecar (the last pick in the game's row) counts only while the row entries are active
/// and it holds a style; otherwise the config key decides. The bool: the config text was the source and unknown.
pub fn resolve(menu_active: bool, sidecar: Option<&str>, config_text: &str) -> (PadStyle, Source, bool) {
    if menu_active && let Some(style) = sidecar.and_then(PadStyle::parse) {
        return (style, Source::Menu, false);
    }
    let parsed = PadStyle::parse(config_text);
    (parsed.unwrap_or_default(), Source::Config, parsed.is_none())
}

/// The log line of a count of the layout's names (bit `i` of each mask: name `i` was found).
pub fn census_line(style: PadStyle, standard: u32, styled: u32) -> String {
    let all = (1u32 << PAD_SUFFIXES.len()) - 1;
    let (standard, styled) = (standard & all, styled & all);
    let key = style.key();
    let mut line = format!(
        "layout check ({key}): standard {} of 21, {key} {} of 21",
        standard.count_ones(),
        styled.count_ones()
    );
    let names = |mask: u32, name: &dyn Fn(usize) -> String| -> Vec<String> {
        (0..PAD_SUFFIXES.len()).filter(|i| mask & (1 << i) != 0).map(name).collect()
    };
    let missing = names(standard & !styled, &|i| ps_name(style, i).unwrap_or_else(|| generic_name(i)));
    if !missing.is_empty() && style != PadStyle::Xbox {
        line.push_str(&format!("; missing: {}", missing.join(", ")));
    }
    let absent = names(all & !standard, &generic_name);
    if !absent.is_empty() {
        line.push_str(&format!("; not in the layout: {}", absent.join(", ")));
    }
    line
}

/// The message for the player when the layout lacks the style's pictures: `all` = none of them is there.
pub fn missing_message(style: PadStyle, all: bool) -> String {
    let label = style.label();
    if all {
        format!("{label} button pictures not found. Standard ones shown.")
    } else {
        format!("Some {label} button pictures not found.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: [PadStyle; 2] = [PadStyle::DualShock4, PadStyle::DualSense];

    #[test]
    fn every_pad_name_maps_to_both_playstation_sets() {
        let ps4 = [
            "KG_PS4_R_R", "KG_PS4_R_D", "KG_PS4_R_U", "KG_PS4_R_L", "KG_PS4_L_U", "KG_PS4_L_D", "KG_PS4_L_L", "KG_PS4_L_R",
            "KG_PS4_L_UD", "KG_PS4_L_LR", "KG_PS4_L_UDLR", "KG_PS4_L1", "KG_PS4_R1", "KG_PS4_L2", "KG_PS4_R2", "KG_PS4_L3",
            "KG_PS4_R3", "KG_PS4_LS", "KG_PS4_RS", "KG_PS4_TP", "KG_PS4_Start",
        ];
        assert_eq!(PAD_SUFFIXES.len(), 21);
        for (i, want) in ps4.iter().enumerate() {
            let standard = generic_name(i);
            assert_eq!(standard, format!("KG_{}", PAD_SUFFIXES[i]));
            assert_eq!(pad_index(&standard), Some(i), "{standard}");
            assert_eq!(ps_name(PadStyle::DualShock4, i).as_deref(), Some(*want));
            assert_eq!(ps_name(PadStyle::DualSense, i), Some(want.replace("PS4", "PS5")));
        }
    }

    #[test]
    fn back_becomes_the_touchpad_and_nothing_else_changes_its_suffix() {
        assert_eq!(PAD_SUFFIXES[19], "Back");
        for style in PS {
            let set = if style == PadStyle::DualShock4 { "KG_PS4_" } else { "KG_PS5_" };
            for (i, suffix) in PAD_SUFFIXES.iter().enumerate() {
                let want = if *suffix == "Back" { format!("{set}TP") } else { format!("{set}{suffix}") };
                assert_eq!(ps_name(style, i), Some(want));
            }
        }
    }

    #[test]
    fn keyboard_mouse_and_already_swapped_names_are_left_alone() {
        for name in ["KG_Key_A", "KG_Mouse_L", "KG_TEX_x", "KG_PS5_R_R", "KG_r_r", "KG_R_R ", "", "KG_", "R_R", "KG_PS4_TP"] {
            assert_eq!(pad_index(name), None, "{name:?}");
        }
        assert_eq!(pad_index("KG_R_R"), Some(0));
        assert_eq!(pad_index("KG_Start"), Some(20));
    }

    #[test]
    fn xbox_style_never_swaps() {
        for i in 0..PAD_SUFFIXES.len() {
            assert_eq!(ps_name(PadStyle::Xbox, i), None);
        }
    }

    #[test]
    fn style_text_is_read_leniently() {
        assert_eq!(PadStyle::parse("PS5"), Some(PadStyle::DualSense));
        assert_eq!(PadStyle::parse(" DualSense "), Some(PadStyle::DualSense));
        assert_eq!(PadStyle::parse("dual-shock 4"), Some(PadStyle::DualShock4));
        assert_eq!(PadStyle::parse("ds4"), Some(PadStyle::DualShock4));
        assert_eq!(PadStyle::parse("XBOX"), Some(PadStyle::Xbox));
        assert_eq!(PadStyle::parse(""), Some(PadStyle::Xbox));
        assert_eq!(PadStyle::parse("Game_Pad"), Some(PadStyle::Xbox));
        for bad in ["ps", "playstation", "5", "(list)", "true"] {
            assert_eq!(PadStyle::parse(bad), None, "{bad:?}");
        }
        for style in [PadStyle::Xbox, PadStyle::DualShock4, PadStyle::DualSense] {
            assert_eq!(PadStyle::parse(style.key()), Some(style));
            assert_eq!(PadStyle::parse(style.label()), Some(style));
            assert_eq!(PadStyle::from_u8(style.as_u8()), style);
        }
        assert_eq!(PadStyle::from_u8(3), PadStyle::Xbox);
        assert_eq!(PadStyle::from_u8(255), PadStyle::Xbox);
    }

    #[test]
    fn menu_index_and_style_round_trip() {
        for (style, index) in [(PadStyle::Xbox, 0), (PadStyle::DualShock4, 2), (PadStyle::DualSense, 3)] {
            assert_eq!(style.menu_index(), index);
            assert_eq!(PadStyle::from_menu_index(index), Some(style));
            assert!(index < MENU_COUNT);
        }
        for index in [1, 4, -1] {
            assert_eq!(PadStyle::from_menu_index(index), None, "{index}");
        }
    }

    #[test]
    fn find_answers_value_zero_with_the_style_and_leaves_value_one_to_the_game() {
        assert_eq!(find_answer(0, PadStyle::Xbox), Some(0));
        assert_eq!(find_answer(0, PadStyle::DualShock4), Some(2));
        assert_eq!(find_answer(0, PadStyle::DualSense), Some(3));
        for style in [PadStyle::Xbox, PadStyle::DualShock4, PadStyle::DualSense] {
            assert_eq!(find_answer(1, style), None);
            assert_eq!(find_answer(2, style), None);
        }
    }

    #[test]
    fn a_pick_between_pad_entries_changes_the_style_but_not_the_game_value() {
        // Game Pad -> DualSense: the game's value stays 0, so the game sees no change.
        assert_eq!(pick(3, 0, PadStyle::Xbox), Pick { style: Some(PadStyle::DualSense), game_value: 0, game_changes: false });
        assert_eq!(pick(2, 0, PadStyle::DualSense), Pick { style: Some(PadStyle::DualShock4), game_value: 0, game_changes: false });
        assert_eq!(pick(0, 0, PadStyle::DualShock4), Pick { style: Some(PadStyle::Xbox), game_value: 0, game_changes: false });
        // The entry that is already the style changes nothing.
        assert_eq!(pick(3, 0, PadStyle::DualSense), Pick { style: None, game_value: 0, game_changes: false });
    }

    #[test]
    fn a_pick_of_keyboard_and_mouse_keeps_the_style() {
        assert_eq!(pick(1, 0, PadStyle::DualSense), Pick { style: None, game_value: 1, game_changes: true });
        assert_eq!(pick(1, 1, PadStyle::DualShock4), Pick { style: None, game_value: 1, game_changes: false });
        // An index the row does not have is no style either, and reads as a pad value.
        assert_eq!(pick(7, 0, PadStyle::DualSense), Pick { style: None, game_value: 0, game_changes: false });
    }

    #[test]
    fn a_pick_from_keyboard_to_a_pad_entry_changes_both() {
        assert_eq!(pick(3, 1, PadStyle::Xbox), Pick { style: Some(PadStyle::DualSense), game_value: 0, game_changes: true });
        // Back to the style that was kept while the keyboard was shown: only the game's value changes.
        assert_eq!(pick(3, 1, PadStyle::DualSense), Pick { style: None, game_value: 0, game_changes: true });
    }

    #[test]
    fn the_sidecar_decides_only_while_the_menu_entries_are_active() {
        assert_eq!(resolve(true, Some("dualsense\n"), "xbox"), (PadStyle::DualSense, Source::Menu, false));
        assert_eq!(resolve(true, Some("xbox"), "ps5"), (PadStyle::Xbox, Source::Menu, false));
        // No pick yet: the config key is the start value.
        assert_eq!(resolve(true, None, "ds4"), (PadStyle::DualShock4, Source::Config, false));
    }

    #[test]
    fn a_stale_sidecar_is_ignored_when_the_menu_entries_are_off() {
        assert_eq!(resolve(false, Some("dualsense"), "xbox"), (PadStyle::Xbox, Source::Config, false));
        assert_eq!(resolve(false, Some("dualsense"), "dualshock4"), (PadStyle::DualShock4, Source::Config, false));
        assert_eq!(resolve(false, Some("dualsense"), "nonsense"), (PadStyle::Xbox, Source::Config, true));
    }

    #[test]
    fn an_unreadable_sidecar_falls_back_to_the_config_key() {
        assert_eq!(resolve(true, Some("ps5x"), "dualshock4"), (PadStyle::DualShock4, Source::Config, false));
        assert_eq!(resolve(true, Some("\u{0}\u{1}"), "what"), (PadStyle::Xbox, Source::Config, true));
        // A bad config text is not reported while the sidecar decides.
        assert_eq!(resolve(true, Some("ps4"), "what"), (PadStyle::DualShock4, Source::Menu, false));
    }

    #[test]
    fn the_census_line_names_what_is_missing() {
        let all = (1u32 << 21) - 1;
        assert_eq!(
            census_line(PadStyle::DualSense, all, all),
            "layout check (dualsense): standard 21 of 21, dualsense 21 of 21"
        );
        // The touchpad (19) and the whole d-pad (10) are not there in the style's set.
        assert_eq!(
            census_line(PadStyle::DualSense, all, all & !(1 << 19) & !(1 << 10)),
            "layout check (dualsense): standard 21 of 21, dualsense 19 of 21; missing: KG_PS5_L_UDLR, KG_PS5_TP"
        );
        // A standard name of ours that the layout does not have is named on its own, not as a missing picture.
        assert_eq!(
            census_line(PadStyle::DualShock4, all & !(1 << 10), all & !(1 << 10) & !1),
            "layout check (dualshock4): standard 20 of 21, dualshock4 19 of 21; missing: KG_PS4_R_R; not in the layout: \
             KG_L_UDLR"
        );
        assert_eq!(
            census_line(PadStyle::DualShock4, all, 0).matches("KG_PS4_").count(),
            21,
            "none of the set: every name is listed"
        );
    }

    #[test]
    fn menu_labels_name_the_four_rows() {
        assert_eq!(menu_label(0), "Game Pad");
        assert_eq!(menu_label(1), "Keyboard and Mouse");
        assert_eq!(menu_label(2), "DualShock 4");
        assert_eq!(menu_label(3), "DualSense");
        assert_eq!(menu_label(-1), "?");
        assert_eq!(menu_label(4), "?");
        for style in [PadStyle::Xbox, PadStyle::DualShock4, PadStyle::DualSense] {
            assert_eq!(menu_label(style.menu_index()), style.label());
        }
    }

    #[test]
    fn no_player_message_is_longer_than_sixty_characters() {
        assert_eq!(MESSAGE_MAX, 60);
        assert_eq!(missing_message(PadStyle::DualShock4, true), "DualShock 4 button pictures not found. Standard ones shown.");
        assert_eq!(missing_message(PadStyle::DualSense, false), "Some DualSense button pictures not found.");
        assert_eq!(BAD_CONFIG_MESSAGE, "pad_glyphs in unseamless_coop.toml is not a known pad style.");
        for style in PS {
            for all in [true, false] {
                let text = missing_message(style, all);
                assert!(text.chars().count() <= MESSAGE_MAX, "{text}");
                assert!(text.is_ascii());
            }
        }
        assert!(BAD_CONFIG_MESSAGE.chars().count() <= MESSAGE_MAX);
    }
}
