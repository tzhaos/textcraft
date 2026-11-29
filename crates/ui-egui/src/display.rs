//! Adaptive HiDPI pixel-snapping, live OS monitor refresh-rate detection, and
//! frame-rate-independent motion pacing for TextCraft.
//!
//! Guarantees razor-sharp text & 1-physical-pixel hairlines across every scale factor
//! (100% / 125% / 150% / 175% / 200% / 250%) and silky VSync-locked rendering across
//! 60 Hz – 240+ Hz displays with 0 FPS idle power consumption.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Context, Pos2, Rect, ViewportId};
use serde::{Deserialize, Serialize};

/// User-selectable UI scaling factor layered cleanly on top of the OS monitor DPI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiScalePref {
    /// Follow the operating system's per-monitor DPI scale (`1.0×` zoom multiplier).
    #[default]
    Auto,
    Pct90,
    Pct100,
    Pct110,
    Pct125,
    Pct150,
}

impl UiScalePref {
    /// Ordered options shown in Settings -> Appearance -> Display & Fluidity.
    pub const ALL: &'static [Self] = &[Self::Auto, Self::Pct90, Self::Pct100, Self::Pct110, Self::Pct125, Self::Pct150];

    /// Multiplier passed to `egui::Context::set_zoom_factor`.
    #[must_use]
    pub const fn zoom_factor(self) -> f32 {
        match self {
            Self::Auto | Self::Pct100 => 1.0,
            Self::Pct90 => 0.90,
            Self::Pct110 => 1.10,
            Self::Pct125 => 1.25,
            Self::Pct150 => 1.50,
        }
    }

    /// Display label key (pass `"Auto (OS DPI)"` through `tr()`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (OS DPI)",
            Self::Pct90 => "90%",
            Self::Pct100 => "100%",
            Self::Pct110 => "110%",
            Self::Pct125 => "125%",
            Self::Pct150 => "150%",
        }
    }
}

/// Presentation and animation pacing profile adapting to display refresh rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefreshRateMode {
    /// Match the active monitor's native VSync refresh rate (60–240+ Hz) with low input latency (`latency = 1`) and 0 Hz idle.
    #[default]
    Adaptive,
    /// Double-buffered high-throughput VSync (`latency = 2`) maximizing scroll fluidity on high-Hz / 4K monitors.
    UltraSmooth,
    /// Cap continuous animations and kinetic scroll repaints to 60 Hz for battery efficiency while keeping typing instant.
    PowerSaver,
}

impl RefreshRateMode {
    /// Maps this mode onto `eframe::SurfaceConfig` for `wgpu` swapchain creation.
    #[must_use]
    pub const fn to_surface_config(self) -> eframe::SurfaceConfig {
        match self {
            Self::Adaptive | Self::PowerSaver => eframe::SurfaceConfig::LOW_LATENCY,
            Self::UltraSmooth => eframe::SurfaceConfig::HIGH_THROUGHPUT,
        }
    }
}

/// Snapshot of one OS monitor captured safely from `winit` without `unsafe`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorSnapshot {
    pub origin_px: [i32; 2],
    pub size_px: [u32; 2],
    pub scale_factor: f32,
    pub refresh_hz: f32,
}

/// Live display telemetry for the monitor currently hosting TextCraft's window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySnapshot {
    /// Operating-system per-monitor DPI scale factor (e.g. `1.0`, `1.25`, `1.5`, `2.0`).
    pub native_scale: f32,
    /// Effective `pixels_per_point` (`native_scale * zoom_factor`).
    pub effective_ppp: f32,
    /// Active UI zoom factor (`0.9..=1.5`).
    pub zoom_factor: f32,
    /// Detected monitor refresh rate in Hz (e.g. `60.0`, `120.0`, `144.0`, `165.0`, `240.0`).
    pub refresh_hz: f32,
    /// Physical pixel resolution of the hosting monitor, if known.
    pub monitor_size_px: Option<[u32; 2]>,
    /// `true` on the exact frame a DPI scale transition occurred (e.g., dragged to another monitor).
    pub dpi_changed: bool,
}

impl Default for DisplaySnapshot {
    fn default() -> Self {
        Self { native_scale: 1.0, effective_ppp: 1.0, zoom_factor: 1.0, refresh_hz: 60.0, monitor_size_px: None, dpi_changed: false }
    }
}

#[derive(Default)]
struct SharedMonitorState {
    monitors: Vec<MonitorSnapshot>,
    active_monitor: Option<MonitorSnapshot>,
}

