//! Fork (2026-12-04): PlayStation button pictures in the game's own prompts, chosen in the game's own "Device for
//! On-Screen Prompts" options row (docs/plans/2026-12-04/06-playstation-button-icons.md). No artwork and no game
//! file is shipped: the PC layout already lists a `KG_PS4_*` and a `KG_PS5_*` picture beside every pad picture.
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md; nothing here ran in a game yet):
//!
//! - **G1, the picture name.** A prompt's button becomes a picture NAME in one getter, `0x140D13DF0(text
//!   repository, id) -> wide string`, with one caller (the call at `0x1407641A3`). The pointer it returns is
//!   stored as it is and copied into an `<img src='img://NAME'>` tag; nothing keeps or frees it. The caller then
//!   asks the layout repository (`[0x143D895A0]`) for the picture's size through `0x140D675A0(repository, out:
//!   {i32; 4}, name)`, which leaves zeros for a name the layout does not have. The hook returns our own immortal
//!   `KG_PS4_*` / `KG_PS5_*` string for a pad name, and only after the same lookup, on the same thread, has just
//!   said the live layout has that picture. A missing picture is the game's own name: never a blank.
//! - **H1 / H2, the options row.** The row's controller (vtable `0x142B175E8`) holds a small list object at
//!   `+0x8C8` (vtable `0x142B16B88`: destructor, count, four "item at index" slots; two inline items of 0x48
//!   bytes at `+0x08` and `+0x50`, the count at `+0xA0`), a pointer to the game's setting byte at `+0x8B8` and an
//!   on-change object at `+0xE8`. The controller's constructor asks "which entry has this value" through
//!   `0x140963E90` (the call at `0x14094D182`) BEFORE the view is told how many entries there are. Inside that one
//!   call H1 swaps the list's vtable word for our table, whose count is 4 and whose item slots answer the game's two
//!   items and our two (both with the game's "pad" value 0). The find hook then answers value 0 with the entry of
//!   the current style. The selection callback `0x140962A20` (H2) sets the style from the picked index; the game
//!   itself only ever writes 0 or 1 to its saved setting. On destruction the game writes its own vtable back and
//!   frees only its two inline items (a direct call, `0x14094E551`), so nothing of ours is ever freed or written.
//! - **P0 / P1 / P2, the controller picture probe (log only).** The Key Bindings and Controller Settings dialogs
//!   (constructors `0x14093E8E0`, `0x1409692E0`) hide per-platform picture nodes by name on every opening through
//!   `0x140734640(node, false)`, which jumps on to `0x140D87970` only for a node that exists. Because that is a
//!   jump, the return address seen at `0x140D87970` is the dialog's own call site: twelve of them are known by
//!   the node name each passes. A node that arrives exists in the PC menu file; one that never does, does not.
//!
//! The style is remembered per PC in `pad-glyphs.txt` beside `live-switches.txt` (the mod's own folder). It counts
//! only while the row entries are active; otherwise `[input] pad_glyphs` in the config file decides.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back, hook_closure_retn};
use unseamless_core::pad_glyphs as core;
use unseamless_core::pad_glyphs::PadStyle;
use windows::Win32::System::LibraryLoader::GetModuleHandleA;
use windows::core::PCSTR;

// ---- G1: the glyph name getter ---------------------------------------------------------------------

const NAME_OFFSET: usize = 0x1_40d1_3df0 - 0x1_4000_0000;
const NAME_PROLOGUE: [u8; 23] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xDA, 0x44, 0x8B, 0xCA, 0x33, 0xD2, 0x41, 0xB8, 0xD1,
    0x00, 0x00, 0x00,
];
/// The getter's only caller.
const NAME_CALL_OFFSET: usize = 0x1_4076_41a3 - 0x1_4000_0000;
const NAME_CALL_PROLOGUE: [u8; 5] = [0xE8, 0x48, 0xFC, 0x5A, 0x00];
/// Where the returned pointer is stored as it is (nothing keeps or frees it).
const NAME_STORE_OFFSET: usize = 0x1_4067_6bc6 - 0x1_4000_0000;
const NAME_STORE_PROLOGUE: [u8; 3] = [0x48, 0x89, 0x11];
/// The layout repository's size lookup: `(repository, out: *mut [i32; 4], name: *const u16)`.
const SIZE_OFFSET: usize = 0x1_40d6_75a0 - 0x1_4000_0000;
const SIZE_PROLOGUE: [u8; 18] =
    [0x40, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
/// The game loading the repository pointer for its own size lookup (this pins LAYOUT_REPO_OFFSET).
const SIZE_USE_OFFSET: usize = 0x1_4075_2827 - 0x1_4000_0000;
const SIZE_USE_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x0D, 0x72, 0x6D, 0x63, 0x03];
/// The UTF-16 text "KG_" in the image.
const KG_TEXT_OFFSET: usize = 0x1_42a9_a468 - 0x1_4000_0000;
const KG_TEXT_PROLOGUE: [u8; 8] = [0x4B, 0x00, 0x47, 0x00, 0x5F, 0x00, 0x00, 0x00];
/// The layout repository pointer (data).
const LAYOUT_REPO_OFFSET: usize = 0x1_43d8_95a0 - 0x1_4000_0000;

/// The longest picture name read from the game (UTF-16 units, without the NUL).
const NAME_MAX: usize = 23;
const PAD_NAMES: usize = core::PAD_SUFFIXES.len();

// ---- H1 / H2: the options row ----------------------------------------------------------------------

/// "Which entry has this value": `(controller, *value) -> index`.
const ROW_FIND_OFFSET: usize = 0x1_4096_3e90 - 0x1_4000_0000;
const ROW_FIND_PROLOGUE: [u8; 27] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x20,
    0x48, 0x8D, 0xB9, 0xC8, 0x08, 0x00, 0x00,
];
/// The selection callback: `(callback object, _, *index)`.
const SELECT_OFFSET: usize = 0x1_4096_2a20 - 0x1_4000_0000;
const SELECT_PROLOGUE: [u8; 29] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x41, 0x8B, 0x10, 0x48, 0x8B, 0xD9, 0x48, 0x8B, 0x49, 0x08, 0x48, 0x81, 0xC1, 0xC8,
    0x08, 0x00, 0x00, 0x48, 0x8B, 0x01, 0xFF, 0x50, 0x28,
];
/// In it: the item's value (item+8) is written to the setting (pointer at controller+0x8B8) only when different.
const SELECT_WRITE_OFFSET: usize = 0x1_4096_2a3d - 0x1_4000_0000;
const SELECT_WRITE_PROLOGUE: [u8; 21] = [
    0x0F, 0xB6, 0x48, 0x08, 0x48, 0x8B, 0x43, 0x08, 0x48, 0x8B, 0x90, 0xB8, 0x08, 0x00, 0x00, 0x38, 0x0A, 0x74, 0x28, 0x88,
    0x0A,
];
/// In it: the on-change object (controller+0xE8) is called through its slot +0x10 after a change.
const SELECT_CHANGED_OFFSET: usize = 0x1_4096_2a60 - 0x1_4000_0000;
const SELECT_CHANGED_PROLOGUE: [u8; 24] = [
    0x48, 0x8B, 0x89, 0xE8, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC9, 0x74, 0x12, 0x48, 0x8B, 0x01, 0x48, 0x83, 0xC4, 0x20, 0x5B,
    0x48, 0xFF, 0x60, 0x10,
];
/// The row's on-change function: `(on-change object)`.
const ONCHANGE_OFFSET: usize = 0x1_4096_2f40 - 0x1_4000_0000;
const ONCHANGE_PROLOGUE: [u8; 27] = [
    0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x8B, 0x49, 0x08,
    0x48, 0x81, 0xC1, 0x20, 0x01, 0x00, 0x00,
];
/// The per-frame update comparing the shown item's value with the setting byte.
const UPDATE_USE_OFFSET: usize = 0x1_4095_932a - 0x1_4000_0000;
const UPDATE_USE_PROLOGUE: [u8; 29] = [
    0x48, 0x8D, 0x8B, 0xC8, 0x08, 0x00, 0x00, 0x8B, 0xD0, 0x4C, 0x8B, 0x09, 0x41, 0xFF, 0x51, 0x28, 0x48, 0x8B, 0x8B, 0xB8,
    0x08, 0x00, 0x00, 0x0F, 0xB6, 0x11, 0x38, 0x50, 0x08,
];
/// The list's count: the dword at +0xA0.
const LIST_COUNT_OFFSET: usize = 0x1_4096_7390 - 0x1_4000_0000;
const LIST_COUNT_PROLOGUE: [u8; 7] = [0x8B, 0x81, 0xA0, 0x00, 0x00, 0x00, 0xC3];
/// The list's "item at index": inline items of 0x48 bytes from +0x08.
const ITEM_AT_OFFSET: usize = 0x1_4095_3cb0 - 0x1_4000_0000;
const ITEM_AT_PROLOGUE: [u8; 28] = [
    0x4C, 0x8D, 0x41, 0x08, 0x48, 0x63, 0xC2, 0x48, 0x8D, 0x0C, 0xC0, 0x49, 0x8B, 0xC0, 0x48, 0xF7, 0xD8, 0x83, 0xE0, 0x07,
    0x49, 0x03, 0xC0, 0x48, 0x8D, 0x04, 0xC8, 0xC3,
];
/// An item's draw using a non-null text pointer at item+0x10 directly.
const ITEM_TEXT_OFFSET: usize = 0x1_4095_9175 - 0x1_4000_0000;
const ITEM_TEXT_PROLOGUE: [u8; 13] = [0x48, 0x8B, 0x53, 0x10, 0x48, 0x85, 0xD2, 0x75, 0x0E, 0x48, 0x8D, 0x53, 0x20];
/// The controller's constructor calling find ...
const CTOR_FIND_OFFSET: usize = 0x1_4094_d182 - 0x1_4000_0000;
const CTOR_FIND_PROLOGUE: [u8; 5] = [0xE8, 0x09, 0x6D, 0x01, 0x00];
/// ... before the view first sees the list.
const CTOR_VIEW_OFFSET: usize = 0x1_4094_d1af - 0x1_4000_0000;
const CTOR_VIEW_PROLOGUE: [u8; 5] = [0xE8, 0x0C, 0xE5, 0xFF, 0xFF];
/// The controller's destructor destroying the list by a direct call ...
const DTOR_LIST_OFFSET: usize = 0x1_4094_e551 - 0x1_4000_0000;
const DTOR_LIST_PROLOGUE: [u8; 5] = [0xE8, 0xFA, 0xFA, 0xFF, 0xFF];
/// ... which frees the inline items by the stored count.
const DTOR_COUNT_OFFSET: usize = 0x1_4094_e087 - 0x1_4000_0000;
const DTOR_COUNT_PROLOGUE: [u8; 7] = [0x49, 0x8B, 0x80, 0x98, 0x00, 0x00, 0x00];
/// The options page passing `false` to the row adder: the constructor path that calls find.
const ROW_FLAG_OFFSET: usize = 0x1_4095_e3a9 - 0x1_4000_0000;
const ROW_FLAG_PROLOGUE: [u8; 5] = [0xC6, 0x44, 0x24, 0x38, 0x00];
/// The controller's vtable; its slots +0x10 and +0x18 are the per-frame update and "restore default".
const CTRL_VTABLE_OFFSET: usize = 0x1_42b1_75e8 - 0x1_4000_0000;
const CTRL_SLOT_RVAS: [usize; 2] = [0x95_9300, 0x95_9000];
/// The list's vtable: destructor, count, four "item at index" slots.
const LIST_VTABLE_OFFSET: usize = 0x1_42b1_6b88 - 0x1_4000_0000;
const LIST_SLOT_RVAS: [usize; 6] = [0x95_36C0, 0x96_7390, 0x94_ED60, 0x94_ED80, 0x95_3CD0, 0x95_3CB0];
/// The list class's type record, which the game keeps in the word before the vtable (data).
const LIST_LOCATOR_OFFSET: usize = 0x1_4332_1c28 - 0x1_4000_0000;
/// An item's vtable (three slots; the second is its draw).
const ITEM_VTABLE_OFFSET: usize = 0x1_42b1_6b30 - 0x1_4000_0000;
const ITEM_SLOT_RVAS: [usize; 3] = [0x95_35F0, 0x95_9140, 0x24_5CE0];
/// The selection callback object's table: slot +0x10 is SELECT_OFFSET.
const SELECT_IMPL_TABLE_OFFSET: usize = 0x1_42b1_8498 - 0x1_4000_0000;
/// The on-change object's table: slot +0x10 is ONCHANGE_OFFSET.
const ONCHANGE_IMPL_TABLE_OFFSET: usize = 0x1_42b1_7628 - 0x1_4000_0000;

