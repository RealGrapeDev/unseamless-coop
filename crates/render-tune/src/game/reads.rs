//! The game's own counters and values (read only). Every address is for 2.7.2.0; how each was found is said with it.
//! Notes: re-output/render-research-2026-12-28 (static study of the executable; nothing here was seen live before).

use crate::ambient::Region;
use crate::frame::Counters;
use crate::game::mem::{self, Fields};
use crate::shadow::Values;

/// The graphics system. Its first field is the device object that owns the pipeline store (+0x30) and the video memory
/// pools (+0x38): BeginFrame 0x1419E8EE0 hands that object to 0x1419F2F40, which visits both.
const GRAPHICS: usize = 0x1_447F_6400;
/// Renderer root: light boxes at +0xC630, live quality values at `[+0x13A60]`.
const RENDER_ROOT: usize = 0x1_447F_67C8;
/// Ray-tracing shapes; the update throttle is at +0x19C (read by 0x141AC3030).
const RT_SHAPES: usize = 0x1_447F_6878;
/// The renderer's manager; `+0x10` is the stage renderer.
const REND_MAN: usize = 0x1_43D8_2150;
/// The frame limiter (0x140E85F20): +0x1C target seconds, +0x28 performance counter at the end of its wait.
const FLIPPER: usize = 0x1_4459_0B78;
/// The window object: +0x8C limiter mode (0..3 = 30, 60, 85, 120), +0xF0 the wanted one.
const WINDOW: usize = 0x1_4459_2930;

/// The characters' debug counters (WorldChrManDbg): +0xC, +0x10, +0x14, +0x18.
const CHARACTERS: usize = 0x1_43D6_D228;

/// Light box manager: its vtable (constructor 0x141A8A380).
const BOXES_VTABLE: usize = 0x1_42F1_EB20;
const BOXES: usize = 0xC630;
/// Scene list object of the stage renderer (`+0x398`): its vtable, whose slot 3 (0x141B67B80) returns `[+0x38]`.
const SCENES_VTABLE: usize = 0x1_42F1_0AE0;
/// The stored-shadow object inside the scene (0x140CCDE20 passes `scene + 0x3E70`), and its fields:
/// +0xBD0 max age, +0xE11 on, +0xEE0 + i * 0x1A0 per cascade (+0x10 direction used, +0x28 new directions taken),
/// +0x15D0 cascade in work, +0x16E4 four angle limits, +0x16F4 cascade count (all in 0x141AE89D0).
const STORED_SHADOWS: usize = 0x3E70;

/// Pointers that stay the same while a scene lives; found again every half second.
#[derive(Clone, Copy, Debug, Default)]
pub struct Found {
    graphics: Option<usize>,
    pipelines: Option<usize>,
    /// The four pools' block lists.
    lists: Option<[usize; 4]>,
    block_mb: [u16; 4],
    pub shadows: Option<usize>,
    limiter: Option<usize>,
}

pub fn find() -> Found {
    let graphics = mem::ptr(mem::at(GRAPHICS));
    let device = graphics.and_then(mem::ptr);
    let pools = device.and_then(|d| mem::ptr(d + 0x38));
    let pools = pools.and_then(|p| mem::read::<0xC0>(p + 0x70));
    let size = |i: usize| pools.as_ref().map_or(0, |b| (Fields(b).u64(i * 0x30 + 0x18) >> 20).min(u16::MAX as u64) as u16);
    Found {
        block_mb: [0, 1, 2, 3].map(size),
        graphics,
        pipelines: device.and_then(|d| mem::ptr(d + 0x30)),
        // Pool i: +0x70 + i * 0x30 {block list, fallback list, flags, block size, ...} (0x141B05780).
        lists: pools.map(|b| [0, 1, 2, 3].map(|i| Fields(&b).u64(i * 0x30) as usize)),
        shadows: stored_shadows(),
        limiter: mem::ptr(mem::at(FLIPPER)),
    }
}

