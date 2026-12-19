//! Background blur (#456): `interface.background_blur`, its Settings row, the material on the
//! window element (only when on, translucent and offered), pixels unchanged by it, and nothing
//! sent to a server.
use super::header_fading_tests::{element, settle};
use super::opacity_tests::{disk_json, over_backdrop, press_key_target, render_cpu};
use super::pane_verb_tests::{Camera, framed_terminal, rect};
use super::*;
use crate::app::panel::SettingsSection;
use crate::app::platform::chrome::{
    WINDOW_RADIUS,
    blur::{BLUR_WINDOW, Blur, Why},
};
use rune::WindowBackdrop;
use serde_json::Value;

const LABEL: &str = "Background blur";

struct Look {
    opacity: f32,
    blur: u16,
    offered: bool,
    rounded: bool,
}

const ON: Look = Look {
    opacity: 0.5,
    blur: 100,
    offered: true,
    rounded: false,
};

/// A one-pane window with `look`, on a transparent surface, settled.
fn window(look: Look, scale: f32) -> (Runtime<Workspace>, flume::Receiver<HostCommand>) {
    let (mut ws, sent) = tabbed_workspace("single");
    let (sender, _sent) = flume::unbounded();
    framed_terminal(&mut ws, "block:a", &sender, b"$ ls\r\nCargo.toml  src");
    ws.settings.interface.background_opacity = look.opacity;
    ws.settings.interface.background_blur = look.blur;
    ws.settings.interface.rounded_window_corners = look.rounded;
    let mut rt = Runtime::new(ws, view, (960., 600.), rune::Env::new(true, scale));
    rt.set_transparent(true);
    rt.set_window_backdrop_supported(WindowBackdrop::Blur, look.offered);
    settle(&mut rt);
    (rt, sent)
}

fn shows(rt: &Runtime<Workspace>, needle: &str) -> bool {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .any(|t| t.contains(needle))
}

fn materials(rt: &Runtime<Workspace>) -> Vec<rune::MaterialDraw> {
    rt.system_materials().to_vec()
}

#[test]
fn the_window_asks_for_blur_only_when_on_translucent_and_offered() {
    // The default, and every way short of all three, asks for nothing.
    for (name, look) in [
        (
            "default",
            Look {
                opacity: 1.,
                blur: 0,
                offered: true,
                rounded: false,
            },
        ),
        ("off", Look { blur: 0, ..ON }),
        ("opaque", Look { opacity: 1., ..ON }),
        (
            "not offered",
            Look {
                offered: false,
                ..ON
            },
        ),
    ] {
        let (rt, _) = window(look, 1.);
        assert!(materials(&rt).is_empty(), "{name}: no material");
    }
    // No compositor: Background opacity draws opaque, so nothing is asked either.
    let (mut rt, _) = window(ON, 1.);
    rt.update(|s, tx| {
        s.window_composited = false;
        tx.instant();
    });
    settle(&mut rt);
    assert!(materials(&rt).is_empty(), "no compositor: no material");

    if !BLUR_WINDOW {
        let (rt, _) = window(ON, 1.);
        assert!(materials(&rt).is_empty());
        return;
    }
    // On, translucent and offered: one material, the window's own rect, square or rounded.
    for (scale, rounded) in [(1., false), (1., true), (2., true), (1.5, false)] {
        let (rt, _) = window(Look { rounded, ..ON }, scale);
        let all = materials(&rt);
        assert_eq!(all.len(), 1, "scale {scale}, rounded {rounded}: {all:?}");
        let draw = &all[0];
        let (w, h) = rt.viewport();
        assert_eq!(draw.rect[..2], [0., 0.]);
        assert!(
            (draw.rect[2] - w * scale).abs() < 1. && (draw.rect[3] - h * scale).abs() < 1.,
            "the whole window: {:?} for {w}x{h} at {scale}",
            draw.rect
        );
        let radius = if rounded { WINDOW_RADIUS * scale } else { 0. };
        assert!(
            (draw.radius - radius).abs() < 0.01,
            "radius {} at scale {scale}, rounded {rounded}",
            draw.radius
        );
        assert_eq!(draw.continuous, rounded);
    }
    // Maximized, full screen or tiled (as Hyprland reports every window): square, as the
    // window is.
    for state in ["maximized", "full screen", "tiled"] {
        let (mut rt, _) = window(
            Look {
                rounded: true,
                ..ON
            },
            1.,
        );
        match state {
            "maximized" => rt.set_maximized(true),
            "full screen" => rt.set_full_screen(true),
            _ => rt.set_window_manager_state(
                rune::WindowManagerState::default().with_tiled_edges(Some(rune::TiledEdges::ALL)),
            ),
        }
        settle(&mut rt);
        let all = materials(&rt);
        assert_eq!(all.len(), 1, "{state}");
        assert_eq!(all[0].radius, 0., "{state}");
        assert!(!all[0].continuous, "{state}");
    }
}