/// The call slot of a callback object's table.
const CALL_SLOT: usize = 0x10;
/// Controller fields: the on-change object, the pointer to the game's setting byte, the embedded list.
const CTRL_ONCHANGE_AT: usize = 0xE8;
const CTRL_SETTING_AT: usize = 0x8B8;
const CTRL_LIST_AT: usize = 0x8C8;
/// List fields: its two inline items and the item count.
const LIST_ITEM0_AT: usize = 0x08;
const LIST_ITEM1_AT: usize = 0x50;
const LIST_ITEMS_AT: usize = 0xA0;
/// Item fields: the value byte and the text pointer; an item is 0x48 bytes (nine words).
const ITEM_VALUE_AT: usize = 0x08;
const ITEM_WORDS: usize = 9;
/// Item words: the vtable, the value, the text pointer, the owned string's capacity (7 = empty, never freed).
const ITEM_WORD_VTABLE: usize = 0;
const ITEM_WORD_VALUE: usize = 1;
const ITEM_WORD_TEXT: usize = 2;
const ITEM_WORD_CAPACITY: usize = 7;
const EMPTY_CAPACITY: u64 = 7;

// ---- P0 / P1 / P2: the controller picture probe ------------------------------------------------------

/// Where a node that exists is shown or hidden (reached only by the jump at the end of NODE_SHOW).
const NODE_SHOW_INNER_OFFSET: usize = 0x1_40d8_7970 - 0x1_4000_0000;
const NODE_SHOW_INNER_PROLOGUE: [u8; 16] =
    [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x7C, 0x24, 0x18, 0x55, 0x48, 0x8D, 0x6C, 0x24, 0xF0];
/// `(node, show)`: asks the node for its value.
const NODE_SHOW_OFFSET: usize = 0x1_4073_4640 - 0x1_4000_0000;
const NODE_SHOW_PROLOGUE: [u8; 15] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x01, 0x0F, 0xB6, 0xDA, 0xFF, 0x50, 0x08];
/// Its type test (`[value+0x20] & 0x8F` at least 2), then the jump to NODE_SHOW_INNER.
const NODE_SHOW_TAIL_OFFSET: usize = 0x1_4073_464f - 0x1_4000_0000;
const NODE_SHOW_TAIL_PROLOGUE: [u8; 30] = [
    0x8B, 0x48, 0x20, 0x81, 0xE1, 0x8F, 0x00, 0x00, 0x00, 0x83, 0xF9, 0x02, 0x72, 0x10, 0x0F, 0xB6, 0xD3, 0x48, 0x8B, 0xC8,
    0x48, 0x83, 0xC4, 0x20, 0x5B, 0xE9, 0x03, 0x33, 0x65, 0x00,
];
/// The Key Bindings dialog's constructor (its third argument is the mode: 0 pad, 1 keyboard).
const KEY_DIALOG_OFFSET: usize = 0x1_4093_e8e0 - 0x1_4000_0000;
const KEY_DIALOG_PROLOGUE: [u8; 19] = [
    0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xAC, 0x24, 0x40, 0xFE, 0xFF, 0xFF,
];
/// The Controller Settings dialog's constructor.
const PAD_DIALOG_OFFSET: usize = 0x1_4096_92e0 - 0x1_4000_0000;
const PAD_DIALOG_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x48, 0x08, 0x57, 0x48, 0x81, 0xEC, 0xB0, 0x00, 0x00, 0x00];

/// The dialogs' own hide calls, in rising order: 0..7 in the Key Bindings dialog, 8..11 in Controller Settings.
/// (No comma after the last entry: scripts/port/check-source.cjs reads every entry between the brackets.)
const PROBE_CALL_RVAS: [usize; 12] = [
    0x93_EBA3, 0x93_EBE8, 0x93_EDFA, 0x93_EE3F, 0x93_EE84, 0x93_EF61, 0x93_EFA6, 0x93_EFEB, 0x96_9361, 0x96_938B, 0x96_93B5,
    0x96_93DF
];
/// The node name each of those calls was just looked up by (checked against the image at install).
const PROBE_NAMES: [&str; 12] = [
    "SelectKey",
    "Help",
    "SelectKey/Win64",
    "SelectKey/PS4",
    "SelectKey/PS5",
    "Help/Win64",
    "Help/PS4",
    "Help/PS5",
    "PS4",
    "PS5",
    "XboxOne",
    "Scarlette",
];
const KEY_SITES: usize = 8;
/// Controller Settings, after its fourth hide call: the dialog looks up a fifth node, its PC picture `Win64` (the
/// `lea r8` here), and hands it to its own set-up function instead of the hide call (static, 2026-12-05; spec
/// docs/plans/2026-12-05/05-session-side-fixes.md item 5). So a "no" of the four sites means the PC layout has no
/// display node of that name. Both are only checked in the image at install, for the probe line's text; neither is
/// hooked or called.
const PC_PICTURE_LEA_OFFSET: usize = 0x1_4096_93ef - 0x1_4000_0000;
const PC_PICTURE_SETUP_OFFSET: usize = 0x1_4094_76d0 - 0x1_4000_0000;
const PC_PICTURE_NAME: &str = "Win64";
/// From that `lea` to the call of the set-up function (the lookup's own call lies between, at +0xF).
const PC_PICTURE_CALL_AFTER: usize = 0x1F;
const KEY_BITS: u32 = 0x0FF;
const PAD_BITS: u32 = 0xF00;
/// A call instruction's length: a site plus this is its return address.
const CALL_LEN: usize = 5;
/// How far before each call its node name is loaded (`lea r8, [rip + name]`): Key Bindings, Controller Settings.
const NAME_LEA_BACK: [usize; 2] = [0x19, 0x1A];
/// The node value's type field, its mask, and the type of a display object.
const NODE_TYPE_AT: usize = 0x20;
const NODE_TYPE_MASK: u32 = 0x8F;
const NODE_TYPE_OBJECT: u32 = 10;