/// The stored-shadow object, with the landmarks on the way checked.
pub fn stored_shadows() -> Option<usize> {
    let stage = mem::ptr(mem::ptr(mem::at(REND_MAN))? + 0x10)?;
    let scenes = mem::ptr(stage + 0x398)?;
    if mem::ptr(scenes)? != mem::at(SCENES_VTABLE) {
        return None;
    }
    let s = mem::ptr(scenes + 0x38)? + STORED_SHADOWS;
    (mem::u32_at(s + 0x16F4)? == 4 && mem::u8_at(s + 0xE11)? == 1).then_some(s)
}

/// The addresses of the age and of the four angle limits.
pub fn shadow_fields(s: usize) -> (usize, [usize; 4]) {
    (s + 0xBD0, [0, 1, 2, 3].map(|i| s + 0x16E4 + i * 4))
}

pub fn shadow_values(s: usize) -> Option<Values> {
    let angles = mem::read::<16>(s + 0x16E4)?;
    let f = Fields(&angles);
    Some(Values { age: mem::u32_at(s + 0xBD0)? as i32, angle: [f.u32(0), f.u32(4), f.u32(8), f.u32(12)] })
}

/// The dword of the light-box manager whose low byte switches the marks (+0x658), once the manager is up.
pub fn box_marks() -> Option<usize> {
    let boxes = boxes()?;
    // +0x18: set when the manager's own set-up (0x141A8F130) is done.
    (mem::u8_at(boxes + 0x18)? == 1).then_some(boxes + 0x658)
}

fn boxes() -> Option<usize> {
    let boxes = mem::ptr(mem::at(RENDER_ROOT))? + BOXES;
    (mem::ptr(boxes)? == mem::at(BOXES_VTABLE)).then_some(boxes)
}

/// The low halves of three pools' block sizes (their high halves are 0: checked), once the pools are there. The
/// landmarks: the largest placed object (8 MB) and the small-texture pool's 32 MB beside them.
pub fn block_sizes() -> Option<[usize; 3]> {
    let pools = mem::ptr(mem::ptr(mem::ptr(mem::at(GRAPHICS))?)? + 0x38)?;
    let b = mem::read::<0x130>(pools)?;
    let f = Fields(&b);
    let sizes = [0x88, 0xB8, 0x118];
    (f.u64(0x10) == 0x80_0000 && f.u64(0xE8) == 0x200_0000 && sizes.iter().all(|o| f.u32(o + 4) == 0)).then(|| sizes.map(|o| pools + o))
}

/// The pipeline store's nine clean-up numbers (+0x4EC; the switch before them, +0x4E8, is on).
pub fn pipeline_ages() -> Option<[usize; 9]> {
    let store = mem::ptr(mem::ptr(mem::ptr(mem::at(GRAPHICS))?)? + 0x30)?;
    (mem::u8_at(store + 0x4E8)? == 1).then(|| [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|i| store + 0x4EC + i * 4))
}

/// Ray-tracing distance and occlusion rays in the live quality block, while ray tracing with both effects is on.
pub fn rays() -> Option<[usize; 2]> {
    let quality = mem::ptr(mem::ptr(mem::at(RENDER_ROOT))? + 0x13A60)?;
    (mem::read::<3>(quality + 0xCC)? == [1, 1, 1]).then_some([quality + 0xE4, quality + 0xD8])
}

/// The moment the limiter's wait ended (performance counter).
pub fn limiter_end(found: &Found) -> Option<i64> {
    mem::i64_at(found.limiter? + 0x28)
}