/// Thread-safe bridge passed into `eframe::NativeOptions::viewport_hooks` so TextCraft reads
/// exact OS monitor DPI and refresh rate (Hz) with `#![forbid(unsafe_code)]`.
#[derive(Clone, Default)]
pub struct DisplayTelemetry {
    shared: Arc<Mutex<SharedMonitorState>>,
    last_ppp_bits: u32,
    ema_active_dt: Option<f32>,
    last_snapshot: DisplaySnapshot,
}

impl DisplayTelemetry {
    /// Creates a new telemetry tracker with a shared `ViewportHooks` backing store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a cloneable [`DisplayMonitorHook`] to install on `eframe::NativeOptions::viewport_hooks`.
    #[must_use]
    pub fn hook(&self) -> Arc<DisplayMonitorHook> {
        Arc::new(DisplayMonitorHook { shared: Arc::clone(&self.shared) })
    }

    /// Updates live DPI and refresh-rate telemetry for the current frame and returns a [`DisplaySnapshot`].
    pub fn update(&mut self, ctx: &Context, zoom_factor: f32) -> DisplaySnapshot {
        let (native_scale, outer_rect, dt) = ctx.input(|i| {
            let vp = i.viewport();
            let native = vp.native_pixels_per_point.unwrap_or_else(|| i.pixels_per_point() / zoom_factor.max(0.5));
            (native.clamp(0.5, 6.0), vp.outer_rect, i.stable_dt)
        });
        let effective_ppp = (native_scale * zoom_factor).clamp(0.5, 6.0);
        let ppp_bits = effective_ppp.to_bits();
        let dpi_changed = self.last_ppp_bits != 0 && self.last_ppp_bits != ppp_bits;
        self.last_ppp_bits = ppp_bits;

        // Track active frame cadence (only during continuous motion where dt corresponds to VSync).
        if (1.0 / 400.0..=1.0 / 45.0).contains(&dt) {
            self.ema_active_dt = Some(match self.ema_active_dt {
                Some(prev) => prev * 0.85 + dt * 0.15,
                None => dt,
            });
        }

        let (monitor_hz, monitor_size) = self.resolve_active_monitor(outer_rect, native_scale);
        let refresh_hz = monitor_hz.or_else(|| self.ema_active_dt.map(|avg_dt| snap_refresh_tier(1.0 / avg_dt))).unwrap_or(60.0).clamp(30.0, 360.0);

        let snap = DisplaySnapshot { native_scale, effective_ppp, zoom_factor, refresh_hz, monitor_size_px: monitor_size, dpi_changed };
        self.last_snapshot = snap;
        snap
    }

    /// Returns the most recently computed [`DisplaySnapshot`].
    #[must_use]
    pub const fn snapshot(&self) -> DisplaySnapshot {
        self.last_snapshot
    }

    fn resolve_active_monitor(&self, outer_rect: Option<Rect>, native_scale: f32) -> (Option<f32>, Option<[u32; 2]>) {
        let Ok(guard) = self.shared.lock() else {
            return (None, None);
        };
        if let Some(rect) = outer_rect
            && !guard.monitors.is_empty()
        {
            let cx = (rect.center().x * native_scale).round() as i32;
            let cy = (rect.center().y * native_scale).round() as i32;
            if let Some(found) = guard.monitors.iter().find(|m| {
                let x0 = m.origin_px[0];
                let y0 = m.origin_px[1];
                let x1 = x0.saturating_add(i32::try_from(m.size_px[0]).unwrap_or(i32::MAX));
                let y1 = y0.saturating_add(i32::try_from(m.size_px[1]).unwrap_or(i32::MAX));
                cx >= x0 && cx < x1 && cy >= y0 && cy < y1
            }) {
                return (Some(found.refresh_hz), Some(found.size_px));
            }
            // Fallback: match by closest scale factor when OS virtual coordinates differ.
            if let Some(by_scale) = guard.monitors.iter().find(|m| (m.scale_factor - native_scale).abs() < 0.05) {
                return (Some(by_scale.refresh_hz), Some(by_scale.size_px));
            }
        }
        guard.active_monitor.map_or((None, None), |m| (Some(m.refresh_hz), Some(m.size_px)))
    }
}

/// `eframe::ViewportHooks` observer capturing OS monitor DPI and refresh rate on window creation.
pub struct DisplayMonitorHook {
    shared: Arc<Mutex<SharedMonitorState>>,
}