// ---- state -------------------------------------------------------------------------------------------

/// The style in use ([`PadStyle`] as u8).
static STYLE: AtomicU8 = AtomicU8::new(0);
/// The glyph hook is in place.
static GLYPHS_ARMED: AtomicBool = AtomicBool::new(false);
/// Both row hooks are in place.
static MENU_ARMED: AtomicBool = AtomicBool::new(false);
static PROBE_ARMED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// `config.input.pad_glyphs` as written.
static CONFIG_TEXT: OnceLock<String> = OnceLock::new();
/// The style changed in the menu: write the sidecar.
static DIRTY: AtomicBool = AtomicBool::new(false);
/// Whether the row entries were active at the last look: 0 unknown, 1 no, 2 yes.
static MENU_WAS_ACTIVE: AtomicU8 = AtomicU8::new(0);
static TICKS: AtomicU32 = AtomicU32::new(0);

/// The census: which names the live layout has. The repository pointer the masks belong to (0 = no census).
static CENSUS_REPO: AtomicUsize = AtomicUsize::new(0);
/// The style the masks belong to.
static CENSUS_STYLE: AtomicU8 = AtomicU8::new(0);
/// Bit i: standard name i is in the layout.
static CENSUS_STD: AtomicU32 = AtomicU32::new(0);
/// Bit i: the style's name i is in the layout.
static CENSUS_PS: AtomicU32 = AtomicU32::new(0);
/// `layout check` lines written (at most CENSUS_LINES_MAX; the census itself still runs afterwards).
static CENSUS_LINES: AtomicU32 = AtomicU32::new(0);
const CENSUS_LINES_MAX: u32 = 8;
/// [DualShock 4, DualSense]; bit i: the first-use line of name i was written.
static FIRST_USE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// Hashes of other `KG_` names already noted (0 = free slot).
static OTHERS: [AtomicU64; 48] = [const { AtomicU64::new(0) }; 48];

/// Messages for the player: index 0 the bad config text, 1 DualShock 4, 2 DualSense.
/// 0 nothing, 1 pending, 2 pending ("all missing"), 3 done for this run.
static MSG: [AtomicU8; 3] = [const { AtomicU8::new(0) }; 3];
static MSG_TRIES: [AtomicU8; 3] = [const { AtomicU8::new(0) }; 3];
const MSG_PENDING: u8 = 1;
const MSG_PENDING_ALL: u8 = 2;
const MSG_DONE: u8 = 3;
const MSG_TRIES_MAX: u8 = 10;

/// `menu: find value` lines written (at most FIND_LINES_MAX).
static FIND_LINES: AtomicU32 = AtomicU32::new(0);
const FIND_LINES_MAX: u32 = 40;
/// "not as charted" was written.
static ROW_ODD_LOGGED: AtomicBool = AtomicBool::new(false);
static ONCHANGE_ODD_LOGGED: AtomicBool = AtomicBool::new(false);

/// The probe. Bit i: the hide call of site i reached a real node.
static SEEN: AtomicU32 = AtomicU32::new(0);
/// Bit i: that node was a display object.
static OBJECT: AtomicU32 = AtomicU32::new(0);
/// Constructor entries so far.
static KEY_BUILT: AtomicU32 = AtomicU32::new(0);
static PAD_BUILT: AtomicU32 = AtomicU32::new(0);
/// The last Key Bindings dialog's mode byte.
static KEY_MODE: AtomicU8 = AtomicU8::new(0);
/// Tick only: the count seen on the pass before, the count reported, the lines written (at most PROBE_LINES_MAX).
static KEY_SEEN: AtomicU32 = AtomicU32::new(0);
static KEY_REPORTED: AtomicU32 = AtomicU32::new(0);
static KEY_LINES: AtomicU32 = AtomicU32::new(0);
static PAD_SEEN: AtomicU32 = AtomicU32::new(0);
static PAD_REPORTED: AtomicU32 = AtomicU32::new(0);
static PAD_LINES: AtomicU32 = AtomicU32::new(0);
const PROBE_LINES_MAX: u32 = 6;
/// The Controller Settings dialog's PC picture is set up as charted ([`pc_picture_ok`], checked at install).
static PC_PICTURE_KNOWN: AtomicBool = AtomicBool::new(false);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass words of the mapped image or fields of live game objects.
    unsafe { (addr as *const T).read_unaligned() }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The pad style in use.
pub fn style() -> PadStyle {
    PadStyle::from_u8(STYLE.load(Ordering::Relaxed))
}

/// Whether new options rows get our two entries (and the sidecar counts).
fn menu_active() -> bool {
    GLYPHS_ARMED.load(Ordering::Relaxed)
        && MENU_ARMED.load(Ordering::Relaxed)
        && crate::solo_rules::live_pad_glyphs()
        && crate::solo_rules::live_pad_menu_entries()
}

fn forget_census() {
    CENSUS_REPO.store(0, Ordering::Relaxed);
}

/// The file that remembers the pick: beside `live-switches.txt`, in the mod's own folder (never the game folder).
fn sidecar() -> Option<PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pad-glyphs.txt"))
}

/// A sidecar file longer than this is not a style.
const SIDECAR_MAX: usize = 64;

/// The start of a sidecar file: at most one byte more than a style file may have, so a longer file still reads
/// as "not a style" without its whole content being loaded (a wrong, huge file on that name would stall the game's
/// start, and the game thread whenever the row entries switch). `None`: the file cannot be read.
fn sidecar_bytes(file: impl std::io::Read) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::with_capacity(SIDECAR_MAX + 1);
    file.take(SIDECAR_MAX as u64 + 1).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// What a sidecar file's bytes say: the text when it names a style, else what to show of it in the log (at most
/// 32 characters, anything that is not printable ASCII as `?`). An empty file names nothing: a write that failed
/// half way must not read as a pick of the standard pictures.
fn sidecar_text(bytes: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(bytes).ok().filter(|_| bytes.len() <= SIDECAR_MAX).map(str::trim);
    match text {
        Some(text) if !text.is_empty() && PadStyle::parse(text).is_some() => Ok(text.to_string()),
        _ => Err(bytes.trim_ascii().iter().take(32).map(|b| if (0x20..0x7F).contains(b) { *b as char } else { '?' }).collect()),
    }
}

/// Decide the style again: at start, and whenever the row entries become active or inactive.
fn resolve_now(why: &str) {
    let active = menu_active();
    let mut exists = false;
    let mut text = None;
    if let Some(bytes) = sidecar().and_then(|path| std::fs::File::open(path).ok()).and_then(sidecar_bytes) {
        exists = true;
        match sidecar_text(&bytes) {
            Ok(t) => text = Some(t),
            Err(shown) => log::info!("pad_glyphs: pad-glyphs.txt holds \"{shown}\", not a style; ignored"),
        }
    }
    let config_text = CONFIG_TEXT.get().map(String::as_str).unwrap_or("");
    let (style, source, unknown) = core::resolve(active, text.as_deref(), config_text);
    STYLE.store(style.as_u8(), Ordering::Relaxed);
    forget_census();
    let from = match source {
        core::Source::Menu => "the game menu",
        core::Source::Config => "the config file",
    };
    log::info!("pad_glyphs: style {} (from {from}; {why})", style.key());
    if !active && exists {
        log::info!("pad_glyphs: pad-glyphs.txt ignored (the menu entries are off); the config file decides");
    }
    if source == core::Source::Config && unknown && GLYPHS_ARMED.load(Ordering::Relaxed) {
        let _ = MSG[0].compare_exchange(0, MSG_PENDING, Ordering::Relaxed, Ordering::Relaxed);
    }
}

// ---- G1 ----------------------------------------------------------------------------------------------

/// Our picture names as NUL-terminated UTF-16, built once before the hook is placed and never freed (the game
/// copies the text out of the pointer the getter returns).
struct Names {
    standard: Vec<Vec<u16>>,
    /// [DualShock 4, DualSense].
    styled: [Vec<Vec<u16>>; 2],
}

static NAMES: OnceLock<Names> = OnceLock::new();

fn build_names() -> Names {
    let set = |style: PadStyle| -> Vec<Vec<u16>> {
        (0..PAD_NAMES).map(|i| wide(&core::ps_name(style, i).unwrap_or_else(|| core::generic_name(i)))).collect()
    };
    Names {
        standard: (0..PAD_NAMES).map(|i| wide(&core::generic_name(i))).collect(),
        styled: [set(PadStyle::DualShock4), set(PadStyle::DualSense)],
    }
}

/// The index of a PlayStation style in the two-entry tables (`Names::styled`, `FIRST_USE`); `MSG` is this plus 1.
fn styled_index(style: PadStyle) -> Option<usize> {
    match style {
        PadStyle::Xbox => None,
        PadStyle::DualShock4 => Some(0),
        PadStyle::DualSense => Some(1),
    }
}