/// The per-frame counters: at most nine guarded reads.
pub fn counters(found: &Found) -> Counters {
    let mut c = Counters::default();
    // +0xF18: how many frames the card was behind when the frame end had waited (0x1419EFE60 counts it).
    let behind = found.graphics.and_then(|g| mem::u32_at(g + 0xF18));
    // Pipeline store: +0x560 held, +0x568 built, +0x56C failed, +0x570 dropped (summed up in 0x141B02890).
    let store = found.pipelines.and_then(|p| mem::read::<0x14>(p + 0x560));
    if let (Some(behind), Some(store), Some(lists)) = (behind, store, found.lists) {
        let f = Fields(&store);
        c.gpu_behind = behind.min(255) as u8;
        (c.pso_held, c.pso_built, c.pso_failed, c.pso_dropped) = (f.u32(0), f.u32(8), f.u32(12), f.u32(16));
        c.graphics = true;
        c.block_mb = found.block_mb;
        for (n, list) in c.blocks.iter_mut().zip(lists) {
            // A vector of 16-byte entries: first at +8, end at +0x10.
            match mem::read::<16>(list + 8) {
                Some(b) => {
                    let f = Fields(&b);
                    *n = (f.u64(8).wrapping_sub(f.u64(0)) / 16).min(u16::MAX as u64) as u16;
                }
                None => c.graphics = false,
            }
        }
    }
    // How many characters are updated every frame / 2nd / 5th / 30th frame (0x1405113A0 counts them per frame).
    c.characters = characters().unwrap_or_default();
    // Cascades 2 and 3 and the cascade in work, in one read.
    const FROM: usize = 0xEE0 + 2 * 0x1A0;
    if let Some(b) = found.shadows.and_then(|s| mem::read::<{ 0x15D4 - FROM }>(s + FROM)) {
        let f = Fields(&b);
        c.shadow_work = f.i32(0x15D0 - FROM);
        c.shadow_new = [f.u32(0x28), f.u32(0x1A0 + 0x28)];
        c.shadow_dir = [f.vec3(0x10), f.vec3(0x1A0 + 0x10)];
        c.shadows = (-1..4).contains(&c.shadow_work);
    }
    c
}

/// See [`Counters::characters`].
pub fn characters() -> Option<[u32; 4]> {
    let b = mem::ptr(mem::at(CHARACTERS)).and_then(|m| mem::read::<0x10>(m + 0xC))?;
    let f = Fields(&b);
    Some([f.u32(0), f.u32(4), f.u32(8), f.u32(12)].map(|n| if n > 10_000 { 0 } else { n }))
}

/// The light boxes of the loaded world, as the list builder 0x141A8E180 sees them. A few guarded reads per box: for
/// the log thread, never for the game's.
pub fn regions() -> Option<Vec<Region>> {
    /// More boxes than this are no list.
    const MAX: usize = 1024;
    let boxes = boxes()?;
    let head = mem::read::<0x30>(boxes + 0x28)?;
    let f = Fields(&head);
    let (first, end, table) = (f.u64(0) as usize, f.u64(8) as usize, f.u64(0x20) as usize);
    let count = end.checked_sub(first)? / 4;
    if count > MAX {
        return None;
    }
    let mut ids = vec![0u8; count * 4];
    if count == 0 || !mem::bytes(first, &mut ids) {
        return Some(Vec::new());
    }
    // The camera the renderer uses: a matrix at +0x10 of the stage renderer's camera, its position the last row.
    let stage = mem::ptr(mem::ptr(mem::at(REND_MAN))? + 0x10)?;
    let camera = mem::read::<12>(mem::ptr(stage + 0x28)? + 0x40)?;
    let camera = Fields(&camera).vec3(0);
    let mut out = Vec::with_capacity(count);
    for id in ids.as_chunks::<4>().0 {
        let index = u16::from_le_bytes([id[0], id[1]]);
        let Some(desc) = mem::ptr(table + index as usize * 0x70).and_then(mem::read::<0x148>) else { continue };
        let d = Fields(&desc);
        // Half size, three axes, centre.
        let centre = d.vec3(0x50);
        let to = [camera[0] - centre[0], camera[1] - centre[1], camera[2] - centre[2]];
        let along = |o: usize| d.vec3(o).iter().zip(to).map(|(a, b)| a * b).sum::<f32>();
        let main = texture(d.u64(0x130) as usize);
        let second = texture(d.u64(0x138) as usize);
        let (specular, diffuse) = (d.u8(0x141) != 0, d.u8(0x142) != 0);
        out.push(Region {
            index,
            listed: main.is_some_and(|t| t.ready && !t.pending) && second.is_none_or(|t| !t.pending) && (specular || diffuse),
            wants_diffuse: diffuse,
            has_volume: main.is_some_and(|t| t.volume),
            wants_specular: specular,
            has_cube: main.is_some_and(|t| t.cube),
            local: [along(0x20), along(0x30), along(0x40)],
            half: d.vec3(0x10),
        });
    }
    Some(out)
}

/// A light box's texture set: what the list and the drawing ask of it.
#[derive(Clone, Copy)]
struct Texture {
    ready: bool,
    pending: bool,
    cube: bool,
    volume: bool,
}