impl eframe::ViewportHooks for DisplayMonitorHook {
    fn window_created(&self, viewport: ViewportId, window: &winit::window::Window) {
        if viewport != ViewportId::ROOT {
            return;
        }
        let to_snap = |m: &winit::monitor::MonitorHandle| -> MonitorSnapshot {
            let pos = m.position();
            let size = m.size();
            let scale = (m.scale_factor() as f32).clamp(0.5, 6.0);
            let hz = m.refresh_rate_millihertz().map_or(60.0, |mhz| (mhz as f32 / 1000.0).clamp(30.0, 360.0));
            MonitorSnapshot { origin_px: [pos.x, pos.y], size_px: [size.width, size.height], scale_factor: scale, refresh_hz: hz }
        };
        let active = window.current_monitor().or_else(|| window.primary_monitor()).map(|m| to_snap(&m));
        let all: Vec<MonitorSnapshot> = window.available_monitors().map(|m| to_snap(&m)).collect();
        if let Ok(mut guard) = self.shared.lock() {
            guard.active_monitor = active;
            guard.monitors = all;
        }
    }
}

/// Applies adaptive zoom, tessellation pixel-rounding, and curve tolerance onto `ctx` each frame.
pub fn apply_display_pipeline(ctx: &Context, ui_scale: UiScalePref, pixel_sharp: bool, snap: DisplaySnapshot) {
    let target_zoom = ui_scale.zoom_factor();
    if (ctx.zoom_factor() - target_zoom).abs() > 1e-4 {
        ctx.set_zoom_factor(target_zoom);
    }

    let ppp = snap.effective_ppp.max(0.5);
    ctx.options_mut(|opts| {
        opts.tessellation_options.feathering = true;
        // Keep anti-alias feathering strictly at 1 physical pixel (never blurry on HiDPI).
        opts.tessellation_options.feathering_size_in_pixels = if pixel_sharp { 0.85 } else { 1.0 };
        opts.tessellation_options.round_text_to_pixels = pixel_sharp;
        opts.tessellation_options.round_line_segments_to_pixels = pixel_sharp;
        opts.tessellation_options.round_rects_to_pixels = pixel_sharp;
        opts.tessellation_options.bezier_tolerance = (0.25 / ppp).clamp(0.08, 0.25);
    });

    if snap.dpi_changed {
        ctx.request_repaint();
    }
}

/// Requests the next animation frame paced cleanly to the active [`RefreshRateMode`].
///
/// - `Adaptive` / `UltraSmooth`: requests immediate VSync-locked frame (matches 60/120/144/165/240 Hz).
/// - `PowerSaver`: caps continuous animation/scroll cadence to 60 Hz (`16.67 ms`).
pub fn request_adaptive_repaint(ctx: &Context, mode: RefreshRateMode) {
    match mode {
        RefreshRateMode::Adaptive | RefreshRateMode::UltraSmooth => ctx.request_repaint(),
        RefreshRateMode::PowerSaver => ctx.request_repaint_after(Duration::from_secs_f64(1.0 / 60.0)),
    }
}

/// Snaps a logical coordinate to the nearest exact physical pixel boundary for `ppp` (`pixels_per_point`).
#[inline]
#[must_use]
pub fn snap_to_pixel(coord: f32, ppp: f32) -> f32 {
    let scale = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    (coord * scale).round() / scale
}

/// Snaps a logical coordinate to the exact physical pixel center (`(floor(v * ppp) + 0.5) / ppp`),
/// ensuring 1-physical-pixel hairlines render razor-sharp at 100%, 125%, 150%, 175%, and 200% DPI.
#[inline]
#[must_use]
pub fn snap_to_pixel_center(coord: f32, ppp: f32) -> f32 {
    let scale = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    ((coord * scale).floor() + 0.5) / scale
}

/// Snaps a rectangle's edges cleanly to exact physical pixel boundaries.
#[inline]
#[must_use]
pub fn snap_rect_to_pixels(rect: Rect, ppp: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(snap_to_pixel(rect.min.x, ppp), snap_to_pixel(rect.min.y, ppp)),
        Pos2::new(snap_to_pixel(rect.max.x, ppp), snap_to_pixel(rect.max.y, ppp)),
    )
}

/// Returns an exact integer-physical-pixel stroke width for crisp UI hairlines & dividers:
/// 1 physical px at 1.0×/1.25×, 2 physical px at 1.5×/2.0× (never a blurred 1.25px or 1.5px stroke).
#[inline]
#[must_use]
pub fn hairline_stroke_width(ppp: f32) -> f32 {
    let scale = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    scale.round().max(1.0) / scale
}