/// Whether the live layout has a picture of this name (the game's own "found" test on its own size lookup).
fn has(base: usize, repository: usize, name: *const u16) -> bool {
    let mut out = [0i32; 4];
    // SAFETY: the layout repository's size lookup (byte-checked at install), called with the game's own repository
    // pointer and a NUL-terminated name of ours, on the thread that is about to make the same lookup itself.
    let lookup: extern "win64" fn(usize, *mut [i32; 4], *const u16) -> usize = unsafe { std::mem::transmute(base + SIZE_OFFSET) };
    lookup(repository, &mut out, name);
    out[2].wrapping_sub(out[0]) > 0
}

/// The ASCII text at `p`: at most NAME_MAX UTF-16 units up to the NUL. Longer, not ASCII or empty: `None`.
fn read_name(p: usize, buffer: &mut [u8; NAME_MAX]) -> Option<&str> {
    for n in 0..=NAME_MAX {
        // SAFETY: a wide string the game's getter just returned; read up to its NUL, at most NAME_MAX + 1 units.
        let unit = unsafe { ((p + n * 2) as *const u16).read_unaligned() };
        if unit == 0 {
            return if n == 0 { None } else { std::str::from_utf8(&buffer[..n]).ok() };
        }
        if n == NAME_MAX || unit >= 0x80 {
            return None;
        }
        buffer[n] = unit as u8;
    }
    None
}

/// 64-bit FNV-1a of a name (never 0: that is a free slot).
fn name_hash(name: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for unit in name.encode_utf16() {
        for byte in unit.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash.max(1)
}

/// Note a `KG_` name that is not a pad button once (so one run shows that our table missed no pad name).
fn note_other(name: &str) {
    let hash = name_hash(name);
    for slot in &OTHERS {
        match slot.compare_exchange(0, hash, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                log::info!("pad_glyphs: other glyph name left alone: {name}");
                return;
            }
            Err(held) if held == hash => return,
            Err(_) => {}
        }
    }
}

/// The pointer to return for the picture name the game's getter answered with `p`: ours, or `p`.
fn styled_name(p: usize) -> usize {
    if !crate::solo_rules::live_pad_glyphs() || p < 0x10000 {
        return p;
    }
    // The style is read once; every step below uses this value.
    let style = style();
    let Some(k) = styled_index(style) else {
        return p;
    };
    let mut buffer = [0u8; NAME_MAX];
    let Some(text) = read_name(p, &mut buffer) else {
        return p;
    };
    let Some(i) = core::pad_index(text) else {
        if text.starts_with("KG_") {
            note_other(text);
        }
        return p;
    };
    let base = BASE.load(Ordering::Relaxed);
    let Some(names) = NAMES.get().filter(|_| base != 0) else {
        return p;
    };
    let repository = peek::<usize>(base + LAYOUT_REPO_OFFSET);
    if repository < 0x10000 {
        // No layout yet.
        return p;
    }
    if CENSUS_REPO.load(Ordering::Relaxed) != repository || CENSUS_STYLE.load(Ordering::Relaxed) != style.as_u8() {
        // The very name the game asked for first: while the layout is not loaded, or is not one that holds key
        // pictures, this is the only lookup made, and nothing is stored or logged.
        if !has(base, repository, names.standard[i].as_ptr()) {
            return p;
        }
        let (mut standard, mut styled) = (0u32, 0u32);
        for n in 0..PAD_NAMES {
            standard |= u32::from(has(base, repository, names.standard[n].as_ptr())) << n;
            styled |= u32::from(has(base, repository, names.styled[k][n].as_ptr())) << n;
        }
        CENSUS_STD.store(standard, Ordering::Relaxed);
        CENSUS_PS.store(styled, Ordering::Relaxed);
        CENSUS_STYLE.store(style.as_u8(), Ordering::Relaxed);
        CENSUS_REPO.store(repository, Ordering::Relaxed);
        if CENSUS_LINES.load(Ordering::Relaxed) < CENSUS_LINES_MAX {
            CENSUS_LINES.fetch_add(1, Ordering::Relaxed);
            log::info!("pad_glyphs: {}", core::census_line(style, standard, styled));
        }
        if standard & !styled != 0 {
            let state = if styled == 0 { MSG_PENDING_ALL } else { MSG_PENDING };
            let _ = MSG[k + 1].compare_exchange(0, state, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
    let candidate = names.styled[k][i].as_ptr();
    let ok = has(base, repository, candidate);
    if ok != (CENSUS_PS.load(Ordering::Relaxed) >> i & 1 == 1) {
        // The layout changed under us: the next call counts again.
        forget_census();
    }
    if !ok {
        return p;
    }
    if FIRST_USE[k].fetch_or(1 << i, Ordering::Relaxed) & (1 << i) == 0 {
        log::info!("pad_glyphs: {text} -> {} (first use)", core::ps_name(style, i).unwrap_or_default());
    }
    candidate as usize
}

fn name_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: `ori` is ilhook's trampoline for `wchar_t*(text repository, id)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    // Always first: whatever happens below, the answer is the game's own or a checked name of ours.
    let p = ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize;
    catch_unwind(AssertUnwindSafe(|| styled_name(p))).unwrap_or(p)
}

// ---- H1 / H2 -----------------------------------------------------------------------------------------

/// Our list table, our two items and their labels: made once, published before either hook is placed, never
/// freed and never written again. One immutable set serves every controller.
struct Objects {
    /// The word the game keeps before a vtable, then the six slots.
    table: [usize; 7],
    /// Two items of 0x48 bytes, laid out as the game's.
    items: [[u64; ITEM_WORDS]; 2],
    /// The entries' texts (NUL-terminated UTF-16), which the items point at.
    labels: [Vec<u16>; 2],
}

static OBJECTS: OnceLock<&'static Objects> = OnceLock::new();

/// The labels first, then the items that point at them, then the table.
fn build_objects(base: usize) -> &'static Objects {
    let labels = [PadStyle::DualShock4, PadStyle::DualSense].map(|style| wide(core::menu_label(style.menu_index())));
    let objects = Box::leak(Box::new(Objects { table: [0; 7], items: [[0; ITEM_WORDS]; 2], labels }));
    for n in 0..objects.items.len() {
        objects.items[n][ITEM_WORD_VTABLE] = (base + ITEM_VTABLE_OFFSET) as u64;
        // Value byte 0: the game's "pad" value, for both entries.
        objects.items[n][ITEM_WORD_VALUE] = 0;
        objects.items[n][ITEM_WORD_TEXT] = objects.labels[n].as_ptr() as u64;
        objects.items[n][ITEM_WORD_CAPACITY] = EMPTY_CAPACITY;
    }
    let count = list_count as unsafe extern "win64" fn(usize) -> i32 as usize;
    let item = list_item as unsafe extern "win64" fn(usize, i32) -> usize as usize;
    objects.table = [base + LIST_LOCATOR_OFFSET, base + LIST_SLOT_RVAS[0], count, item, item, item, item];
    objects
}

/// The address the list's vtable word holds while a row has our entries (0 before the objects exist).
fn our_table() -> usize {
    OBJECTS.get().map(|o| &o.table[1] as *const usize as usize).unwrap_or(0)
}

/// The list's count slot.
unsafe extern "win64" fn list_count(_list: usize) -> i32 {
    core::MENU_COUNT
}

/// The list's four "item at index" slots: the game's two inline items, then our two. Never null, also for an
/// index out of range. Reads its arguments and OBJECTS, nothing else.
unsafe extern "win64" fn list_item(list: usize, index: i32) -> usize {
    match (index, OBJECTS.get()) {
        (1, _) => list.wrapping_add(LIST_ITEM1_AT),
        (2, Some(o)) => o.items[0].as_ptr() as usize,
        (3, Some(o)) => o.items[1].as_ptr() as usize,
        _ => list.wrapping_add(LIST_ITEM0_AT),
    }
}

/// H1's own answer to "which entry has this value", when the row is ours; `None` = the game's function decides.
fn row_find_answer(r: &Registers) -> Option<i32> {
    let base = BASE.load(Ordering::Relaxed);
    let ctrl = r.rcx as usize;
    let table = our_table();
    // Other rows share nothing with us.
    if base == 0 || table == 0 || ctrl < 0x10000 || peek::<usize>(ctrl) != base + CTRL_VTABLE_OFFSET {
        return None;
    }
    let list = ctrl + CTRL_LIST_AT;
    // The swap happens only in the constructor's own call, which is before the view is told the count.
    let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize) } else { 0 };
    if caller == base + CTOR_FIND_OFFSET + CALL_LEN && peek::<usize>(list) == base + LIST_VTABLE_OFFSET && menu_active() {
        let item = base + ITEM_VTABLE_OFFSET;
        let charted = peek::<u32>(list + LIST_ITEMS_AT) == 2
            && peek::<usize>(list + LIST_ITEM0_AT) == item
            && peek::<usize>(list + LIST_ITEM1_AT) == item
            && peek::<u8>(list + LIST_ITEM0_AT + ITEM_VALUE_AT) == 0
            && peek::<u8>(list + LIST_ITEM1_AT + ITEM_VALUE_AT) == 1;
        if charted {
            // SAFETY: one word of the controller the game is building, on the thread that builds it: the list's
            // vtable word, which the game's own destructor writes back before it frees anything.
            unsafe { (list as *mut usize).write_volatile(table) };
            log::info!("pad_glyphs: menu: row built with 4 entries (controller {ctrl:#x})");
        } else if !ROW_ODD_LOGGED.swap(true, Ordering::Relaxed) {
            log::warn!("pad_glyphs: menu: the row's list is not as charted; left as it is");
        }
    }
    // A row that carries our table (just swapped, or from its constructor earlier, whatever the switches say now).
    if peek::<usize>(list) != table || (r.rdx as usize) < 0x10000 {
        return None;
    }
    let value = peek::<u8>(r.rdx as usize);
    let index = core::find_answer(value, style())?;
    if FIND_LINES.load(Ordering::Relaxed) < FIND_LINES_MAX {
        FIND_LINES.fetch_add(1, Ordering::Relaxed);
        log::info!("pad_glyphs: menu: find value {value} -> index {index} ({})", core::menu_label(index));
    }
    Some(index)
}