fn texture(at: usize) -> Option<Texture> {
    let b = mem::read::<0x93>(at)?;
    let t = Fields(&b);
    // 0x141A88600: four volume textures, from +0x20 or from +0x40 (+0x90 says which).
    let volume = if t.u8(0x90) != 0 { 0x40 } else { 0x20 };
    let pending = t.u64(0x18) != 0 && t.u8(0x92) == 0;
    Some(Texture {
        ready: t.u8(0x91) != 0,
        pending,
        cube: t.u64(0x10) != 0,
        volume: !pending && (0..4).all(|i| t.u64(volume + i * 8) != 0),
    })
}

/// Everything the plan's later steps would touch, as text: written when it changes.
pub fn values() -> Vec<String> {
    let mut out = Vec::new();
    if let (Some(w), Some(f)) = (mem::ptr(mem::at(WINDOW)), mem::ptr(mem::at(FLIPPER)))
        && let (Some(mode), Some(wanted), Some(target)) = (mem::u32_at(w + 0x8C), mem::u32_at(w + 0xF0), mem::u32_at(f + 0x1C))
    {
        let name = |m: u32| ["30", "60", "85", "120"].get(m as usize).copied().unwrap_or("?");
        out.push(format!(
            "limiter: mode {mode} ({} fps), wanted {wanted} ({} fps), target {:.3} ms",
            name(mode),
            name(wanted),
            f32::from_bits(target) * 1000.0
        ));
    }
    if let Some(m) = mem::ptr(mem::at(RT_SHAPES))
        && let (Some(b), Some(view)) = (mem::read::<6>(m + 0x19C), mem::u8_at(m + 0x141))
    {
        out.push(format!(
            "ray-tracing updates: every frame {}, every 31st {}, every 3rd {}, 3rd off {}, rebuild {} {}, view test {view}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        ));
    }
    if let Some(c) = mem::ptr(mem::at(RENDER_ROOT)).and_then(|r| mem::ptr(r + 0x13A60)).and_then(mem::read::<0xE8>) {
        let f = Fields(&c);
        out.push(format!(
            "ray tracing: on {}, sun shadow {}, occlusion {}, shadow rays x{} + {}, occlusion rays x{} + {}, ray length x{}, distance x{}; shadow maps: on {}, x{} / {}, {}..{}",
            f.u8(0xCC),
            f.u8(0xCD),
            f.u8(0xCE),
            f.f32(0xD0),
            f.f32(0xD4),
            f.f32(0xD8),
            f.f32(0xDC),
            f.f32(0xE0),
            f.f32(0xE4),
            f.u8(0x34),
            f.u32(0x38),
            f.u32(0x3C),
            f.u32(0x40),
            f.u32(0x44)
        ));
    }
    if let Some(p) = mem::ptr(mem::at(GRAPHICS)).and_then(mem::ptr).and_then(|d| mem::ptr(d + 0x38)).and_then(|p| mem::read::<0xC0>(p + 0x70)) {
        let f = Fields(&p);
        let mb = [0, 1, 2, 3].map(|i| f.u64(i * 0x30 + 0x18) >> 20);
        out.push(format!("video memory block sizes: {} {} {} {} MB", mb[0], mb[1], mb[2], mb[3]));
    }
    if let Some(v) = box_marks().and_then(mem::u8_at) {
        out.push(format!("light box marks: {v:#x} (the game's value is 1; 0 draws every box plainly)"));
    }
    if let Some(v) = stored_shadows().and_then(shadow_values) {
        let d = v.angle.map(|b| f32::from_bits(b).to_degrees());
        out.push(format!(
            "far shadow values: age {} frames, {:.3} / {:.3} / {:.3} / {:.3} degrees (the game's: 300, 0.05 / 0.1 / 1 / 2)",
            v.age, d[0], d[1], d[2], d[3]
        ));
    }
    out
}

/// Where the renderer's frame counter sits (+0xE80, stepped in BeginFrame 0x1419E8EE0 and nowhere else).
pub fn counter_address(found: &Found) -> Option<usize> {
    found.graphics.map(|g| g + 0xE80)
}