#[test]
fn the_material_changes_no_pixel_rex_draws() {
    if !BLUR_WINDOW {
        return;
    }
    let pixels = |look: Look| {
        let (mut rt, _) = window(look, 1.);
        rt.update(|s, _| {
            for t in s.terminals.values_mut() {
                t.draw_anyway(std::time::Instant::now() + std::time::Duration::from_secs(10));
            }
        });
        settle(&mut rt);
        let blurred = !materials(&rt).is_empty();
        (render_cpu(&rt).0, blurred)
    };
    for (opacity, rounded) in [
        (0.5, false),
        (0.5, true),
        (0.85, true),
        (0., true),
        (0., false),
    ] {
        let (plain, asked) = pixels(Look {
            opacity,
            blur: 0,
            rounded,
            ..ON
        });
        assert!(!asked);
        let (blurred, asked) = pixels(Look {
            opacity,
            rounded,
            ..ON
        });
        assert!(asked, "{opacity} rounded {rounded}: asked");
        assert_eq!(plain.len(), blurred.len());
        // The ground keeps 1/255 under a material at 0%, so Rune's neutral tint never shows.
        let slack = if opacity == 0. { 1 } else { 0 };
        let worst = plain
            .iter()
            .zip(&blurred)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(
            worst <= slack,
            "{opacity} rounded {rounded}: a pixel changed by {worst}"
        );
    }
}

#[test]
fn a_revoked_capability_drops_the_material_and_keeps_the_pixels() {
    if !BLUR_WINDOW {
        return;
    }
    let (mut rt, sent) = window(
        Look {
            rounded: true,
            ..ON
        },
        1.,
    );
    assert_eq!(materials(&rt).len(), 1);
    assert_eq!(rt.state.blur_state(), Blur::OnOff);
    let before = render_cpu(&rt).0;
    rt.set_window_backdrop_supported(WindowBackdrop::Blur, false);
    settle(&mut rt);
    assert!(materials(&rt).is_empty(), "revoked: no material");
    assert_eq!(rt.state.blur_state(), Blur::Unavailable(Why::NoBlur));
    assert_eq!(render_cpu(&rt).0, before, "the frame is plain opacity's");
    // Granted again, the request comes back; the setting itself never changed.
    rt.set_window_backdrop_supported(WindowBackdrop::Blur, true);
    settle(&mut rt);
    assert_eq!(materials(&rt).len(), 1);
    assert_eq!(rt.state.settings.interface.background_blur, 100);
    assert!(sent.try_iter().next().is_none());
}

fn open_appearance(rt: &mut Runtime<Workspace>) {
    rt.update(|s, tx| {
        s.perform(Intent::Settings, tx);
        s.open_section(SettingsSection::Interface);
    });
    settle(rt);
}

fn search(rt: &mut Runtime<Workspace>, query: &str) -> Vec<String> {
    rt.update(|s, _| {
        s.settings_nav.search = rune::TextEdit::new(query);
        s.settings_search_changed();
    });
    rt.state
        .settings_nav
        .hits()
        .iter()
        .map(|hit| hit.label.clone())
        .collect()
}