fn find_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if let Some(index) = catch_unwind(AssertUnwindSafe(|| row_find_answer(r))).ok().flatten() {
        return index as u32 as usize;
    }
    // SAFETY: `ori` is ilhook's trampoline for `i32(controller, *const u8)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// A pick on a row that carries our table, as seen before the game's own function ran.
struct Picked {
    ctrl: usize,
    /// The game's setting byte.
    setting: usize,
    index: i32,
    before: u8,
    pick: core::Pick,
    old_style: PadStyle,
}

/// H2 part A: set the style from the picked index. `None` = not a row of ours.
fn pick_before(r: &Registers) -> Option<Picked> {
    let base = BASE.load(Ordering::Relaxed);
    let object = r.rcx as usize;
    let table = our_table();
    if base == 0 || table == 0 || object < 0x10000 {
        return None;
    }
    let ctrl = peek::<usize>(object + 8);
    if ctrl < 0x10000 || peek::<usize>(ctrl) != base + CTRL_VTABLE_OFFSET || peek::<usize>(ctrl + CTRL_LIST_AT) != table {
        return None;
    }
    let setting = peek::<usize>(ctrl + CTRL_SETTING_AT);
    if (r.r8 as usize) < 0x10000 || setting < 0x10000 {
        return None;
    }
    let index = peek::<i32>(r.r8 as usize);
    let before = peek::<u8>(setting);
    let old_style = style();
    let pick = core::pick(index, before, old_style);
    if let Some(new) = pick.style {
        STYLE.store(new.as_u8(), Ordering::Relaxed);
        DIRTY.store(true, Ordering::Relaxed);
        forget_census();
    }
    Some(Picked { ctrl, setting, index, before, pick, old_style })
}

/// H2 part C: the log line, and the row's on-change when the game saw no change of its own value.
fn pick_after(p: &Picked) {
    let after = peek::<u8>(p.setting);
    log::info!(
        "pad_glyphs: menu: picked index {} ({}); style {} -> {}; game value {} -> {after}",
        p.index,
        core::menu_label(p.index),
        p.old_style.key(),
        p.pick.style.unwrap_or(p.old_style).key(),
        p.before
    );
    if p.pick.style.is_none() || p.pick.game_changes {
        return;
    }
    // E.g. Game Pad -> DualSense: the game's value stays 0, so the game did not run its on-change.
    let object = peek::<usize>(p.ctrl + CTRL_ONCHANGE_AT);
    if object < 0x10000 {
        log::info!("pad_glyphs: menu: on-change not called (none set)");
        return;
    }
    let function = crate::patch::field::<usize>(peek::<usize>(object), CALL_SLOT);
    if function == BASE.load(Ordering::Relaxed) + ONCHANGE_OFFSET {
        // SAFETY: the row's own on-change function (byte-checked at install), called with its own object from the
        // place and thread where the game makes the same call after a change.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(function)(object) };
        log::info!("pad_glyphs: menu: on-change called (the game's value did not change)");
    } else if !ONCHANGE_ODD_LOGGED.swap(true, Ordering::Relaxed) {
        log::info!("pad_glyphs: menu: on-change not called (another function)");
    }
}

fn select_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // Three parts, so that the game's function runs exactly once whatever happens in ours.
    let picked = catch_unwind(AssertUnwindSafe(|| pick_before(r))).ok().flatten();
    // SAFETY: `ori` is ilhook's trampoline for the selection callback `(object, _, *index)`.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize;
    if let Some(picked) = picked {
        let _ = catch_unwind(AssertUnwindSafe(|| pick_after(&picked)));
    }
    ret
}

// ---- P0 / P1 / P2 ------------------------------------------------------------------------------------

/// Which probe site a return address belongs to (an offset from the image base).
fn probe_site(rva: usize) -> Option<usize> {
    let key = PROBE_CALL_RVAS[0] + CALL_LEN..=PROBE_CALL_RVAS[KEY_SITES - 1] + CALL_LEN;
    let pad = PROBE_CALL_RVAS[KEY_SITES] + CALL_LEN..=PROBE_CALL_RVAS[PROBE_CALL_RVAS.len() - 1] + CALL_LEN;
    if !key.contains(&rva) && !pad.contains(&rva) {
        return None;
    }
    PROBE_CALL_RVAS.iter().position(|site| site + CALL_LEN == rva)
}

/// P0: runs for every menu node the game shows or hides. Reads registers and one stack word, writes our atomics.
fn on_node_show(regs: *mut Registers) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::solo_rules::live_pad_picture_probe() {
            return;
        }
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        if r.rsp == 0 {
            return;
        }
        // The function is reached by a jump, so this is the dialog constructor's return address.
        let rva = peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed));
        let Some(i) = probe_site(rva) else {
            return;
        };
        // The field the game itself read just before the jump.
        let kind = crate::patch::field::<u32>(r.rcx as usize, NODE_TYPE_AT) & NODE_TYPE_MASK;
        SEEN.fetch_or(1 << i, Ordering::Relaxed);
        if kind == NODE_TYPE_OBJECT {
            OBJECT.fetch_or(1 << i, Ordering::Relaxed);
        }
    }));
}

/// P1: the Controller Settings dialog is being built.
fn on_pad_dialog(_regs: *mut Registers) {
    let _ = catch_unwind(|| {
        if !crate::solo_rules::live_pad_picture_probe() {
            return;
        }
        SEEN.fetch_and(!PAD_BITS, Ordering::Relaxed);
        OBJECT.fetch_and(!PAD_BITS, Ordering::Relaxed);
        PAD_BUILT.fetch_add(1, Ordering::Relaxed);
    });
}

/// P2: the Key Bindings dialog is being built.
fn on_key_dialog(regs: *mut Registers) {
    // SAFETY: ilhook entry registers (read only).
    let mode = unsafe { (*regs).r8 } as u8;
    let _ = catch_unwind(|| {
        if !crate::solo_rules::live_pad_picture_probe() {
            return;
        }
        SEEN.fetch_and(!KEY_BITS, Ordering::Relaxed);
        OBJECT.fetch_and(!KEY_BITS, Ordering::Relaxed);
        KEY_MODE.store(mode, Ordering::Relaxed);
        KEY_BUILT.fetch_add(1, Ordering::Relaxed);
    });
}

/// The probe's log line for one dialog (`key`: Key Bindings, with its mode byte; else Controller Settings, whose line
/// says what "no" means; `pc_picture`: its PC picture node was found set up as charted at install).
fn probe_line(key: bool, mode: u8, seen: u32, object: u32, pc_picture: bool) -> String {
    let result = |i: usize| match (seen >> i & 1, object >> i & 1) {
        (1, 1) => "yes",
        (1, _) => "other",
        _ => "no",
    };
    let list = |sites: std::ops::Range<usize>| -> String {
        sites.map(|i| format!("{} {}", PROBE_NAMES[i], result(i))).collect::<Vec<_>>().join(", ")
    };
    match (key, mode) {
        (true, 0) => format!("pad picture probe: KeyConfigDialog built (pad mode): {}", list(2..KEY_SITES)),
        (true, 1) => format!(
            "pad picture probe: KeyConfigDialog built (keyboard mode): {} (the platform pictures are not touched in this mode)",
            list(0..2)
        ),
        (true, mode) => {
            format!("pad picture probe: KeyConfigDialog built (mode {mode}): none of the probed calls runs in this mode")
        }
        (false, _) => format!(
            "pad picture probe: PadSettingDialog built: {} {}",
            list(KEY_SITES..PROBE_NAMES.len()),
            if pc_picture {
                "(no = not a picture in this PC layout; its PC picture is the Win64 node, set up by 0x1409476D0 and not probed)"
            } else {
                "(no = not a picture in this layout)"
            }
        ),
    }
}

/// Report a dialog once its constructor has finished: the same build count on two passes.
fn probe_report(key: bool) {
    let (built, seen_before, reported, lines) = if key {
        (&KEY_BUILT, &KEY_SEEN, &KEY_REPORTED, &KEY_LINES)
    } else {
        (&PAD_BUILT, &PAD_SEEN, &PAD_REPORTED, &PAD_LINES)
    };
    let count = built.load(Ordering::Relaxed);
    if count == reported.load(Ordering::Relaxed) {
        return;
    }
    if seen_before.load(Ordering::Relaxed) != count {
        seen_before.store(count, Ordering::Relaxed);
        return;
    }
    reported.store(count, Ordering::Relaxed);
    if lines.load(Ordering::Relaxed) < PROBE_LINES_MAX {
        lines.fetch_add(1, Ordering::Relaxed);
        let line = probe_line(
            key,
            KEY_MODE.load(Ordering::Relaxed),
            SEEN.load(Ordering::Relaxed),
            OBJECT.load(Ordering::Relaxed),
            PC_PICTURE_KNOWN.load(Ordering::Relaxed),
        );
        log::info!("pad_glyphs: {line}");
    }
}

