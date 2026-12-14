//! The cursor's blink (Settings → Terminal → Blink speed, off by default). One clock serves
//! the one cursor that blinks: the cursor of the pane that has the keyboard, or the Cursor
//! preview while Settings → Terminal is open. Every other cursor stays as it was: an
//! inactive pane's and an unfocused window's hollow block, copy mode's cursor, a cursor the
//! program hid, and a cursor the program asked to keep steady (DECSCUSR 2, 4 or 6, or a mode
//! 12 reset) unless Force style overrules the program.
//!
//! The poll hook owns the phase, on Rune's clock, and asks to be woken only at the next
//! phase change, so a steady cursor costs no timer and no frame. The cursor is drawn again
//! at once when something is typed into its pane, when it moves or when its row changes, and
//! blinks again half a cycle later. A blink is the cursor element there or not there in one
//! frame; it never fades.
use super::{
    panel::{PanelKind, SettingsSection},
    workspace::{HostId, Workspace},
};
use rune::Tx;
use std::{cell::Cell, time::Duration};

#[derive(Default)]
pub struct CursorBlink {
    /// The pane whose cursor blinks; none while the Settings preview does, or nothing.
    pane: Option<(HostId, String)>,
    /// When the cycle began on Rune's clock, in seconds; none begins one at the next poll.
    since: Option<f64>,
    /// Whether a cursor blinks now. The timer is armed only while it does.
    running: bool,
    /// The half of a cycle the cursor is not drawn in. Never set unless `running`.
    hidden: bool,
    /// Whether the system asked for reduced motion when the view last ran.
    pub reduced_motion: Cell<bool>,
    /// The wake the last poll asked for, on Rune's clock; none when it asked for none.
    #[cfg(test)]
    wake: Option<f64>,
}

impl CursorBlink {
    /// Whether the pane `key` leaves its cursor out of this frame.
    pub fn hides(&self, key: &(HostId, String)) -> bool {
        self.hidden && self.pane.as_ref() == Some(key)
    }

    /// Whether the Settings preview leaves its cursor out of this frame.
    pub fn hides_preview(&self) -> bool {
        self.hidden && self.pane.is_none()
    }

    /// Draw the cursor now and begin a new cycle at the next poll.
    fn restart(&mut self) {
        self.hidden = false;
        self.since = None;
    }

    /// Something was typed into the pane with the keyboard: its cursor is drawn now and for
    /// the next half cycle.
    pub fn typed(&mut self) {
        if self.running && self.pane.is_some() {
            self.restart();
        }
    }

    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running
    }

    #[cfg(test)]
    pub fn wake(&self) -> Option<f64> {
        self.wake
    }
}

/// The half of a `cycle` the cursor is drawn in, in milliseconds: the first, and the longer
/// one when the cycle is odd.
fn shown_ms(cycle: u64) -> u64 {
    cycle.div_ceil(2)
}

impl Workspace {
    /// The length of a blink in milliseconds and the pane whose cursor blinks (none: the
    /// Settings preview), or none when no cursor blinks now. A cursor blinks only in a
    /// focused window that is on screen, without the system's reduced motion, and only
    /// where the keyboard goes: an open panel leaves every pane's cursor hollow and steady.
    fn blink_target(&self, tx: &Tx) -> Option<(u64, Option<(HostId, String)>)> {
        let cycle = u64::from(self.settings.terminal.blink_cycle_ms()?);
        if !self.window_focused || self.cursor_blink.reduced_motion.get() || !tx.window_visible() {
            return None;
        }
        let Some(panel) = &self.panel else {
            let key = self.focused_key()?;
            let term = self.terminals.get(&key)?;
            let forced = self.settings.terminal.cursor_force;
            return term.cursor_may_blink(forced).then_some((cycle, Some(key)));
        };
        (matches!(panel.kind, PanelKind::Settings)
            && self.settings_page() == SettingsSection::Terminal)
            .then_some((cycle, None))
    }

    /// Steps the blink to `clock` (seconds) and asks to be woken at the next phase change.
    /// True when a cursor has to be drawn or left out, so the view runs again.
    pub(super) fn poll_cursor_blink(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let was = self.cursor_blink.hidden;
        let Some((cycle, pane)) = self.blink_target(tx) else {
            let blink = &mut self.cursor_blink;
            (blink.pane, blink.since, blink.running, blink.hidden) = (None, None, false, false);
            #[cfg(test)]
            {
                blink.wake = None;
            }
            return was;
        };
        let blink = &mut self.cursor_blink;
        if !blink.running || blink.pane != pane {
            // A cursor that starts to blink, or takes the keyboard, starts drawn.
            blink.restart();
        }
        (blink.pane, blink.running) = (pane, true);
        let since = *blink.since.get_or_insert(clock);
        let elapsed = ((clock - since).max(0.) * 1000.).round() as u64 % cycle;
        let shown = shown_ms(cycle);
        blink.hidden = elapsed >= shown;
        let next = if blink.hidden { cycle } else { shown } - elapsed;
        tx.wake_after(Duration::from_millis(next));
        #[cfg(test)]
        {
            blink.wake = Some(clock + next as f64 / 1000.);
        }
        blink.hidden != was
    }

    /// The cursor of `key`'s pane moved or its row changed: it is drawn now and for the next
    /// half cycle.
    pub(super) fn cursor_touched(&mut self, key: &(HostId, String)) {
        if self.cursor_blink.running && self.cursor_blink.pane.as_ref() == Some(key) {
            self.cursor_blink.restart();
        }
    }
}
