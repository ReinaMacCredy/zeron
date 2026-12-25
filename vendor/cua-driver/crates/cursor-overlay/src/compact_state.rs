//! Compact cursor: the fixed-shape pointer Zeron runs with `--compact-cursor`.
//!
//! It never plans a trajectory. A command puts the logical hotspot on its
//! target at once and only the painted arrow travels there, so input never
//! waits on the overlay. The classic cursor in [`crate::render_state`] calls
//! in here wherever `cfg.compact` changes the answer.

use crate::codex_cursor::{CodexInput, CodexPaint};
use crate::compact_cursor::CompactPaint;
use crate::{
    CompactActivity, CompactMotion, CursorAction, CursorFeel, OverlayCommand, PaintChannels,
    ReducedMotion, RenderStateCore,
};

/// A compact-mode click ring at a point, elapsed seconds since it began.
#[derive(Clone, Copy, Debug)]
pub struct CompactPulse {
    pub x: f64,
    pub y: f64,
    pub t: f64,
}

/// Hops shorter than this snap instantly — micro-corrections and drag
/// tracking must not smear into visible travel.
pub const COMPACT_TRAVEL_MIN_DIST: f64 = 48.0;
/// Click ring lifetime; radius and alpha derive from `t / SECS`.
pub const COMPACT_PULSE_SECS: f64 = 0.26;
/// Idle-hide fade duration, matching the non-compact `tick_idle` 180 ms fade
/// so the cursor dissolves instead of popping out.
pub const COMPACT_FADE_SECS: f64 = 0.18;

impl RenderStateCore {
    pub fn codex_look(&self) -> bool {
        self.cfg.compact && self.cfg.theme_id == crate::CODEX_THEME_ID
    }

    fn codex_loading(&self) -> bool {
        !matches!(
            self.visual.resolved_action,
            CursorAction::Idle | CursorAction::Click | CursorAction::Drag | CursorAction::Navigate
        ) && self.visual.elapsed_secs <= self.visual.resolved_action.duration_secs()
    }

    /// Where the compact arrow is painted right now: the spring-driven path
    /// sample while a travel is in flight, otherwise the logical hotspot.
    /// Never used outside compact mode.
    pub fn compact_display_pos(&self) -> (f64, f64) {
        match &self.compact_motion {
            Some(motion) => motion.display_pos(),
            None => self.pos,
        }
    }

    /// True once the in-flight compact travel has come far enough on its path
    /// (or close enough to the target) that a caller may treat it as
    /// committed — the reference early-ack thresholds. Compact dispatch never
    /// waits on the animation in this architecture, so this is an observable
    /// state for tests and future callers, not an input gate.
    pub fn compact_motion_committed(&self) -> bool {
        match &self.compact_motion {
            Some(motion) => motion.committed(),
            None => true,
        }
    }

    /// Activity of the compact pointer: frozen while hidden, breathing while
    /// a transient input action is mid-playback, otherwise idle. Navigate is
    /// deliberately not a busy action — a move must not keep frames alive.
    pub fn compact_activity(&self) -> CompactActivity {
        if !self.visible {
            return CompactActivity::Paused;
        }
        let busy = matches!(
            self.visual.resolved_action,
            CursorAction::Click
                | CursorAction::Drag
                | CursorAction::Scroll
                | CursorAction::Text
                | CursorAction::Key
                | CursorAction::Transfer
        ) && self.visual.elapsed_secs <= self.visual.resolved_action.duration_secs();
        if busy {
            CompactActivity::Loading
        } else {
            CompactActivity::Idle
        }
    }

    /// Painted channels for the compact arrow; static at rest.
    pub fn compact_paint_channels(&self) -> PaintChannels {
        match &self.compact_motion {
            Some(motion) => motion.channels(&CursorFeel::default(), self.compact_activity()),
            None => {
                let (x, y) = self.compact_display_pos();
                PaintChannels {
                    x,
                    y,
                    scale: 1.0,
                    stretch: 1.0,
                    squash: 1.0,
                    pivot_x: CursorFeel::default().stretch_pivot_x,
                    rotation: 0.0,
                }
            }
        }
    }