// ---- install -------------------------------------------------------------------------------------------

/// Whether the image's word at `base + at` is the address `base + rva` (a vtable or callback-table slot).
fn slot_holds(base: usize, at: usize, rva: usize) -> bool {
    peek::<usize>(base + at) == base + rva
}

/// The first byte guard that does not read as charted: (what, address).
fn first_mismatch(base: usize, guards: &[(&'static str, usize, &[u8])]) -> Option<(&'static str, usize)> {
    let wrong = guards.iter().find(|(_, offset, bytes)| !crate::patch::code_matches(base + offset, bytes));
    wrong.map(|(what, offset, _)| (*what, base + offset))
}

fn install_glyphs(base: usize) -> bool {
    let guards: [(&str, usize, &[u8]); 6] = [
        ("the glyph name getter", NAME_OFFSET, &NAME_PROLOGUE),
        ("the glyph name getter's caller", NAME_CALL_OFFSET, &NAME_CALL_PROLOGUE),
        ("the glyph name store", NAME_STORE_OFFSET, &NAME_STORE_PROLOGUE),
        ("the layout size lookup", SIZE_OFFSET, &SIZE_PROLOGUE),
        ("the layout repository load", SIZE_USE_OFFSET, &SIZE_USE_PROLOGUE),
        ("the KG_ text", KG_TEXT_OFFSET, &KG_TEXT_PROLOGUE),
    ];
    if let Some((what, at)) = first_mismatch(base, &guards) {
        log::warn!("pad_glyphs: {what} at {at:#x} does not read as expected; PlayStation glyphs and the row entries are off");
        return false;
    }
    NAMES.get_or_init(build_names);
    let site = base + NAME_OFFSET;
    // SAFETY: a byte-verified entry (mov/push/sub/mov/mov in the moved bytes, nothing relative); the body calls the
    // original first and returns its pointer or one to an immortal string of ours.
    match unsafe { hook_closure_retn(site, name_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("pad_glyphs: glyph names hooked at {site:#x}");
            true
        }
        Err(e) => {
            log::error!("pad_glyphs: hooking the glyph name getter failed: {e:?}");
            false
        }
    }
}

fn install_menu(base: usize) -> bool {
    const OFF: &str = "the options row stays the game's ([input] pad_glyphs decides)";
    let guards: [(&str, usize, &[u8]); 14] = [
        ("the row's find", ROW_FIND_OFFSET, &ROW_FIND_PROLOGUE),
        ("the row's selection callback", SELECT_OFFSET, &SELECT_PROLOGUE),
        ("the selection's setting write", SELECT_WRITE_OFFSET, &SELECT_WRITE_PROLOGUE),
        ("the selection's on-change call", SELECT_CHANGED_OFFSET, &SELECT_CHANGED_PROLOGUE),
        ("the row's on-change", ONCHANGE_OFFSET, &ONCHANGE_PROLOGUE),
        ("the row's per-frame compare", UPDATE_USE_OFFSET, &UPDATE_USE_PROLOGUE),
        ("the list's count", LIST_COUNT_OFFSET, &LIST_COUNT_PROLOGUE),
        ("the list's item-at", ITEM_AT_OFFSET, &ITEM_AT_PROLOGUE),
        ("the item's text use", ITEM_TEXT_OFFSET, &ITEM_TEXT_PROLOGUE),
        ("the constructor's find call", CTOR_FIND_OFFSET, &CTOR_FIND_PROLOGUE),
        ("the constructor's view call", CTOR_VIEW_OFFSET, &CTOR_VIEW_PROLOGUE),
        ("the destructor's list call", DTOR_LIST_OFFSET, &DTOR_LIST_PROLOGUE),
        ("the list destructor's count use", DTOR_COUNT_OFFSET, &DTOR_COUNT_PROLOGUE),
        ("the page's row flag", ROW_FLAG_OFFSET, &ROW_FLAG_PROLOGUE),
    ];
    if let Some((what, at)) = first_mismatch(base, &guards) {
        log::warn!("pad_glyphs: {what} at {at:#x} does not read as expected; {OFF}");
        return false;
    }
    // Words of the image: each table slot must hold the function charted for it.
    let mut slots: Vec<(&str, usize, usize)> = vec![
        ("the controller's update slot", CTRL_VTABLE_OFFSET + 0x10, CTRL_SLOT_RVAS[0]),
        ("the controller's restore-default slot", CTRL_VTABLE_OFFSET + 0x18, CTRL_SLOT_RVAS[1]),
        ("the list's type record word", LIST_VTABLE_OFFSET - 8, LIST_LOCATOR_OFFSET),
        ("the selection callback's call slot", SELECT_IMPL_TABLE_OFFSET + CALL_SLOT, SELECT_OFFSET),
        ("the on-change object's call slot", ONCHANGE_IMPL_TABLE_OFFSET + CALL_SLOT, ONCHANGE_OFFSET),
    ];
    slots.extend(LIST_SLOT_RVAS.iter().enumerate().map(|(i, rva)| ("a list vtable slot", LIST_VTABLE_OFFSET + i * 8, *rva)));
    slots.extend(ITEM_SLOT_RVAS.iter().enumerate().map(|(i, rva)| ("an item vtable slot", ITEM_VTABLE_OFFSET + i * 8, *rva)));
    if let Some((what, at, _)) = slots.iter().find(|(_, at, rva)| !slot_holds(base, *at, *rva)) {
        log::warn!("pad_glyphs: {what} at {:#x} does not read as expected; {OFF}", base + at);
        return false;
    }
    // Our objects exist before either hook can run.
    OBJECTS.get_or_init(|| build_objects(base));
    // H2 first: it is inert without a swapped list, which only H1 makes.
    // SAFETY: a byte-verified entry (push/sub/mov/mov/mov in the moved bytes, nothing relative); the body runs the
    // original exactly once.
    match unsafe { hook_closure_retn(base + SELECT_OFFSET, select_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => std::mem::forget(h),
        Err(e) => {
            log::error!("pad_glyphs: hooking the row's selection callback failed: {e:?}");
            return false;
        }
    }
    // SAFETY: a byte-verified entry (three `mov [rsp+..], reg` in the moved bytes); the body answers itself only
    // for a row that carries our table and calls the original otherwise.
    match unsafe { hook_closure_retn(base + ROW_FIND_OFFSET, find_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => std::mem::forget(h),
        Err(e) => {
            log::error!("pad_glyphs: hooking the row's find failed: {e:?}");
            return false;
        }
    }
    log::info!("pad_glyphs: menu entries ready on the prompt-device row (DualShock 4, DualSense)");
    true
}

/// The mapped image's size, from its own header.
fn image_size(base: usize) -> usize {
    let header = base + peek::<u32>(base + 0x3C) as usize;
    peek::<u32>(header + 0x50) as usize
}

/// Whether probe site `i` is the game's hide call for the node name charted for it: a call to NODE_SHOW whose
/// third argument was loaded, a fixed distance before, with the address of exactly that name. This ties each
/// return address to its node by the image itself.
fn probe_site_ok(base: usize, size: usize, i: usize) -> bool {
    let site = base + PROBE_CALL_RVAS[i];
    if peek::<u8>(site) != 0xE8 || call_target(site) != base + NODE_SHOW_OFFSET {
        return false;
    }
    lea_loads_name(base, size, site - NAME_LEA_BACK[usize::from(i >= KEY_SITES)], PROBE_NAMES[i])
}

/// Whether the instruction at `lea` is `lea r8, [rip + x]` with `x` the address of exactly `name` (zero-terminated)
/// inside the image.
fn lea_loads_name(base: usize, size: usize, lea: usize, name: &str) -> bool {
    if !crate::patch::code_matches(lea, &[0x4C, 0x8D, 0x05]) {
        return false;
    }
    let text = (lea + 7).wrapping_add(peek::<i32>(lea + 3) as isize as usize);
    let name = name.as_bytes();
    if text < base || text - base + name.len() + 1 > size {
        return false;
    }
    name.iter().enumerate().all(|(n, b)| peek::<u8>(text + n) == *b) && peek::<u8>(text + name.len()) == 0
}

/// Whether the Controller Settings dialog's fifth lookup loads the name `Win64` and its next call (after the lookup's
/// own) goes to the dialog's picture set-up function, as charted. Only the probe line's wording depends on it.
fn pc_picture_ok(base: usize, size: usize) -> bool {
    let lea = base + PC_PICTURE_LEA_OFFSET;
    if !lea_loads_name(base, size, lea, PC_PICTURE_NAME) {
        return false;
    }
    let call = lea + PC_PICTURE_CALL_AFTER;
    peek::<u8>(call) == 0xE8 && call_target(call) == base + PC_PICTURE_SETUP_OFFSET
}

/// The target of the `call rel32` at `site`.
fn call_target(site: usize) -> usize {
    (site + CALL_LEN).wrapping_add(peek::<i32>(site + 1) as isize as usize)
}

fn install_probe(base: usize) -> bool {
    const OFF: &str = "pad picture probe off";
    let guards: [(&str, usize, &[u8]); 5] = [
        ("the node show", NODE_SHOW_INNER_OFFSET, &NODE_SHOW_INNER_PROLOGUE),
        ("the node show's entry", NODE_SHOW_OFFSET, &NODE_SHOW_PROLOGUE),
        ("the node show's type test", NODE_SHOW_TAIL_OFFSET, &NODE_SHOW_TAIL_PROLOGUE),
        ("the Key Bindings dialog", KEY_DIALOG_OFFSET, &KEY_DIALOG_PROLOGUE),
        ("the Controller Settings dialog", PAD_DIALOG_OFFSET, &PAD_DIALOG_PROLOGUE),
    ];
    if let Some((what, at)) = first_mismatch(base, &guards) {
        log::warn!("pad_glyphs: {what} at {at:#x} does not read as expected; {OFF}");
        return false;
    }
    let size = image_size(base);
    if let Some(i) = (0..PROBE_CALL_RVAS.len()).find(|i| !probe_site_ok(base, size, *i)) {
        let (name, at) = (PROBE_NAMES[i], base + PROBE_CALL_RVAS[i]);
        log::warn!("pad_glyphs: the hide call for {name} at {at:#x} does not read as expected; {OFF}");
        return false;
    }
    let pc_picture = pc_picture_ok(base, size);
    PC_PICTURE_KNOWN.store(pc_picture, Ordering::Relaxed);
    if !pc_picture {
        log::info!(
            "pad_glyphs: the Controller Settings dialog's PC picture lookup ({PC_PICTURE_NAME} at {:#x}) does not read as charted; its probe line says less",
            base + PC_PICTURE_LEA_OFFSET
        );
    }
    type Body = fn(*mut Registers);
    // P0 last, and only when the two dialog hooks are in: it is the one that runs for every menu node.
    let hooks: [(&str, usize, Body); 3] = [
        ("the Controller Settings dialog", PAD_DIALOG_OFFSET, on_pad_dialog),
        ("the Key Bindings dialog", KEY_DIALOG_OFFSET, on_key_dialog),
        ("the node show", NODE_SHOW_INNER_OFFSET, on_node_show),
    ];
    for (what, offset, body) in hooks {
        // SAFETY: byte-verified entries (mov/push/sub and `lea` from rsp in the moved bytes, nothing relative); the
        // callbacks read registers and one stack word and write only our atomics.
        match unsafe { hook_closure_jmp_back(base + offset, body, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => std::mem::forget(h),
            Err(e) => {
                log::error!("pad_glyphs: hooking {what} failed: {e:?}");
                return false;
            }
        }
    }
    log::info!("pad_glyphs: pad picture probe armed ({} sites)", PROBE_CALL_RVAS.len());
    true
}

/// Init thread, once, before the game's task system exists. Not gated by a config key: with `gameplay.solo_rules`
/// off the hooks are still placed and the three switches read their default (on).
pub fn install(config: &unseamless_core::config::Config) {
    // SAFETY: GetModuleHandle(NULL) is the process image, always loaded.
    let base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("pad_glyphs: GetModuleHandle(NULL) failed: {e}; nothing installed");
            return;
        }
    };
    BASE.store(base, Ordering::Relaxed);
    let _ = CONFIG_TEXT.set(config.input.pad_glyphs.clone());
    // Between a hook being placed and the style being resolved below, the style is Xbox (the static's zero): the
    // glyph hook passes every name through and find answers index 0, which is what the game does without us.
    if install_glyphs(base) {
        GLYPHS_ARMED.store(true, Ordering::Relaxed);
        if install_menu(base) {
            MENU_ARMED.store(true, Ordering::Relaxed);
        }
    }
    if install_probe(base) {
        PROBE_ARMED.store(true, Ordering::Relaxed);
    }
    resolve_now("start");
    MENU_WAS_ACTIVE.store(if menu_active() { 2 } else { 1 }, Ordering::Relaxed);
}

// ---- tick --------------------------------------------------------------------------------------------

/// Write the picked style to the sidecar and read it back, so one run proves it is remembered. A failed write is
/// not retried until the next pick.
fn save_style() {
    let style = style();
    let Some(path) = sidecar() else {
        log::warn!("pad_glyphs: could not save pad-glyphs.txt: no log folder");
        return;
    };
    let text = format!("{}\n", style.key());
    if let Err(e) = std::fs::write(&path, &text) {
        log::warn!("pad_glyphs: could not save pad-glyphs.txt: {}", e.kind());
        return;
    }
    match std::fs::read_to_string(&path) {
        Ok(back) if back == text => log::info!("pad_glyphs: saved {} to pad-glyphs.txt (read back ok)", style.key()),
        _ => log::warn!("pad_glyphs: could not save pad-glyphs.txt: the file reads back differently"),
    }
}

/// The one place that puts a line on the player's screen (`notify` toasts are invisible with the overlay off).
fn show_line(text: &str) -> bool {
    crate::coop_messages::show(text)
}

/// Show the first pending message, one per pass, each at most once per run.
fn message_pass() {
    let Some(k) = (0..MSG.len()).find(|k| matches!(MSG[*k].load(Ordering::Relaxed), MSG_PENDING | MSG_PENDING_ALL)) else {
        return;
    };
    let text = match k {
        0 => core::BAD_CONFIG_MESSAGE.to_string(),
        _ => {
            let style = if k == 1 { PadStyle::DualShock4 } else { PadStyle::DualSense };
            core::missing_message(style, MSG[k].load(Ordering::Relaxed) == MSG_PENDING_ALL)
        }
    };
    // A refusal may pass (ten tries); a message line that cannot be reached at all is final for the process.
    let done = show_line(&text)
        || !crate::coop_messages::can_show()
        || MSG_TRIES[k].fetch_add(1, Ordering::Relaxed) + 1 >= MSG_TRIES_MAX;
    if done {
        MSG[k].store(MSG_DONE, Ordering::Relaxed);
    }
}

/// Game thread, every frame (from the session-actions feature, outside the co-op module gate).
pub fn tick() {
    if !GLYPHS_ARMED.load(Ordering::Relaxed) && !PROBE_ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if DIRTY.swap(false, Ordering::Relaxed) {
            save_style();
        }
        if !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(30) {
            return;
        }
        if GLYPHS_ARMED.load(Ordering::Relaxed) {
            let active = menu_active();
            let now = if active { 2 } else { 1 };
            if MENU_WAS_ACTIVE.swap(now, Ordering::Relaxed) != now {
                resolve_now(if active { "menu entries on" } else { "menu entries off" });
            }
        }
        if PROBE_ARMED.load(Ordering::Relaxed) {
            probe_report(true);
            probe_report(false);
        }
        if crate::playstate::in_gameplay() {
            message_pass();
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_BASE: usize = 0x1_4000_0000;

    fn objects() -> &'static Objects {
        OBJECTS.get_or_init(|| build_objects(TEST_BASE))
    }

    fn text_at(p: usize) -> String {
        let mut units = Vec::new();
        loop {
            // SAFETY: a NUL-terminated label of ours.
            let unit = unsafe { ((p + units.len() * 2) as *const u16).read() };
            if unit == 0 {
                return String::from_utf16(&units).unwrap();
            }
            units.push(unit);
        }
    }

    #[test]
    fn our_list_answers_four_real_items() {
        let o = objects();
        // A fake list of the game's size: the vtable word, two inline items, the count at +0xA0.
        let fake = [0u64; 0xA8 / 8];
        let list = fake.as_ptr() as usize;
        // SAFETY: the slots read only their arguments and OBJECTS.
        unsafe {
            assert_eq!(list_count(list), 4);
            assert_eq!(list_item(list, 0), list + 8);
            assert_eq!(list_item(list, 1), list + 0x50);
            assert_eq!(list_item(list, 2), o.items[0].as_ptr() as usize);
            assert_eq!(list_item(list, 3), o.items[1].as_ptr() as usize);
            assert_eq!(list_item(list, -1), list + 8);
            assert_eq!(list_item(list, 4), list + 8);
            assert_eq!(list_item(list, i32::MAX), list + 8);
        }
        assert_ne!(o.items[0].as_ptr(), o.items[1].as_ptr());
    }

    #[test]
    fn our_items_read_as_the_game_reads_an_item() {
        let o = objects();
        assert_eq!(std::mem::size_of_val(&o.items[0]), 0x48);
        for (item, label) in o.items.iter().zip(["DualShock 4", "DualSense"]) {
            let at = item.as_ptr() as usize;
            assert_eq!(peek::<usize>(at), TEST_BASE + ITEM_VTABLE_OFFSET);
            // The value byte: the game's "pad" value, so a pick of ours writes 0 to the game's setting.
            assert_eq!(peek::<u8>(at + ITEM_VALUE_AT), 0);
            assert_eq!(peek::<u64>(at + ITEM_VALUE_AT), 0);
            let text = peek::<usize>(at + 0x10);
            assert_ne!(text, 0);
            assert_eq!(text_at(text), label);
            // An empty short string: capacity 7, which the game never frees.
            assert_eq!(peek::<u64>(at + 0x38), 7);
            for word in [3, 4, 5, 6, 8] {
                assert_eq!(item[word], 0, "word {word}");
            }
        }
    }

    #[test]
    fn our_table_keeps_the_games_two_leading_words() {
        let o = objects();
        assert_eq!(o.table[0], TEST_BASE + LIST_LOCATOR_OFFSET);
        assert_eq!(o.table[1], TEST_BASE + LIST_SLOT_RVAS[0]);
        assert_eq!(o.table[2], list_count as unsafe extern "win64" fn(usize) -> i32 as usize);
        for slot in &o.table[3..7] {
            assert_eq!(*slot, list_item as unsafe extern "win64" fn(usize, i32) -> usize as usize);
        }
        assert_eq!(our_table(), &o.table[1] as *const usize as usize);
        // The slots the game reads through the vtable word: count at +0x08, the four item slots at +0x10..+0x28.
        assert_eq!(peek::<usize>(our_table() + 0x08), o.table[2]);
        assert_eq!(peek::<usize>(our_table() + 0x28), o.table[6]);
        // The game's own tables agree with the constants the slots are checked against.
        assert_eq!(LIST_SLOT_RVAS[1], LIST_COUNT_OFFSET);
        assert_eq!(LIST_SLOT_RVAS[5], ITEM_AT_OFFSET);
    }

    #[test]
    fn probe_sites_are_twelve_distinct_return_addresses() {
        assert_eq!(PROBE_CALL_RVAS.len(), 12);
        assert!(PROBE_CALL_RVAS.windows(2).all(|w| w[0] < w[1]), "strictly rising");
        assert!(PROBE_CALL_RVAS[KEY_SITES - 1] < PROBE_CALL_RVAS[KEY_SITES]);
        // No call is so close to the next that two return addresses could be confused.
        assert!(PROBE_CALL_RVAS.windows(2).all(|w| w[1] - w[0] > CALL_LEN));
        let mut names = PROBE_NAMES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PROBE_NAMES.len());
        assert_eq!(KEY_BITS | PAD_BITS, (1 << PROBE_CALL_RVAS.len()) - 1);
        assert_eq!(KEY_BITS & PAD_BITS, 0);
        assert_eq!(KEY_BITS, (1 << KEY_SITES) - 1);
        for (i, site) in PROBE_CALL_RVAS.iter().enumerate() {
            assert_eq!(probe_site(site + CALL_LEN), Some(i));
            // The call itself, and the bytes around its return address, are no site.
            assert_eq!(probe_site(*site), None);
            assert_eq!(probe_site(site + CALL_LEN + 1), None);
        }
        // Inside a dialog's range but not a return address, and outside both ranges.
        assert_eq!(probe_site(PROBE_CALL_RVAS[0] + CALL_LEN + 8), None);
        assert_eq!(probe_site(0), None);
        assert_eq!(probe_site(NODE_SHOW_OFFSET + 0x28), None);
    }

    #[test]
    fn the_probe_line_says_yes_other_or_no_per_node() {
        // Pad mode: the Win64 controls and the PS4 pictures are display objects, Help/PS5 is another kind of node,
        // SelectKey/PS5 never arrived.
        let seen = 0b1110_1100;
        let object = 0b0110_1100;
        assert_eq!(
            probe_line(true, 0, seen, object, true),
            "pad picture probe: KeyConfigDialog built (pad mode): SelectKey/Win64 yes, SelectKey/PS4 yes, SelectKey/PS5 no, \
             Help/Win64 yes, Help/PS4 yes, Help/PS5 other"
        );
        assert_eq!(
            probe_line(true, 1, 0b01, 0b01, true),
            "pad picture probe: KeyConfigDialog built (keyboard mode): SelectKey yes, Help no (the platform pictures are not \
             touched in this mode)"
        );
        assert_eq!(
            probe_line(true, 2, 0, 0, true),
            "pad picture probe: KeyConfigDialog built (mode 2): none of the probed calls runs in this mode"
        );
        assert_eq!(
            probe_line(false, 0, 0xD00, 0xC00, true),
            "pad picture probe: PadSettingDialog built: PS4 other, PS5 no, XboxOne yes, Scarlette yes (no = not a picture \
             in this PC layout; its PC picture is the Win64 node, set up by 0x1409476D0 and not probed)"
        );
        // Build 19 (2026-12-05): all four clear. "no" is the PC layout's answer, not a broken probe.
        assert_eq!(
            probe_line(false, 0, 0, 0, true),
            "pad picture probe: PadSettingDialog built: PS4 no, PS5 no, XboxOne no, Scarlette no (no = not a picture in \
             this PC layout; its PC picture is the Win64 node, set up by 0x1409476D0 and not probed)"
        );
        // The PC picture's set-up did not read as charted at install: the bracket says less.
        assert_eq!(
            probe_line(false, 0, 0, 0, false),
            "pad picture probe: PadSettingDialog built: PS4 no, PS5 no, XboxOne no, Scarlette no (no = not a picture in \
             this layout)"
        );
    }

    #[test]
    fn a_name_is_read_only_when_it_is_short_ascii() {
        let read = |text: &str| {
            let units = wide(text);
            let mut buffer = [0u8; NAME_MAX];
            read_name(units.as_ptr() as usize, &mut buffer).map(str::to_string)
        };
        assert_eq!(read("KG_R_R").as_deref(), Some("KG_R_R"));
        assert_eq!(read("KG_PS5_L_UDLR").as_deref(), Some("KG_PS5_L_UDLR"));
        assert_eq!(read(""), None);
        assert_eq!(read("KG_\u{e9}"), None);
        let longest = "K".repeat(NAME_MAX);
        assert_eq!(read(&longest), Some(longest.clone()));
        assert_eq!(read(&(longest + "K")), None);
    }

    #[test]
    fn our_names_are_the_core_names_with_a_nul() {
        let names = build_names();
        assert_eq!(names.standard.len(), PAD_NAMES);
        for i in 0..PAD_NAMES {
            assert_eq!(names.standard[i], wide(&core::generic_name(i)));
            assert_eq!(names.styled[0][i], wide(&core::ps_name(PadStyle::DualShock4, i).unwrap()));
            assert_eq!(names.styled[1][i], wide(&core::ps_name(PadStyle::DualSense, i).unwrap()));
            for name in [&names.standard[i], &names.styled[0][i], &names.styled[1][i]] {
                assert_eq!(name.last(), Some(&0));
                assert!(name.len() - 1 <= NAME_MAX);
            }
        }
        assert_eq!(styled_index(PadStyle::Xbox), None);
        assert_eq!(styled_index(PadStyle::DualShock4), Some(0));
        assert_eq!(styled_index(PadStyle::DualSense), Some(1));
    }

    #[test]
    fn a_sidecar_names_a_style_or_is_shown_cut_and_printable() {
        assert_eq!(sidecar_text(b"dualsense\n"), Ok("dualsense".to_string()));
        assert_eq!(sidecar_text(b" PS4 \r\n"), Ok("PS4".to_string()));
        // Empty or blank: no pick (not the standard pictures).
        assert_eq!(sidecar_text(b""), Err(String::new()));
        assert_eq!(sidecar_text(b"\n"), Err(String::new()));
        assert_eq!(sidecar_text(b"ps5x\n"), Err("ps5x".to_string()));
        assert_eq!(sidecar_text(&[0xFF, b'a', 0x07]), Err("?a?".to_string()));
        // Too long to be a style file, even when it starts like one.
        let padded = [b"dualsense".as_slice(), &[b' '; 64]].concat();
        assert_eq!(sidecar_text(&padded), Err("dualsense".to_string()));
        // Shown cut to 32 characters.
        assert_eq!(sidecar_text(&[b'x'; 50]), Err("x".repeat(32)));
    }

    #[test]
    fn a_sidecar_is_read_only_as_far_as_a_style_file_goes() {
        // A style file comes back whole.
        assert_eq!(sidecar_bytes(b"dualsense\n".as_slice()), Some(b"dualsense\n".to_vec()));
        assert_eq!(sidecar_bytes(std::io::empty()), Some(Vec::new()));
        assert_eq!(sidecar_bytes([b' '; 64].as_slice()).map(|b| b.len()), Some(64));
        // A file of any size (here: one without an end) is read 65 bytes far and is "not a style".
        let endless = sidecar_bytes(std::io::repeat(b'x')).expect("65 bytes are read");
        assert_eq!(endless.len(), SIDECAR_MAX + 1);
        assert_eq!(sidecar_text(&endless), Err("x".repeat(32)));
        // Also when it starts like a style.
        let padded = [b"dualsense".as_slice(), &[b' '; 4096]].concat();
        let read = sidecar_bytes(padded.as_slice()).expect("read");
        assert_eq!((read.len(), sidecar_text(&read)), (65, Err("dualsense".to_string())));
        // A read error is "cannot be read" (the file then counts as absent, as before).
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("broken"))
            }
        }
        assert_eq!(sidecar_bytes(Broken), None);
    }

    #[test]
    fn other_names_hash_apart_and_never_to_the_free_slot() {
        assert_ne!(name_hash("KG_Key_A"), name_hash("KG_Key_B"));
        assert_ne!(name_hash("KG_Key_A"), 0);
        assert_ne!(name_hash(""), 0);
        // The known 64-bit FNV-1a offset basis for no input.
        assert_eq!(name_hash(""), 0xcbf2_9ce4_8422_2325);
    }
}
