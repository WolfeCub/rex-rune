# Background blur for translucent windows (#456): implementation plan

Status: **PR 1 is built** (Wayland switch, Settings row, headless tests, `scripts/background-blur-private.py`;
see "Stage 0 results" below). PR 2 (named desktops), stage 3 (X11) and macOS are not built. Written
2026-12-18 for [issue #456](https://github.com/shuv1337/rex-rune/issues/456) against `51b16e1a` with Rune
pinned at `b6370e54`; PR 1 built on `d8d9fdb0` with Rune still at `b6370e54` and `Cargo.lock` unchanged.
Versions and support claims were read that day; each has its source beside it.

## Summary

- **No vendor/rune patch and no new dependency are needed.** Rune at the pinned revision already
  speaks both Wayland blur protocols (`ext-background-effect-v1`, with `org_kde_kwin_blur` as the
  fallback) and exposes them as `El::system_material`, `WindowBackdrop::Blur` and
  `Cx::window_backdrop_supported`. `Cargo.lock` does not change.
- **No Linux desktop lets a client choose blur strength.** Both protocols carry a region and
  nothing else. On Linux the setting can only be on or off; the desktop owns the strength.
- **PR 1 (recommended):** blur on Wayland wherever the compositor offers either protocol (KWin,
  Hyprland 0.56+, GNOME 51+, niri 26.04+, COSMIC 1.11+), a Settings row beside Background opacity,
  the unblurred fallback with an honest sentence everywhere else. About 700 lines of Rust with
  tests, 300 of Python, docs.
- **Off asks for nothing.** A window with the setting off sends zero blur requests, as today, so a
  desktop that blurs translucent windows by its own rules (Hyprland, SwayFX, picom) keeps doing so.
- Seven owner decisions are listed at the end. The first two shape PR 1.

## What Rune already has (read in `vendor/rune`)

| Piece | Where | What it gives Rex |
| --- | --- | --- |
| Per-element behind-window blur | `El::system_material` (`src/el/backdrop.rs`) | On a transparent Wayland GPU window, an element with a translucent fill adds its rounded rect to the surface's blur region. An opaque fill requests nothing. |
| Whole-window blur | `WindowBackdrop::Blur`, `Tx::set_window_backdrop` (`src/window/backdrop.rs`) | A square whole-surface region. Not used by this plan (see below). |
| Capability | `Cx::window_backdrop_supported(WindowBackdrop::Blur)` (`src/runtime/cx/window.rs`) | True on Wayland with a GPU surface when the compositor advertises `ext_background_effect_manager_v1` with the `blur` capability, or `org_kde_kwin_blur_manager`. Memo-tracked: the view rebuilds when the compositor revokes or grants it at run time. Reported on opaque windows too. |
| Protocol state machine | `src/platform/wayland/backdrop/` (`policy.rs`, `region.rs`, `wire.rs`) | Region as 1 pt horizontal spans inside the corner arcs, capped at 512 rects, deduplicated per frame, torn down before the surface. No request at all while no material element exists. |
| Headless hooks | `Runtime::set_window_backdrop_supported`, `Runtime::set_transparent`, `Runtime::system_materials` | What Rex's headless tests need. |
| Native handles | `App::on_window`, `WindowHandle::with_raw_handle` | The X11 window id for stage 3, without a patch. |
| Kill switch | `RUNE_SYSTEM_MATERIAL=off` | Existing environment opt-out; worth one line in the docs. |

Dependencies already in the tree through Rune: `wayland-protocols` 0.32.13 (`staging` feature, which
holds `ext-background-effect-v1`), `wayland-protocols-plasma` 0.3.12, `wayland-client` 0.31.15. Rex's
own `x11rb` 0.13 (core protocol only) is enough for stage 3.

Limits of what Rune has, which the plan works around or records as risk:

- Rune's own notes say the Wayland path was confirmed live only for a layer-shell overlay on KWin
  6.8.3; toplevel windows and per-element regions are unit-tested and "awaiting live confirmation"
  (`src/window/backdrop.rs`). **Stage 0 exists to settle this before any Rex code is written.**
- X11 has no blur path in Rune (`WindowBackdrop::Blur` maps to `None` there).
- The CPU painter never blurs (`host_supports_blur` is false under `cpu_painter`).
- A material element with a fully transparent fill draws a neutral 94% tint whenever the blur mode is
  not active (`system_material::fallback_fill`). See "Region" for the guard.
- `WindowBackdrop::Blur` clears a transparent window to an opaque fallback when it cannot activate
  (`needs_opaque_fallback`), which is the opposite of the issue's fallback rule, and its region knows
  nothing of Rex's rounded corners. That is why the plan uses `El::system_material` instead.

## Research: what each desktop can do

"Client protocol" is what Rex can use to ask for blur behind its own window. "Strength" is who
decides how strong it is.

| Desktop | Client protocol | Since | Strength | Notes |
| --- | --- | --- | --- | --- |
| KDE Plasma (Wayland) | `ext-background-effect-v1`; `org_kde_kwin_blur` before that | ext: KWin 6.7. kde-blur: Plasma 5 | System Settings, Desktop Effects, Blur (strength and noise) | KWin adds the capability when its Blur effect loads and removes it when the effect is turned off, so the state is honest. [1][2][3][11] |
| Hyprland | `ext-background-effect-v1` | 0.56.0 at the latest (merged 2026-05-16, after 0.55.2) | `decoration.blur` in the user's config (size, passes, ...) | Always advertises `blur`, even with `decoration.blur.enabled` off, when nothing is drawn. With it on (the default) Hyprland already blurs every translucent window that asks for nothing. A client region clips that blur. [1][4][5] |
| GNOME (Mutter) | `ext-background-effect-v1` | 51 | Shell policy (defaults: radius 24, saturation 1.25, noise 0.015); no user setting found | Before 51: nothing an app can ask for. [1][6][7] |
| niri | `ext-background-effect-v1` | 26.04 | Global `blur {}` section in the user's config | Follows the requested shape exactly. "Xray" is on by default, so the blur shows the wallpaper, not the windows underneath, unless the user sets `xray false`. [1][8] |
| COSMIC | `ext-background-effect-v1` | 1.11.0 | The theme's "frosted" setting | [1][9] |
| sway | none | | | No blur in wlroots' scene graph. [1][9] |
| SwayFX | none | | `blur enable` and friends in the user's config, global | Blurs translucent windows by its own switch; no client protocol. [10] |
| labwc, river, Weston, Cage | none | | | [1] |
| Wayfire | none | | Blur plugin options | The plugin blurs windows matching its `blur_by_default` criteria. [9] |
| KWin on X11 | `_KDE_NET_WM_BLUR_BEHIND_REGION` window property | long-standing | As Plasma Wayland | Plasma 6.8 (2026-10-14) removed the X11 session; 6.7 is supported into early 2027. [11][12] |
| picom | Its own config. The KDE property only narrows the region | property: merged 2026-09-22, in no release yet (latest is v13) | picom config | `blur-background` in config or a rule decides whether a window is blurred. [13][14] |
| xfwm4, Openbox, other X11 | none | | | |
| X11 with no compositing manager | none | | | Background opacity is already drawn opaque there. |
| macOS | AppKit views, or the private `CGSSetWindowBackgroundBlurRadius` | | App, only through the private call | Out of first scope; see "Later". [15][16] |
| Windows 11 | DWM system backdrop (Acrylic, Mica) | 22H2 | System | Out of first scope. |

Facts that drive the design:

1. `ext-background-effect-v1` is version 1, staging, since wayland-protocols 1.45. It has one
   capability bit (`blur`) and one request (`set_blur_region`). "The blur algorithm is subject to
   compositor policies." No radius, saturation or tint, and no pending change adds one. [1][9]
   The same holds for `org_kde_kwin_blur`.
2. Ghostty reached the same conclusion: "On Linux, the exact blur intensity is ignored and any
   positive integer or `true` value will enable background blur." [17]
3. Hyprland has no private client protocol for blur. `hyprland-surface-v1` sets opacity and a visible
   region only. [9] Everything else is the user's config.
4. On Hyprland, SwayFX, Wayfire and picom the desktop may blur a translucent window that never asked.
   Rex cannot see that and must not claim or fight it.

Checked on this machine (packages and protocol files only, no connection to the session):
Hyprland 0.57.2 and KWin 6.8.4 both carry `ext_background_effect_manager_v1`; labwc 0.20.3 does not;
`/usr/share/wayland-protocols/staging/ext-background-effect/ext-background-effect-v1.xml` is version 1.

## Design

### 1. Capability, through the platform interface

New `src/app/platform/chrome/blur.rs`, beside `buttons.rs`. No `cfg` at a call site.

```rust
/// Whether Background blur is offered at all: Linux, where Background opacity is.
pub const BLUR_WINDOW: bool = cfg!(target_os = "linux");

pub enum Blur {
    /// The app sets the strength. No Linux desktop today; kept for macOS.
    Strength,
    /// Rex asks, the desktop draws and sets the strength.
    OnOff,
    /// The desktop blurs windows by its own rules. Rex cannot ask; `Advice` names the desktop.
    DesktopRules(Advice),
    /// No blur here.
    Unavailable(Why), // NoBlur, NoCompositor, SoftwareRendering
}

pub struct Facts { pub asked: bool, pub composited: bool, pub wayland: bool, pub desktop: Desktop }
pub fn state(facts: Facts) -> Blur            // pure, unit-tested as a table
pub fn desktop() -> Desktop                   // reads the environment; Unknown in tests and off Linux
```

Where the facts come from:

| Fact | Source | Re-checked |
| --- | --- | --- |
| `asked` (Rex can ask) | `cx.window_backdrop_supported(WindowBackdrop::Blur)`, read in `view` and kept in a `Cell` on `Workspace`, as `cursor_blink.reduced_motion` is | By Rune, on every capability event (KWin's Blur effect toggled, GPU handover) |
| `composited` | `Workspace::window_composited` (today's `platform::chrome::composited`) | As today: launch, setting change, each focus gain |
| `desktop` | `XDG_CURRENT_DESKTOP`, `HYPRLAND_INSTANCE_SIGNATURE`, `SWAYSOCK`, `NIRI_SOCKET`, `WAYFIRE_SOCKET`; on X11 "some compositing manager" | In `check_compositing`, with `composited` |
| Stage 3 only: KWin on X11 | The root window carries `_KDE_NET_WM_BLUR_BEHIND_REGION` while KWin's Blur effect runs (`announceSupportProperty`) [11] | In `check_compositing` |

`check_compositing` today runs only while the window wants transparency. Blur is only drawn below
100% opacity, which already implies that, so its condition does not change.

The mapping:

| Situation | State | Settings says |
| --- | --- | --- |
| Wayland, protocol offered, GPU surface | `OnOff` | "Blurs what is behind the window. The desktop sets the strength." |
| Wayland, no protocol, sway | `DesktopRules(Sway)` | "sway has no blur. SwayFX blurs windows from its own config." |
| Wayland, no protocol, Wayfire | `DesktopRules(Wayfire)` | "Wayfire's blur plugin decides which windows are blurred." |
| Wayland, no protocol, Hyprland (before 0.56) | `DesktopRules(Hyprland)` | "Hyprland blurs see-through windows from its own config." |
| X11 with a compositing manager | `DesktopRules(X11)` | "On X11 the compositing manager decides. See the docs for picom." |
| Wayland, no protocol, anything else | `Unavailable(NoBlur)` | "This desktop provides no blur. The background stays see-through." |
| X11, no compositing manager | `Unavailable(NoCompositor)` | "This desktop provides no blur." (opacity is already opaque) |
| CPU painter | `Unavailable(SoftwareRendering)` | "Not available with software rendering." |

Exact wording is for review; each line must fit the 48 pt row at 640 pt. PR 1 may ship the generic
`NoBlur` sentence for every `DesktopRules` case and leave the named ones to PR 2.

Two cases where `OnOff` is shown and nothing may blur. Both go in the docs, not in Settings:

- Hyprland with `decoration.blur.enabled` off: the capability is advertised regardless. [5]
- niri with its default xray: blur is of the wallpaper only. [8]

### 2. Region

**Decision: one region, the window's own shape.** The compositor blurs what is behind the surface;
everything Rex draws lands on top, sharp. So "blur only the translucent surfaces" and "blur the whole
window" look identical: under an opaque pixel (text, cursor, floating layer, popover, opaque cell) the
blur is covered. The only place the region's shape is visible is where Rex draws nothing at all, which
is outside a rounded corner. One region is also stable from frame to frame, so terminal output causes
no protocol traffic.

How:

- `view` (`src/app/mod.rs`) adds `.system_material(rune::SystemMaterial::Popover)` to the window
  element (`input::TERMINAL_FOCUS`), which already carries the ground fill at the window's opacity.
  The translucent fill is Rune's signal to request blur and is drawn unchanged as the tint.
- It is attached only when all hold: `BLUR_WINDOW`, the setting is on, `Workspace::background_opacity()`
  is below 1 (which already means composited), and `asked`. Otherwise the element is exactly today's,
  so the default and the fallback are today's frames, byte for byte.
- **Rounded corners:** Rune takes the region's radius from the element's own corner radius, not from
  `clip_rounded`. So when `rounded` holds, the element also gets `.radius(WINDOW_RADIUS)`. Maximized,
  full screen and tiled windows are already square in `view`, so their region is one rectangle.
- **Resize, scale, zoom:** Rune rebuilds the region from the painted rect each frame and sends it only
  when the quantized logical region changes. The window element sits outside the interface zoom, so
  the radius is in window points as the protocol wants.
- **Opacity 0%:** with the material attached, clamp the ground's alpha to at least 1/255 so Rune's
  neutral fallback tint can never appear in a frame where the blur mode is not active (capability
  revoked mid-frame, `RUNE_SYSTEM_MATERIAL=off`, headless).
- Background opacity for coloured cells, the inactive-pane veil, the find apron and floating layers
  need no change: they all draw on top of the same surface.

To verify in stage 0, with a fallback for each:

| Risk | Check | If it fails |
| --- | --- | --- |
| `.radius` together with `clip_rounded` changes the antialiased edge | Compare `rounded_window_corners_draw` with blur on and off | Put fill, radius and material on an inert first child of the window element instead |
| Rune's spans follow a circular arc; Rex's corner is a continuous curve, so up to about 1 pt of blur may show outside the curve | Pixel check of the four corner regions on Hyprland | Request a radius 1 pt larger through that dedicated child |
| The `SrcAtop` children of #392 behave differently once the parent is a material | `opacity_tests.rs` CPU alpha checks with the material attached | Same dedicated child, as a sibling before `root` |

### 3. What vendor/rune needs

| Stage | Rune change | New crates | `Cargo.lock` |
| --- | --- | --- | --- |
| PR 1 (Wayland) | none | none | unchanged |
| PR 2 (advice, docs) | none | none | unchanged |
| Stage 3 (X11 property) | none: `App::on_window` and `WindowHandle::with_raw_handle` are public | none (`x11rb` is already Rex's) | unchanged |

A patch becomes necessary only if stage 0 finds a defect in Rune's toplevel path. Then it is a
minimal fix under `src/platform/wayland/backdrop/`, with its own entry in `vendor/rune/README.md`
(what, why, files, how to drop it) and Rune's `backdrop` tests added to the README's filter list.

Not used, on purpose: winit's `Window::set_blur` (KDE-only on Wayland, a fixed private-API radius on
macOS) and `WindowBackdrop::Blur` (square region, opaque fallback).

### 4. Settings

**Persistence.** `interface.background_blur`: whole percent, 0 to 200, default 0 and omitted at 0,
the official macOS client's range. Lenient like `background_opacity`: a non-number reads as 0, values
are clamped, `normalize` clamps again. Merged saves keep it.

**Control (recommended).** A switch on desktops in state `OnOff`, because a 0 to 200% stepper would
offer 199 values that do the same thing. On writes 100, off writes 0. A hand-edited or imported value
such as 150 reads as on and is kept until the switch is used. When a platform reaches `Strength`
(macOS), the same key drives a stepper in 10% steps with Reset. This is a recorded departure from the
official client, with its reason, as PRODUCT.md asks.

**Placement.** Settings, Interface, Appearance, directly after **Background opacity for coloured
cells** (`src/app/settings_view.rs`, inside the existing `TRANSLUCENT_WINDOW` block, behind
`BLUR_WINDOW`).

| Condition | Row |
| --- | --- |
| Background opacity at 100% | Not drawn; `settings_nav::index_row("Background blur", "Available when Background opacity is below 100%.")`, as the coloured-cells row does |
| Below 100%, `OnOff` | Label, helper, switch |
| Below 100%, any other state | Label, the state's sentence as helper, the switch dimmed and out of the Tab order, with the sentence as its tooltip. The saved value is shown and never changed by the desktop's state, so one `workspace.json` works across two sessions (Hyprland and sway on one machine). |

Toggle handler: flip, `save`, `tx.instant()`. No `set_window_transparent` call: the window is already
transparent whenever the row is live.

**Search.** "Background blur" with the helper as its detail, found at any opacity.

**Docs in the same PR.** `docs/configuration.md` (a "Background blur" paragraph with the desktop table
and the how-to below), `DESIGN.md` (one bullet after Background opacity), `AGENTS.md` (one note beside
the #392 note), `docs/parity-rules.md` (ledger row: built as on or off on Linux; strength not built),
README only if it lists appearance settings.

How-to for the docs. Every snippet must be run on the named version before it is published; they
are drafts.

- **Hyprland 0.56+:** works when `decoration.blur.enabled` is on (the default). With Rex's setting off
  Hyprland still blurs see-through windows itself; to stop that for Rex only:
  `hl.window_rule({ match = { class = "^dev\\.shuv\\.rex-rune$" }, no_blur = true })`. [4]
- **niri 26.04+:** blur of the windows underneath needs
  `window-rule { match app-id="^dev\\.shuv\\.rex-rune$"; background-effect { xray false } }`. [8]
- **KDE Plasma:** strength and noise are in System Settings, Desktop Effects, Blur.
- **SwayFX:** `blur enable` in its config. sway itself has none. [10]
- **Wayfire:** enable the blur plugin. [9]
- **picom (X11):** `blur-background = true` with a `blur-method`, or a rule matching class
  `dev.shuv.rex-rune` (confirm the class with `xprop`). [14]
- **GNOME before 51, labwc, river, xfwm4:** none.

### 5. Tests

**Headless (CI).**

- `src/settings/interface.rs`: default 0, omitted at 0, clamps, invalid values, disk round trip,
  merged save.
- `src/app/platform/chrome/blur.rs`: `state` over the whole table above; `desktop` parsing of
  `XDG_CURRENT_DESKTOP` lists.
- New `src/app/blur_tests.rs`, built on `opacity_tests.rs`'s helpers with
  `rt.set_transparent(true)` and `rt.set_window_backdrop_supported(WindowBackdrop::Blur, true)`:
  - Default, and opacity below 100% with blur off: `rt.system_materials()` is empty.
  - On, below 100%, supported: exactly one material, the window's rect, radius `WINDOW_RADIUS` times
    the scale while rounded and floating, 0 when maximized, full screen, tiled or corners off.
  - On at 100% opacity, on but unsupported, on without a compositor: no material.
  - CPU-painted pixels with the material attached equal those without it, at 50% and at 0% opacity and
    with rounded corners (Rex draws nothing differently; the 0% case pins the tint guard).
  - Capability revoked between frames: the material goes, pixels stay those of plain opacity.
  - Settings: placement, search at 100% opacity, each state's sentence, the dimmed switch, the toggle
    writing 100 and removing the key, a saved 150 surviving until toggled, the 640 by 480 fit, and no
    host command sent by any of it.
  - Capture `background_blur_settings_draw` (`--ignored`, `REX_TEST_SNAP_DIR`), run alone.

**Live, private: new `scripts/background-blur-private.py`.** Same contract as
`background-opacity-private.py`, whose `Fixture` it reuses: its own Rex server on a scratch socket,
private HOME, XDG and runtime folders under `TMPDIR`, removed at the end; child environments scrubbed
of `WAYLAND_DISPLAY`, `DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`, `SWAYSOCK` and the session bus; no
container, no host bind, no root. A leg whose compositor is not installed is skipped by name.

Two kinds of proof:

- **Protocol** (`WAYLAND_DEBUG=client`, as `wayland-input-purpose-private.py` reads it): with the
  setting off, zero `ext_background_effect` and zero `org_kde_kwin_blur` requests; with it on,
  one `get_background_effect`, a `set_blur_region` whose rect count matches square or rounded, a new
  region after a resize, none on an idle frame.
- **Pixels:** a high-contrast striped backdrop behind the window (a full-screen `foot` printing a
  block pattern, so no new tool). Through the translucent background the stripe contrast must fall
  below a threshold when blurred and stay high when not; outside a rounded corner it must stay high.

| Leg | Desktop | Proves |
| --- | --- | --- |
| `hyprland` | Headless Hyprland (`HYPRLAND_HEADLESS_ONLY=1`, as Hyprland's own tester starts it [18]), private config with blur on, `grim` | Protocol and pixels, square and rounded |
| `hyprland-off` | The same with `decoration.blur.enabled` off | Unblurred see-through fallback when the desktop does not draw |
| `kwin` | `kwin_wayland --virtual` under `dbus-run-session` | Protocol, including the capability. Pixels only if a private screenshot route works (KWin has no screencopy; its D-Bus screenshot is restricted to authorised desktop files). |
| `labwc`, `sway` | Headless wlroots, as today | No protocol: zero requests, pixels equal the opacity script's, stripes sharp |
| `x11-composited` | Xvfb with xfwm4 | Unchanged transparency, no X11 property set |

Limits, stated in the script's docstring: compositor blur needs GL in the compositor, so the
`hyprland` and `kwin` legs run on a workstation with a GPU or llvmpipe, not on hosted CI; Rune needs
a surface with alpha, so the notes on `VK_DRIVER_FILES` in `AGENTS.md` apply. GNOME, niri and COSMIC
have no headless leg; they get a manual checklist (a VM or the owner's own session, run by the
owner): on, off, resize, maximize, rounded corners, effect toggled in the desktop's settings.

### 6. Rollout

| Stage | Scope | Size | Risk |
| --- | --- | --- | --- |
| **0. Spike** (no merge) | On headless Hyprland and virtual KWin: Rune's own `examples/material_check.rs` (run from an upstream checkout at `b6370e54`, as `vendor/rune/README.md` describes for tests), then a throwaway branch with the few lines in `view`. Settles whether Rune's toplevel path works, the three risks in "Region" and the capture route for KWin. | Half a day | This is where the unknowns are |
| **PR 1. Wayland** | Setting and persistence, `platform::chrome::blur`, the material on the window element, Settings row and search, generic fallback sentence, docs, headless tests, the script's `hyprland`, `kwin`, `labwc` and `sway` legs. Covers KWin (5.x to 6.8), Hyprland 0.56+, GNOME 51+, niri 26.04+, COSMIC 1.11+. | About 250 lines of Rust, 450 of tests, 300 of Python, docs | Medium-low. Rune's toplevel path is unconfirmed upstream; corner fidelity. No server, protocol or default-path change. |
| **PR 2. Named desktops** | `Desktop` detection and the `DesktopRules` sentences, the how-to checked on each named version, the read-only Hyprland check and the niri xray sentence (decisions 4 and 7), and `--background-blur` if decision 5 says yes. | About 150 lines with tests, docs | Low |
| **3. X11 property** (deferred by the owner) | `_KDE_NET_WM_BLUR_BEHIND_REGION` on Rex's X11 window: KWin on X11 (Plasma 6.7 and older) and picom builds after 2026-09-22. Window id through `App::on_window`, reapplied after the recreation `set_window_transparent` causes on X11, rects in device pixels rebuilt on resize, deleted when off. A picom leg under Xvfb. | About 250 lines with tests, 150 of Python | Low-medium, and shrinking value: Plasma 6.8 has no X11 session, picom's support is unreleased |
| **Later** (macOS deferred by the owner) | macOS and Windows, each after Background opacity exists there (`TRANSLUCENT_WINDOW` is Linux-only today). macOS strength needs the private `CGSSetWindowBackgroundBlurRadius` (what Ghostty and Alacritty use; Rune's winit already links it; breaks without notice and is refused by the Mac App Store) or settles for `NSVisualEffectView` through `El::system_material`, which has no strength. Windows has Acrylic through Rune's `WindowBackdrop`. [15][16] | Not estimated | Its own plan |

What we will not do:

- Write, edit or reload a compositor's configuration, or send it commands (`hyprctl eval`, `swaymsg`,
  KWin scripts) to turn blur on or change its strength. Those settings are global and the person's.
- Fake it: capture the screen and blur it in the client, or pass off `El::backdrop_blur` (which blurs
  Rex's own content) as background blur.
- Force blur off against the desktop's rules when the setting is off (see question 2).
- Offer strength, xray, saturation or noise controls on Linux while no protocol carries them.
- Drive GNOME extensions such as Blur my Shell.
- Send anything to a Rex server, or change the declared terminal theme.

## Stage 0 results (2026-12-19)

Run on shuvdev with private compositors only (own HOME, XDG and runtime folders, scrubbed
environment), with a throwaway build that put the material on the window element.

- **Rune's toplevel path works; no vendor/rune patch.** With `WAYLAND_DEBUG=client`, the client
  sends one `ext_background_effect_manager_v1.get_background_effect` and a `set_blur_region` for
  the toplevel on Hyprland 0.57.2 and KWin 6.8.4, and a new region after each resize, none on idle
  frames. `Cx::window_backdrop_supported` reads false for the first frames and true once the
  protocol is bound. KWin 6.8.4 advertised `ext_background_effect_manager_v1` only, with
  capability 1. With the setting off, zero blur requests on both.
- **`HYPRLAND_HEADLESS_ONLY` does not exist in Hyprland 0.57.2.** Started that way, Hyprland
  still tries its DRM backend, which opened a logind seat for the spike's own session and
  enumerated input devices before aborting (the owner's session was unaffected). The working
  route is Hyprland nested in a private headless labwc (`WLR_RENDERER=gles2`, for a render node)
  with `LIBSEAT_BACKEND` naming no backend, so the DRM backend fails before opening anything.
  Its IPC socket needs a runtime path under about 27 bytes, so the script works without IPC.
- **Hyprland marks every toplevel tiled on all four edges** (`XDGShell.cpp`), so Rex's window is
  square on Hyprland whatever Rounded window corners says, and its region is one rectangle.
  Rounded regions are checked on KWin, where a floating window is not tiled.
- **Hyprland blurs see-through windows with or without the request** while `decoration.blur` is
  on (`CWindow::shouldBlur`), so pixels cannot tell Rex's setting on from off there; the protocol
  can. With `decoration.blur.enabled` off the request is still sent and nothing is blurred. The
  `no_blur` window rule stops both (checked: stripes stay sharp with the rule and the setting
  off).
- **Pixels: possible on both.** `grim` works on nested Hyprland. KWin's ScreenShot2 D-Bus
  interface works on a private `kwin_wayland --virtual` when a private desktop file names the
  capturing interpreter (`X-KDE-DBUS-Restricted-Interfaces`), on a private bus with no service
  directories (`dbus-run-session` activated gvfsd and the document portal on the first try,
  which then outlived the run). Over black and white stripes seen through a 50% ground, the
  stripes vary by about 1 level of grey blurred and 48 unblurred.
- **Region risk 1 (radius with `clip_rounded`):** no change. Rex's pixels at the rounded edge are
  identical with and without `.radius` and the material, live on KWin and in the CPU painter
  (`blur_tests.rs`). No dedicated child needed.
- **Region risk 2 (circular spans against the continuous curve):** the spans lie inside Rex's
  curve, not outside it: at the top-left corner Rex's antialiased edge starts at x = 8 on the
  first row and the region at x = 12, so no blur shows outside the window and up to 4 px of
  antialiased edge stays unblurred. Without `.radius` the square region's blur shows grey outside
  the curve (corner pixel 108 against the backdrop's 36), so the radius is needed and kept. No
  larger radius requested.
- **Region risk 3 (`SrcAtop` children under a material parent):** no change in the CPU painter;
  every pixel of a translucent window with panes, toolbar and sidebar is identical with and
  without the material at 50% and 85%, and within 1/255 at 0% (the tint guard).

## Owner decisions (2026-12-18)

1. **Switch on Linux (accepted).** A switch, with the 0 to 200 value kept in the file for later
   platforms and parity.
2. **Off sends nothing (accepted).** Today's behaviour; Hyprland, SwayFX and picom users keep the blur
   their desktop already applies.
3. **X11 (stage 3): deferred.** Not built now; revisit only on request.
4. **Read-only Hyprland check (accepted).** Rex may read `decoration:blur:enabled` over Hyprland's IPC
   socket, read-only, so Settings can say "Hyprland's blur is off". Lands in PR 2.
5. **`--background-blur` launch option: still open.** Not part of PR 1; decide before PR 2.
6. **macOS: deferred.** No choice between the private API and AppKit materials until macOS has
   Background opacity and its own plan.
7. **niri xray (accepted: name it).** Settings names niri's wallpaper-only default when the desktop is
   niri (PR 2), in addition to the docs note.

## Sources

1. Protocol text and compositor support table (KWin 6.7, Hyprland 0.57.2, Mutter 51, niri 26.04,
   COSMIC 1.11.0; not Sway, labwc, river, Wayfire, Weston): <https://wayland.app/protocols/ext-background-effect-v1>
2. Plasma 6.7 added the protocol; GNOME 51 merged it: <https://www.phoronix.com/news/GNOME-Mutter-Background-Blur>
3. KDE's older protocol, version 1, region only (also `/usr/share/plasma-wayland-protocols/blur.xml`): <https://wayland.app/protocols/kde-blur>
4. Hyprland window rules (`no_blur`, Lua syntax) and `decoration.blur.enabled` defaulting to true:
   <https://github.com/hyprwm/hyprland-wiki/blob/main/content/configuring/core/rules/window-rules.md> and
   <https://github.com/hyprwm/hyprland-wiki/blob/main/content/configuring/core/config-options.md>
5. Hyprland's implementation: capability always sent (`src/protocols/BackgroundEffect.cpp`), blur
   decision (`CWindow::shouldBlur` in `src/desktop/view/window/Window.cpp`), region clipping
   (`src/render/OpenGL.cpp`), first commit 7d1e481bb of 2026-05-16: <https://github.com/hyprwm/Hyprland/tree/main/src/protocols>
6. Mutter NEWS, 51.beta "Add ext-background-effect-v1 blur support", 51.rc "Add background effect policy": <https://github.com/GNOME/mutter/blob/main/NEWS>
7. Mutter's blur parameters are the compositor's: <https://mutter.gnome.org/meta/method.Compositor.set_background_blur_params.html>
8. niri window effects (since 26.04, exact shape, xray default): <https://github.com/YaLTeR/niri/blob/main/docs/wiki/Window-Effects.md>
9. Desk research of 2026-12-08 with primary sources for wlroots compositors, COSMIC, Wayfire and
   `hyprland-surface-v1`: <https://github.com/ellaboevans/focal/blob/main/docs/linux-research/03-wayland-protocols-and-wlroots.md>
10. SwayFX blur commands: <https://github.com/WillPower3309/swayfx>
11. KWin's Blur effect: the X11 property and its announcement on the root window, and
    `addBlurCapability` / `removeBlurCapability` for the Wayland protocol: <https://invent.kde.org/plasma/kwin/-/blob/master/src/plugins/blur/blur.cpp>
12. Plasma 6.8 is Wayland-only; 6.7 supported into early 2027: <https://blogs.kde.org/2025/11/26/going-all-in-on-a-wayland-future/> and <https://www.heise.de/en/news/KDE-Plasma-6-8-offers-only-Wayland-session-11488486.html>
13. picom support for the KDE property, merged 2026-09-22: <https://github.com/yshui/picom/pull/1542> (request: <https://github.com/yshui/picom/issues/1099>)
14. picom's unified `rules` with `blur-background`: <https://github.com/yshui/picom/issues/1284>
15. The private macOS call and App Store rejection: <https://github.com/rust-windowing/winit/issues/4205>
16. Ghostty's macOS radius and glass values: <https://github.com/ghostty-org/ghostty/blob/main/src/config/Config.zig>
17. Ghostty's `background-blur` reference: <https://ghostty.org/docs/config/reference>
18. Hyprland's tester starts it with `HYPRLAND_HEADLESS_ONLY=1`: <https://github.com/hyprwm/Hyprland/blob/main/hyprtester/src/main.cpp>

In the tree: `vendor/rune/crates/rune/src/platform/wayland/backdrop/` (`policy.rs`, `region.rs`,
`wire.rs`), `src/window/backdrop.rs`, `src/el/backdrop.rs`, `src/system_material/mod.rs`,
`src/runtime/paint/build/cold.rs`; Rex's `src/app/platform/chrome.rs`, `src/app/mod.rs` (`view`),
`src/app/workspace.rs` (`background_opacity`, `check_compositing`, `transparent_window`),
`src/app/settings_view.rs` (`appearance`), `src/settings/interface.rs`.
