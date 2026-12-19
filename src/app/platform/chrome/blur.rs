//! Background blur (#456): whether the desktop blurs what is behind a translucent window
//! when Rex asks it to.
//!
//! Wayland carries no strength: `ext-background-effect-v1` and `org_kde_kwin_blur` take a
//! region and nothing else, so on Linux the setting is on or off and the desktop sets how
//! strong the blur is. Rune makes the request (`El::system_material`) and reports whether the
//! compositor offers either protocol (`Cx::window_backdrop_supported`).

/// Whether Background blur is offered at all: Linux, where Background opacity is
/// ([`super::TRANSLUCENT_WINDOW`]).
pub const BLUR_WINDOW: bool = cfg!(target_os = "linux");

/// What the desktop does with Rex's request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blur {
    /// Rex asks, the desktop draws the blur and sets its strength.
    OnOff,
    /// No blur here; the window stays see-through or opaque as Background opacity has it.
    Unavailable(Why),
}

/// Why there is no blur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The desktop offers no blur protocol (or Rex runs where Rune has none: X11, software
    /// rendering).
    NoBlur,
    /// Nothing behind the window shows: X11 with no compositing manager.
    NoCompositor,
}

/// What [`state`] decides from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Rune can ask this desktop for blur behind the window
    /// (`Cx::window_backdrop_supported(WindowBackdrop::Blur)`).
    pub asked: bool,
    /// The desktop shows what is behind the window (`Workspace::window_composited`).
    pub composited: bool,
}

/// The state Settings shows and the window follows.
pub fn state(facts: Facts) -> Blur {
    if !BLUR_WINDOW {
        Blur::Unavailable(Why::NoBlur)
    } else if !facts.composited {
        Blur::Unavailable(Why::NoCompositor)
    } else if facts.asked {
        Blur::OnOff
    } else {
        Blur::Unavailable(Why::NoBlur)
    }
}

impl Blur {
    /// The sentence under the setting's label: one line at 640 pt
    /// (`blur_tests::the_row_fits_the_smallest_window`).
    pub fn sentence(self) -> &'static str {
        match self {
            Blur::OnOff => "The desktop draws the blur and sets its strength.",
            Blur::Unavailable(Why::NoBlur) => "This desktop has no blur to offer.",
            Blur::Unavailable(Why::NoCompositor) => "No compositor here, so the window is opaque.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_follows_the_table() {
        let cases = [
            // (asked, composited) -> state
            ((true, true), Blur::OnOff),
            ((false, true), Blur::Unavailable(Why::NoBlur)),
            ((true, false), Blur::Unavailable(Why::NoCompositor)),
            ((false, false), Blur::Unavailable(Why::NoCompositor)),
        ];
        for ((asked, composited), want) in cases {
            let got = state(Facts { asked, composited });
            if BLUR_WINDOW {
                assert_eq!(got, want, "asked {asked}, composited {composited}");
            } else {
                assert_eq!(got, Blur::Unavailable(Why::NoBlur));
            }
        }
    }

    #[test]
    fn every_state_has_its_own_short_sentence() {
        let states = [
            Blur::OnOff,
            Blur::Unavailable(Why::NoBlur),
            Blur::Unavailable(Why::NoCompositor),
        ];
        let sentences: std::collections::HashSet<_> = states.iter().map(|s| s.sentence()).collect();
        assert_eq!(sentences.len(), states.len());
        for sentence in sentences {
            assert!(sentence.len() <= 52, "{sentence:?} is too long for the row");
            assert!(!sentence.contains('\u{2014}'), "{sentence:?}");
        }
    }
}