#[test]
fn the_settings_row_follows_opacity_and_the_desktop_and_saves_locally() {
    if !BLUR_WINDOW {
        let (mut rt, _) = window(ON, 1.);
        open_appearance(&mut rt);
        assert!(!has(&rt, "background-blur"));
        return;
    }
    // At 100% the row is not drawn but search finds it.
    let (mut rt, sent) = window(Look { opacity: 1., ..ON }, 1.);
    open_appearance(&mut rt);
    assert!(!has(&rt, "background-blur"));
    assert!(search(&mut rt, "blur").iter().any(|l| l == LABEL));
    rt.update(|s, _| {
        s.settings_nav.search = rune::TextEdit::new("");
        s.settings_search_changed();
    });

    // Below 100%, offered: a live switch right after the coloured-cells row.
    rt.update(|s, tx| {
        s.settings.interface.background_opacity = 0.85;
        s.settings.interface.background_blur = 0;
        tx.instant();
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_center("background-blur"));
    settle(&mut rt);
    let cells = rect(&rt, "background-opacity-cells");
    let blur = rect(&rt, "background-blur");
    assert!(blur[1] > cells[1], "after the coloured-cells row");
    assert!(!element(&rt, "background-blur").disabled);
    assert!(shows(&rt, Blur::OnOff.sentence()), "the on-or-off sentence");
    assert!(search(&mut rt, "blur").iter().any(|l| l == LABEL));
    rt.update(|s, _| {
        s.settings_nav.search = rune::TextEdit::new("");
        s.settings_search_changed();
    });
    settle(&mut rt);

    // On writes 100, off removes the key.
    press_key_target(&mut rt, "background-blur");
    assert_eq!(rt.state.settings.interface.background_blur, 100);
    assert_eq!(
        disk_json(&rt.state)["interface"]["background_blur"],
        Value::from(100)
    );
    assert_eq!(materials(&rt).len(), 1, "the window asks at once");
    press_key_target(&mut rt, "background-blur");
    assert_eq!(rt.state.settings.interface.background_blur, 0);
    assert!(
        disk_json(&rt.state)["interface"]
            .get("background_blur")
            .is_none()
    );
    assert!(materials(&rt).is_empty());

    // A hand-edited 150 reads as on and is kept until the switch is used.
    rt.update(|s, tx| {
        s.settings.interface.background_blur = 150;
        s.save();
        tx.instant();
    });
    settle(&mut rt);
    assert!(rt.state.background_blur_on());
    rt.update(|s, tx| s.change_background_opacity(-1, tx));
    settle(&mut rt);
    assert_eq!(
        disk_json(&rt.state)["interface"]["background_blur"],
        Value::from(150)
    );
    press_key_target(&mut rt, "background-blur");
    assert_eq!(rt.state.settings.interface.background_blur, 0);

    // Not offered: the switch is dimmed with the reason, shows the saved value and is
    // never changed by the desktop's state.
    rt.update(|s, tx| {
        s.settings.interface.background_blur = 100;
        tx.instant();
    });
    rt.set_window_backdrop_supported(WindowBackdrop::Blur, false);
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_center("background-blur"));
    settle(&mut rt);
    assert!(element(&rt, "background-blur").disabled);
    let reason = Blur::Unavailable(Why::NoBlur).sentence();
    assert!(shows(&rt, reason), "the reason is said");
    press_key_target(&mut rt, "background-blur");
    assert_eq!(rt.state.settings.interface.background_blur, 100);
    // No compositor: the reason changes, the value stays.
    rt.update(|s, tx| {
        s.window_composited = false;
        tx.instant();
    });
    settle(&mut rt);
    assert!(shows(&rt, Blur::Unavailable(Why::NoCompositor).sentence()));
    assert_eq!(rt.state.settings.interface.background_blur, 100);

    // All of it is this client's: nothing went to the host.
    assert!(sent.try_iter().next().is_none());
}

/// The element showing exactly `words`.
fn text_rect(rt: &Runtime<Workspace>, words: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.text.as_deref() == Some(words))
        .unwrap_or_else(|| panic!("missing {words:?}"))
        .rect
}