/// Scales rounded-corner tessellation segments proportionally to physical pixel radius (`12..=24`),
/// eliminating visible polygon facets on 4K/Retina displays while keeping 1× DPI lean.
#[inline]
#[must_use]
pub fn adaptive_corner_segments(radius: f32, ppp: f32) -> usize {
    let scale = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    let phys_r = (radius * scale).max(1.0);
    ((phys_r * 0.95).ceil() as usize).clamp(12, 24)
}

/// Advances a frame-rate-independent critically-damped exponential transition from `current` toward `target`.
///
/// Produces identical physical motion duration across 60 Hz, 120 Hz, 144 Hz, and 240 Hz monitors,
/// and settles cleanly onto an exact physical pixel boundary once within half a physical pixel.
#[must_use]
pub fn smooth_damp_step(current: f32, target: f32, stiffness: f32, dt: f32, ppp: f32) -> (f32, bool) {
    let scale = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    let settle_eps = 0.5 / scale;
    let delta = target - current;
    if delta.abs() <= settle_eps || !dt.is_finite() || dt <= 0.0 {
        return (snap_to_pixel(target, scale), true);
    }
    let clamped_dt = dt.clamp(1.0 / 360.0, 0.05);
    let alpha = 1.0 - (-stiffness * clamped_dt).exp();
    let next = current + delta * alpha;
    if (target - next).abs() <= settle_eps { (snap_to_pixel(target, scale), true) } else { (next, false) }
}

/// Snaps a measured frame rate to the nearest standard display refresh tier when within 8%.
#[must_use]
pub fn snap_refresh_tier(measured_hz: f32) -> f32 {
    const TIERS: &[f32] = &[60.0, 75.0, 90.0, 100.0, 120.0, 144.0, 165.0, 180.0, 240.0, 360.0];
    for &tier in TIERS {
        if ((measured_hz - tier).abs() / tier) <= 0.08 {
            return tier;
        }
    }
    measured_hz.round().clamp(30.0, 360.0)
}

#[cfg(test)]
mod tests {
    use super::{adaptive_corner_segments, hairline_stroke_width, smooth_damp_step, snap_refresh_tier, snap_to_pixel, snap_to_pixel_center};

    #[test]
    fn pixel_snapping_and_hairline_align_exactly_across_fractional_dpi() {
        for ppp in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 2.5] {
            let snapped = snap_to_pixel(13.37, ppp);
            let phys = snapped * ppp;
            assert!((phys - phys.round()).abs() < 1e-4, "snap_to_pixel must land on exact pixel at {ppp}x");

            let center = snap_to_pixel_center(13.37, ppp);
            let phys_center = center * ppp;
            assert!(((phys_center - 0.5) - (phys_center - 0.5).round()).abs() < 1e-4, "center must land on N.5 physical px at {ppp}x");

            let hw = hairline_stroke_width(ppp) * ppp;
            assert!((hw - hw.round()).abs() < 1e-4 && hw >= 1.0, "hairline must be exact integer physical pixels at {ppp}x");
        }
        assert!(adaptive_corner_segments(12.0, 2.0) >= adaptive_corner_segments(6.0, 1.0));
    }

    #[test]
    fn smooth_damp_converges_identically_across_60hz_and_144hz() {
        // Simulate 150ms of scrolling from 0 -> 300pt at 60Hz vs 144Hz: both must arrive at nearly identical positions!
        let mut pos_60 = 0.0_f32;
        for _ in 0..9 {
            pos_60 = smooth_damp_step(pos_60, 300.0, 18.0, 1.0 / 60.0, 1.5).0;
        }
        let mut pos_144 = 0.0_f32;
        for _ in 0..22 {
            pos_144 = smooth_damp_step(pos_144, 300.0, 18.0, 1.0 / 144.0, 1.5).0;
        }
        assert!((pos_60 - pos_144).abs() < 4.0, "60Hz ({pos_60}) and 144Hz ({pos_144}) motion must stay frame-rate independent");

        let (settled_val, done) = smooth_damp_step(299.9, 300.0, 18.0, 1.0 / 144.0, 1.5);
        assert!(done);
        assert!((settled_val - 300.0).abs() < 1e-3);
    }

    #[test]
    fn refresh_tier_snapping_recognizes_common_monitors() {
        assert_eq!(snap_refresh_tier(59.94), 60.0);
        assert_eq!(snap_refresh_tier(119.88), 120.0);
        assert_eq!(snap_refresh_tier(143.98), 144.0);
        assert_eq!(snap_refresh_tier(164.8), 165.0);
        assert_eq!(snap_refresh_tier(239.76), 240.0);
    }
}