    /// The active click ring as `(x, y, radius logical px, alpha)`, or None
    /// once it has fully expanded and faded.
    pub fn compact_pulse_ring(&self) -> Option<(f64, f64, f64, f64)> {
        let p = self.compact_pulse?;
        if p.t >= COMPACT_PULSE_SECS {
            return None;
        }
        let t = (p.t / COMPACT_PULSE_SECS).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t);
        Some((p.x, p.y, 4.0 + 12.0 * ease, 0.45 * (1.0 - t)))
    }

    /// True while a compact travel, click ring, loading breath, or idle-hide
    /// fade can still change pixels — the render loop's cue to keep a frame
    /// cadence. A hidden (paused) cursor is quiescent. Non-compact cursors
    /// always answer via the regular animation fields.
    pub fn compact_animating(&self) -> bool {
        let activity = self.compact_activity();
        if self.compact_pulse.is_some() || activity == CompactActivity::Loading {
            return true;
        }
        if self.codex_look() && self.codex.animating() {
            return true;
        }
        if self.compact_motion.is_some() && activity != CompactActivity::Paused {
            return true;
        }
        let hide_ms = self.motion.idle_hide_ms;
        hide_ms > 0.0 && self.idle_secs * 1000.0 > hide_ms && self.idle_alpha > 0.004
    }

    /// Compact-mode tick: advance the travel channels and click ring by `dt`,
    /// expire them once settled, and run the shared idle-hide fade. Called
    /// from the platform render loop's compact branch; `idle_secs` is fed by
    /// the caller (macOS derives it from the last-activity Instant).
    pub fn tick_compact(&mut self, dt: f64) {
        // Advance the semantic action clock too: the loading breath and the
        // press/click cues derive from it, and a one-shot action must expire
        // so a settled cursor can go back to zero repaints.
        self.visual.tick(dt);
        let activity = self.compact_activity();
        if let Some(motion) = &mut self.compact_motion {
            let settled = motion.tick(dt, &CursorFeel::default(), self.pressed, activity);
            if settled {
                self.compact_motion = None;
            }
        }
        if self.codex_look() {
            let feel = CursorFeel::default();
            let input = CodexInput {
                position: self.compact_display_pos(),
                travelling: self.compact_motion.is_some(),
                scoot: self.compact_motion.as_ref().is_some_and(|motion| {
                    motion.distance() > feel.scoot_distance_threshold
                        && motion.progress_value() < 1.0
                }),
                shown: self.visible && self.placed,
                pressed: self.pressed,
                loading: self.codex_loading(),
                reduced_motion: self.cfg.reduced_motion == ReducedMotion::On,
            };
            self.codex.tick(dt, &input, &feel);
        }
        if let Some(p) = &mut self.compact_pulse {
            p.t += dt;
            if p.t >= COMPACT_PULSE_SECS {
                self.compact_pulse = None;
            }
        }
        let hide_ms = self.motion.idle_hide_ms;
        if hide_ms > 0.0 {
            let fade_start = hide_ms / 1000.0;
            if self.idle_secs > fade_start + COMPACT_FADE_SECS {
                self.idle_alpha = 0.0;
            } else if self.idle_secs > fade_start {
                let t = (self.idle_secs - fade_start) / COMPACT_FADE_SECS;
                self.idle_alpha = 1.0 - t.clamp(0.0, 1.0);
            }
        }
    }

    /// Record a compact-mode travel toward `(x, y)` before the position snaps
    /// — called while rewriting a move/click/snap command so the visible
    /// arrow travels over a hop the user would otherwise miss. Skipped for
    /// reduced motion, off-screen positions, sub-threshold hops, and while a
    /// button is held (drag tracking stays tight to the real path).
    fn compact_note_travel(&mut self, x: f64, y: f64) {
        if self.cfg.reduced_motion == ReducedMotion::On || self.pressed {
            self.compact_motion = None;
            return;
        }
        // Chain from the currently displayed spot so a command landing
        // mid-flight continues smoothly instead of snapping to `pos` first.
        let from = self.compact_display_pos();
        if !self.placed {
            self.compact_motion = None;
            return;
        }
        let dist = (x - from.0).hypot(y - from.1);
        if dist < COMPACT_TRAVEL_MIN_DIST {
            self.compact_motion = None;
            return;
        }
        let (ox, oy) = self.screen_origin;
        self.compact_motion = Some(
            CompactMotion::new(
                (from.0 - ox, from.1 - oy),
                (x - ox, y - oy),
                &CursorFeel::default(),
                self.screen_size,
            )
            .with_origin(self.screen_origin),
        );
    }

    /// Record the click ring for a compact ClickPulse — skipped entirely
    /// under reduced motion.
    fn compact_note_click(&mut self, x: f64, y: f64) {
        if self.codex_look() {
            self.codex.click();
        }
        self.compact_pulse = if self.cfg.reduced_motion == ReducedMotion::On {
            None
        } else {
            Some(CompactPulse { x, y, t: 0.0 })
        };
    }

    /// The codex arrow dissolves after it is switched off, so it still paints.
    pub(crate) fn codex_fading_out(&self) -> bool {
        self.codex_look() && self.codex.reveal() > 0.0
    }

    /// Record the visible travel or click ring of a positioning command, then
    /// reduce it to the snap that puts the logical hotspot on its target.
    pub(crate) fn compact_command(&mut self, cmd: OverlayCommand) -> OverlayCommand {
        let (x, y) = match cmd {
            OverlayCommand::MoveTo { x, y, .. } | OverlayCommand::ClickPulse { x, y } => (x, y),
            // A heading marks a pose for the classic arrow, whose `pos` is the
            // centre of its artwork. The compact arrow is anchored on its tip.
            OverlayCommand::SnapTo {
                x,
                y,
                heading_radians: Some(heading),
            } => crate::pointer_for_anchor(x, y, heading),
            OverlayCommand::SnapTo { x, y, .. } => (x, y),
            other => return other,
        };
        if self.codex_look() && !(self.visible && self.placed && self.idle_alpha >= 0.004) {
            self.codex.conceal();
        }
        self.compact_note_travel(x, y);
        if matches!(cmd, OverlayCommand::ClickPulse { .. }) {
            self.compact_note_click(x, y);
        }
        OverlayCommand::SnapTo {
            x,
            y,
            heading_radians: None,
        }
    }

    fn codex_paint(&self, origin_x: f64, origin_y: f64, s: f64) -> CodexPaint {
        let (x, y) = self.compact_display_pos();
        let mut channels = self.codex.channels();
        channels.alpha *= self.idle_alpha;
        CodexPaint {
            x: (x - origin_x) * s,
            y: (y - origin_y) * s,
            device_scale: s,
            channels,
            fog: self
                .style
                .shadow
                .or(self.fog_tint)
                .unwrap_or(crate::codex_cursor::FOG_FALLBACK),
            fill: self.style.fill,
            rim: self.style.rim_rgb(),
        }
    }

    fn compact_paint(&self, origin_x: f64, origin_y: f64, s: f64) -> CompactPaint {
        let channels = self.compact_paint_channels();
        CompactPaint {
            x: (channels.x - origin_x) * s,
            y: (channels.y - origin_y) * s,
            device_scale: s,
            scale: channels.scale,
            stretch: channels.stretch,
            squash: channels.squash,
            pivot_x: channels.pivot_x,
            rotation: channels.rotation,
            alpha: self.idle_alpha,
            pressed: self.pressed,
            fill: self.style.fill_rgb(),
            fill_pressed: self.style.fill_rgb_pressed(),
            rim: self.style.rim_rgb(),
            shadow: self.style.shadow_rgb(),
        }
    }

    /// The click ring in pixmap pixels: `(x, y, radius, alpha)`.
    fn compact_ring(&self, origin_x: f64, origin_y: f64, s: f64) -> Option<(f32, f32, f32, f32)> {
        self.compact_pulse_ring().map(|(x, y, radius, alpha)| {
            (
                ((x - origin_x) * s) as f32,
                ((y - origin_y) * s) as f32,
                (radius * s) as f32,
                (alpha * self.idle_alpha) as f32,
            )
        })
    }

    /// Paint the compact arrow. Only the arrow: no badge, label or chip.
    pub(crate) fn paint_compact(
        &self,
        pm: &mut tiny_skia::Pixmap,
        origin_x: f64,
        origin_y: f64,
        backing_scale: f32,
    ) {
        let s = backing_scale.max(1.0) as f64;
        if self.codex_look() {
            crate::codex_cursor::paint(pm, &self.codex_paint(origin_x, origin_y, s));
            return;
        }
        crate::compact_cursor::paint(pm, &self.compact_paint(origin_x, origin_y, s));
        if let Some((x, y, radius, alpha)) = self.compact_ring(origin_x, origin_y, s) {
            crate::compact_cursor::paint_pulse(pm, x, y, radius, alpha, s as f32);
        }
    }

    /// The pixmap pixels `[left, top, right, bottom]` [`Self::paint_compact`]
    /// touches, or `None` when it paints nothing.
    pub fn compact_extent(
        &self,
        origin_x: f64,
        origin_y: f64,
        backing_scale: f32,
    ) -> Option<[i64; 4]> {
        if !self.is_revealed() {
            return None;
        }
        let s = backing_scale.max(1.0) as f64;
        if self.codex_look() {
            return crate::codex_cursor::extent(&self.codex_paint(origin_x, origin_y, s));
        }
        let arrow = crate::compact_cursor::extent(&self.compact_paint(origin_x, origin_y, s));
        let ring = self
            .compact_ring(origin_x, origin_y, s)
            .and_then(|(x, y, radius, alpha)| {
                crate::compact_cursor::pulse_extent(x, y, radius, alpha, s as f32)
            });
        match (arrow, ring) {
            (Some(a), Some(b)) => Some([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
#[path = "render_state_codex_tests.rs"]
mod codex_look_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{paint_cursor, CursorConfig, DeliveryModifier, TargetModifier};

    fn core(theme_id: &str) -> RenderStateCore {
        let mut core = RenderStateCore::new(CursorConfig {
            compact: true,
            theme_id: theme_id.into(),
            ..CursorConfig::default()
        });
        core.motion.idle_hide_ms = 0.0;
        core.screen_size = Some((600.0, 600.0));
        core
    }

    fn apply(core: &mut RenderStateCore, cmd: OverlayCommand) {
        core.apply_command_base(cmd, true, true);
    }

    #[test]
    fn session_label_never_reaches_the_pixmap() {
        let paint = |label: Option<&str>| {
            let mut core = core(crate::COMPACT_THEME_ID);
            core.badge_mode_override = Some(crate::BadgeMode::Verbose);
            core.peer_cursors_visible = true;
            apply(
                &mut core,
                OverlayCommand::SnapTo {
                    x: 80.0,
                    y: 80.0,
                    heading_radians: None,
                },
            );
            if let Some(label) = label {
                apply(&mut core, OverlayCommand::SetSessionLabel(label.into()));
            }
            apply(
                &mut core,
                OverlayCommand::BeginAction {
                    action: CursorAction::Click,
                    delivery: Some(DeliveryModifier::Background),
                    target: Some(TargetModifier::Browser),
                },
            );
            assert!(!core.session_badge_needs_hover_poll());
            assert!(!core.update_session_badge_hover(Some((82.0, 78.0))));
            let mut pm = tiny_skia::Pixmap::new(160, 160).unwrap();
            paint_cursor(&mut pm, &core, 0.0, 0.0, None, 1.0);
            pm
        };
        let plain = paint(None);
        assert_eq!(plain.data(), paint(Some("synara-browser-l7")).data());
        assert!(plain.pixels().iter().any(|pixel| pixel.alpha() != 0));
    }

    #[test]
    fn style_defaults_to_stock_and_applies_per_session() {
        let mut core = core(crate::CODEX_THEME_ID);
        assert!(core.style.is_stock());
        apply(
            &mut core,
            OverlayCommand::SetStyle(crate::CursorStyle {
                fill: Some([0xE8, 0x6C, 0x00]),
                ..Default::default()
            }),
        );
        assert_eq!(core.style.fill_rgb(), [0xE8, 0x6C, 0x00]);
        assert_eq!(core.style.rim_rgb(), crate::STOCK_CURSOR_RIM);
        apply(
            &mut core,
            OverlayCommand::SetStyle(crate::CursorStyle::default()),
        );
        assert!(core.style.is_stock());
    }

    #[test]
    fn drag_tracking_keeps_the_tip_on_the_pointer() {
        let mut core = core(crate::CODEX_THEME_ID);
        apply(&mut core, crate::track_pointer_command(120.0, 80.0));
        assert!((core.pos.0 - 120.0).abs() < 1e-9 && (core.pos.1 - 80.0).abs() < 1e-9);
    }

    fn assert_extent_holds_every_pixel(core: &RenderStateCore, label: &str) -> bool {
        let scale = 2.0_f32;
        let mut pm = tiny_skia::Pixmap::new(1200, 1200).unwrap();
        paint_cursor(&mut pm, core, 0.0, 0.0, None, scale);
        let mut ink: Option<[i64; 4]> = None;
        for (i, p) in pm.pixels().iter().enumerate() {
            if p.alpha() == 0 {
                continue;
            }
            let (x, y) = ((i % 1200) as i64, (i / 1200) as i64);
            ink = Some(match ink {
                None => [x, y, x + 1, y + 1],
                Some(b) => [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)],
            });
        }
        let extent = core.compact_extent(0.0, 0.0, scale);
        match (ink, extent) {
            (None, _) => {}
            (Some(ink), None) => panic!("{label}: painted {ink:?} but extent is None"),
            (Some(ink), Some(e)) => assert!(
                e[0] <= ink[0] && e[1] <= ink[1] && e[2] >= ink[2] && e[3] >= ink[3],
                "{label}: ink {ink:?} escapes extent {e:?}"
            ),
        }
        if let Some(e) = extent {
            assert!(
                (e[2] - e[0]) * (e[3] - e[1]) < 400 * 400,
                "{label}: extent {e:?} is not cursor-sized"
            );
        }
        ink.is_some()
    }

    fn drive(theme_id: &str) {
        let mut core = core(theme_id);
        let mut inked = 0;
        for (cmd, frames) in [
            (
                OverlayCommand::SnapTo {
                    x: 150.0,
                    y: 150.0,
                    heading_radians: None,
                },
                30,
            ),
            (
                OverlayCommand::MoveTo {
                    x: 450.0,
                    y: 380.0,
                    end_heading_radians: std::f64::consts::FRAC_PI_4,
                    target: None,
                },
                90,
            ),
            (OverlayCommand::ClickPulse { x: 450.0, y: 380.0 }, 40),
            (
                OverlayCommand::BeginAction {
                    action: CursorAction::Text,
                    delivery: None,
                    target: None,
                },
                90,
            ),
            (OverlayCommand::SetPressed(true), 20),
            (OverlayCommand::SetPressed(false), 20),
            (OverlayCommand::SetEnabled(false), 40),
        ] {
            apply(&mut core, cmd);
            for frame in 0..frames {
                core.tick_compact(1.0 / 60.0);
                inked += usize::from(assert_extent_holds_every_pixel(
                    &core,
                    &format!("{theme_id} frame {frame}"),
                ));
            }
        }
        assert!(inked > 200, "{theme_id}: only {inked} frames painted anything");
    }

    #[test]
    fn codex_extent_holds_every_painted_pixel() {
        drive(crate::CODEX_THEME_ID);
    }

    #[test]
    fn compact_extent_holds_every_painted_pixel() {
        drive(crate::COMPACT_THEME_ID);
    }
}