/// The whole row at 640×480 in the app's interface font: label, one-line helper and switch
/// inside the window and inside the 48 pt row, in every state the helper can say.
#[test]
fn the_row_fits_the_smallest_window() {
    use crate::app::settings_kit::ROW_WITH_HELPER;
    if !BLUR_WINDOW {
        return;
    }
    let size = (640., 480.);
    for (offered, composited) in [(true, true), (false, true), (true, false)] {
        let mut ws = workspace();
        ws.settings.interface.background_opacity = 0.85;
        ws.settings.interface.background_blur = 100;
        ws.viewport = [size.0, size.1];
        let mut rt = crate::app::fonts::test_runtime(ws, view, size, rune::Env::new(true, 1.0));
        rt.set_transparent(true);
        rt.set_window_backdrop_supported(WindowBackdrop::Blur, offered);
        rt.update(|s, _| s.window_composited = composited);
        open_appearance(&mut rt);
        rt.update(|_, tx| tx.scroll_center("background-blur"));
        settle(&mut rt);
        let sentence = rt.state.blur_state().sentence();
        let case = format!("offered {offered}, composited {composited}: {sentence:?}");
        let label = text_rect(&rt, LABEL);
        let helper = text_rect(&rt, sentence);
        let switch = rect(&rt, "background-blur");
        // One line: a second would make the helper at least twice the label's 13 pt.
        assert!(helper[3] < 20., "helper wraps ({helper:?}), {case}");
        let top = label[1].min(switch[1]) - 6.;
        let bottom = (helper[1] + helper[3]).max(switch[1] + switch[3]) + 6.;
        assert!(
            bottom - top <= ROW_WITH_HELPER + 0.5,
            "row is {} pt, {case}",
            bottom - top
        );
        assert!(
            helper[0] + helper[2] <= switch[0],
            "helper runs under the switch, {case}"
        );
        for [x, y, w, h] in [label, helper, switch] {
            assert!(w > 0. && h > 0., "{case}");
            assert!(x >= 0. && x + w <= size.0 + 1., "fits across, {case}");
            assert!(y >= 0. && y + h <= size.1 + 1., "fits down, {case}");
        }
    }
}

/// Settings → Interface → Appearance with the row: on at 85% (offered), dimmed where the
/// desktop offers no blur, absent at 100%, and at 640×480. Run alone with `REX_TEST_SNAP_DIR`.
#[test]
#[ignore = "run individually with REX_TEST_SNAP_DIR"]
fn background_blur_settings_draw() {
    if !BLUR_WINDOW {
        return;
    }
    let mut camera = Camera::new().expect("REX_TEST_SNAP_DIR");
    let dir = std::path::PathBuf::from(std::env::var_os("REX_TEST_SNAP_DIR").unwrap());
    let fonts = crate::app::fonts::load("IBM Plex Mono", &[]);
    let _families = rune::text::with_families("Inter", "IBM Plex Mono");
    for (name, size, opacity, offered) in [
        ("blur-settings-85-on", (1024., 700.), 0.85, true),
        ("blur-settings-85-unavailable", (1024., 700.), 0.85, false),
        ("blur-settings-100", (1024., 700.), 1., true),
        ("blur-settings-640", (640., 480.), 0.85, true),
        ("blur-settings-640-unavailable", (640., 480.), 0.85, false),
    ] {
        let (mut ws, _host) = tabbed_workspace("single");
        ws.settings.interface.background_opacity = opacity;
        ws.settings.interface.background_blur = 100;
        ws.viewport = [size.0, size.1];
        let mut rt = Runtime::with_text(
            ws,
            view,
            size,
            rune::Env::new(true, 1.),
            rune::text::TextSystem::new(fonts.files, fonts.families),
        );
        rt.set_transparent(true);
        rt.set_window_backdrop_supported(WindowBackdrop::Blur, offered);
        open_appearance(&mut rt);
        let anchor = if opacity < 1. {
            "background-blur"
        } else {
            "background-opacity-reset"
        };
        rt.update(|_, tx| tx.scroll_center(anchor));
        settle(&mut rt);
        let pixels = camera.snap(&mut rt, name);
        let (w, h) = (size.0 as u32, size.1 as u32);
        let shown = over_backdrop(&pixels, w as usize);
        rune::render::write_png(&dir.join(format!("{name}-over-backdrop.png")), w, h, &shown)
            .unwrap();
    }
}
