//! The settings (pure). Everything that keeps the picture is on by default and no file is needed: `render_tune.toml` beside the DLL's data
//! folder is read once at start if somebody put one there. A value out of range is brought back into it and said so.

use serde::Deserialize;

/// What the optional `render_tune.toml` holds.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The timing log.
    pub measure: Measure,
    /// The dark flicker.
    pub ambient: Ambient,
    /// The far shadow jump.
    pub far_shadows: FarShadows,
    /// Short stops while playing.
    pub hitches: Hitches,
    /// The cost of ray tracing.
    pub ray_tracing: RayTracing,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Hitches {
    /// New video memory blocks of 64 MB instead of 128 and 256.
    pub small_blocks: bool,
    /// Pipelines that are not used right now are kept six times as long.
    pub keep_pipelines: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct RayTracing {
    /// Update moving objects side by side instead of one after another (the same picture).
    pub overlap_updates: bool,
    /// The light profile below. Off: its shorter distance is hard to see, but it can be seen.
    pub light_profile: bool,
    /// The light profile's distance, as a share of the game's 110 m on High.
    pub distance: f32,
    /// Two occlusion rays instead of four in the light profile (very slightly noisier).
    pub two_rays: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Measure {
    pub enabled: bool,
    /// Seconds between two summary blocks.
    pub summary_seconds: f32,
    /// The log file's size limit.
    pub max_log_mb: u32,
    /// Time calls inside the steps (18 calls of the game go through a clock).
    pub timed_calls: bool,
    /// Alone in the world: switch the same-picture gain on and off in blocks of 20 s until it is measured.
    pub compare: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ambient {
    /// Draw every environment-light box the plain way, without the stencil marks that can leave a box black.
    pub plain_boxes: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct FarShadows {
    /// Refresh the stored sun shadows beyond 160 m in small steps instead of one jump every five seconds.
    pub smooth: bool,
    /// The oldest a stored shadow may get, in seconds (the game counts frames: 300 of them).
    pub max_age_seconds: f32,
    /// How far the sun may turn before the 160-900 m shadows are redrawn (degrees; the game's value is 1).
    pub near_degrees: f32,
    /// The same for 900-4000 m (degrees; the game's value is 2).
    pub far_degrees: f32,
}

impl Default for Measure {
    fn default() -> Self {
        Self { enabled: true, summary_seconds: 10.0, max_log_mb: 12, timed_calls: true, compare: true }
    }
}

impl Default for Hitches {
    fn default() -> Self {
        Self { small_blocks: true, keep_pipelines: true }
    }
}

impl Default for RayTracing {
    fn default() -> Self {
        Self { overlap_updates: true, light_profile: false, distance: 0.8, two_rays: false }
    }
}

impl Default for Ambient {
    fn default() -> Self {
        Self { plain_boxes: true }
    }
}

impl Default for FarShadows {
    fn default() -> Self {
        Self { smooth: true, max_age_seconds: 1.0, near_degrees: 0.1, far_degrees: 0.2 }
    }
}

impl Settings {
    /// Read the file's text. A file that does not parse changes nothing: the defaults hold and the note says why.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        match toml::from_str::<Settings>(text) {
            Ok(s) => s.checked(),
            // The error's first line only: the rest quotes the file.
            Err(e) => (
                Self::default(),
                vec![format!("settings file not used ({}): the defaults hold", e.message().lines().next().unwrap_or("unreadable"))],
            ),
        }
    }

    /// Every number inside its range, with a note for each one that was not.
    fn checked(mut self) -> (Self, Vec<String>) {
        let mut notes = Vec::new();
        let mut keep = |name: &str, v: &mut f32, lo: f32, hi: f32, default: f32| {
            let fixed = if v.is_finite() { v.clamp(lo, hi) } else { default };
            if fixed != *v {
                notes.push(format!("{name} = {v} is outside {lo}..{hi}: {fixed} is used"));
                *v = fixed;
            }
        };
        let d = Settings::default();
        keep("measure.summary_seconds", &mut self.measure.summary_seconds, 2.0, 120.0, d.measure.summary_seconds);
        keep("far_shadows.max_age_seconds", &mut self.far_shadows.max_age_seconds, 0.25, 5.0, d.far_shadows.max_age_seconds);
        keep("far_shadows.near_degrees", &mut self.far_shadows.near_degrees, 0.05, 1.0, d.far_shadows.near_degrees);
        keep("far_shadows.far_degrees", &mut self.far_shadows.far_degrees, 0.05, 2.0, d.far_shadows.far_degrees);
        keep("ray_tracing.distance", &mut self.ray_tracing.distance, 0.3, 1.0, d.ray_tracing.distance);
        let mb = self.measure.max_log_mb.clamp(1, 64);
        if mb != self.measure.max_log_mb {
            notes.push(format!("measure.max_log_mb = {} is outside 1..64: {mb} is used", self.measure.max_log_mb));
            self.measure.max_log_mb = mb;
        }
        (self, notes)
    }

    /// The header's one-line echo.
    pub fn line(&self) -> String {
        format!(
            "measure={} every {} s, log up to {} MB; plain light boxes={}; smooth far shadows={} (age {} s, {} and {} degrees); overlapped updates={}; 64 MB blocks={}; pipelines kept longer={}; light ray tracing={} (distance {}, two rays {}); timed calls={}; comparison={}",
            on(self.measure.enabled),
            self.measure.summary_seconds,
            self.measure.max_log_mb,
            on(self.ambient.plain_boxes),
            on(self.far_shadows.smooth),
            self.far_shadows.max_age_seconds,
            self.far_shadows.near_degrees,
            self.far_shadows.far_degrees,
            on(self.ray_tracing.overlap_updates),
            on(self.hitches.small_blocks),
            on(self.hitches.keep_pipelines),
            on(self.ray_tracing.light_profile),
            self.ray_tracing.distance,
            on(self.ray_tracing.two_rays),
            on(self.measure.timed_calls),
            on(self.measure.compare)
        )
    }
}

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_but_the_visible_profile_is_on_without_a_file() {
        let s = Settings::default();
        assert!(s.measure.enabled && s.ambient.plain_boxes && s.far_shadows.smooth);
        assert!(s.ray_tracing.overlap_updates && s.hitches.small_blocks && s.hitches.keep_pipelines);
        assert!(s.measure.timed_calls && s.measure.compare);
        assert!(!s.ray_tracing.light_profile && !s.ray_tracing.two_rays);
        assert_eq!(Settings::parse(""), (s, vec![]));
    }

    #[test]
    fn one_part_can_be_switched_off_alone() {
        let (s, notes) = Settings::parse("[ambient]\nplain_boxes = false\n");
        assert!(!s.ambient.plain_boxes && s.far_shadows.smooth && s.measure.enabled);
        assert!(notes.is_empty());
    }

    #[test]
    fn values_out_of_range_are_brought_back_and_named() {
        let (s, notes) = Settings::parse("[far_shadows]\nmax_age_seconds = 0.0\nfar_degrees = nan\n[measure]\nmax_log_mb = 9000\n");
        assert_eq!(s.far_shadows.max_age_seconds, 0.25);
        assert_eq!(s.far_shadows.far_degrees, 0.2);
        assert_eq!(s.measure.max_log_mb, 64);
        assert_eq!(notes.len(), 3);
    }

    #[test]
    fn a_broken_file_leaves_the_defaults() {
        let (s, notes) = Settings::parse("[ambient\nplain_boxes = no");
        assert_eq!(s, Settings::default());
        assert_eq!(notes.len(), 1);
        assert!(!notes[0].contains('\n'));
    }
}
