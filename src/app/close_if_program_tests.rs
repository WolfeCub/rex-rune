//! Ask before closing's "If a program is running" choice at every close that asks (#223).
use super::*;
use crate::app::{panel::PaneAction, tabs::TabAction};
use rex_rune::{
    connection::{MAX_UNDO_CLOSE_SECS, titles::Place},
    settings::interface::{CloseConfirm, UndoClose},
};
use serde_json::{Value, json};

/// The split tab on screen (`block:b` focused, `block:c` beside it) and the `single` tab
/// (`block:a`), on API 37, each pane with its own shell in front and its status read.
fn idle(mode: CloseConfirm) -> (Workspace, flume::Receiver<HostCommand>) {
    let (mut ws, rx) = tabbed_workspace("split");
    ws.settings.interface.close_confirm = mode;
    let model = &mut ws.hosts[0].model;
    model.protocol.api_revision = Some(37);
    model.connection_epoch = 7;
    model.attached.insert("s".into());
    for (n, block) in ["block:a", "block:b", "block:c"].into_iter().enumerate() {
        let shell = 100 + n as u64;
        model.places.insert(
            block.into(),
            Place {
                shell: Some(shell),
                ..Place::default()
            },
        );
        model.foreground.insert(block.into(), vec![shell, 1]);
        model.status_read.insert(block.into());
    }
    (ws, rx)
}

/// A program (pid 500) takes the foreground of `block`, under its shell.
fn busy(ws: &mut Workspace, block: &str) {
    ws.hosts[0]
        .model
        .foreground
        .get_mut(block)
        .unwrap()
        .insert(0, 500);
}

type Sent = (&'static str, Value, Option<u64>, Option<u32>);

/// Every close request sent, as (method, payload, the connection it is bound to, seconds
/// held for Undo close).
fn closes(rx: &flume::Receiver<HostCommand>) -> Vec<Sent> {
    rx.try_iter()
        .filter_map(|command| match command {
            HostCommand::Close {
                kind,
                payload,
                epoch,
                undo_for_secs,
            } => Some((kind.method(), payload, epoch, undo_for_secs)),
            _ => None,
        })
        .collect()
}

/// A silent close under If a program is running: bound to the connection it was checked on
/// and held for 600 s.
const QUIET: (Option<u64>, Option<u32>) = (Some(7), Some(600));
/// A confirmed close, as it always was.
const CONFIRMED: (Option<u64>, Option<u32>) = (None, None);

/// A close under Never, as it always was: only a session close is bound to its connection.
fn never(way: Way) -> (Option<u64>, Option<u32>) {
    match way {
        Way::Session => (Some(7), None),
        _ => (None, None),
    }
}

/// The places a person closes from.
#[derive(Clone, Copy, Debug)]
enum Way {
    Pane,
    OtherPanes,
    Tab,
    OtherTabs,
    Session,
    Keyboard,
}

const WAYS: [Way; 6] = [
    Way::Pane,
    Way::OtherPanes,
    Way::Tab,
    Way::OtherTabs,
    Way::Session,
    Way::Keyboard,
];

fn close(ws: &mut Workspace, way: Way) {
    let tx = &mut rune::Tx::default();
    match way {
        Way::Pane => {
            let target = ws.target("block:b").unwrap();
            ws.perform(Intent::Pane(target, PaneAction::Close), tx);
        }
        Way::OtherPanes => {
            let target = ws.target("block:b").unwrap();
            ws.close_other_panes(target, tx);
        }
        Way::Tab => {
            let target = ws.current_tab("split").unwrap();
            ws.perform(Intent::Window(target, TabAction::Close), tx);
        }
        Way::OtherTabs => {
            let target = ws.current_tab("split").unwrap();
            ws.perform(Intent::Window(target, TabAction::CloseOthers), tx);
        }
        Way::Session => ws.close_session_on_screen(tx),
        Way::Keyboard => ws.close_focused(tx),
    }
}

/// The panes each way ends, written out rather than derived from the view.
fn ends(way: Way) -> &'static [&'static str] {
    match way {
        Way::Pane | Way::Keyboard => &["block:b"],
        Way::OtherPanes => &["block:c"],
        Way::Tab => &["block:b", "block:c"],
        Way::OtherTabs => &["block:a"],
        Way::Session => &["block:a", "block:b", "block:c"],
    }
}

/// What each way sends once it goes ahead, bound and held as `hold` says.
fn sent(way: Way, hold: (Option<u64>, Option<u32>)) -> Vec<Sent> {
    let (method, payload) = match way {
        Way::Pane | Way::Keyboard => ("block.close", json!({"block_id":"block:b"})),
        Way::OtherPanes => ("block.close", json!({"block_id":"block:c"})),
        Way::Tab => ("session.close_window", json!({"window_id":"split"})),
        Way::OtherTabs => ("session.close_window", json!({"window_id":"single"})),
        Way::Session => ("session.destroy", json!({})),
    };
    let mut payload = payload;
    payload["session_id"] = json!("s");
    vec![(method, payload, hold.0, hold.1)]
}

fn asks(ws: &Workspace, way: Way) -> bool {
    let method = sent(way, CONFIRMED)[0].0;
    ws.panel
        .as_ref()
        .is_some_and(|p| matches!(&p.kind, PanelKind::Confirm { method: m, .. } if m == method))
}

#[test]
fn by_state_middle_click_checks_the_clicked_tab_for_a_quiet_close() {
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    busy(&mut ws, "block:b");
    ws.set_tab_position(rex_rune::settings::TabPosition::ByState);
    let key = ws
        .terminals_by_state(std::time::Instant::now())
        .into_iter()
        .find(|t| t.tab.id == "single")
        .unwrap()
        .key();
    let mut rt = runtime(ws);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    let [x, y, w, h] = super::pane_verb_tests::rect(&rt, &key);
    rt.button_down(x + w / 2., y + h / 2., rune::PointerButton::Middle);
    rt.button_up(x + w / 2., y + h / 2., rune::PointerButton::Middle);
    rt.frame(1. / 60.);
    assert!(rt.state.panel.is_none());
    assert_eq!(closes(&rx), sent(Way::OtherTabs, QUIET));
}

#[test]
fn idle_shells_close_without_asking_and_are_held_for_ten_minutes() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        close(&mut ws, way);
        assert!(ws.panel.is_none(), "{way:?}");
        assert_eq!(closes(&rx), sent(way, QUIET), "{way:?}");
    }
    assert_eq!(MAX_UNDO_CLOSE_SECS, 600);
}

#[test]
fn a_program_in_any_pane_that_would_end_asks_the_usual_question() {
    for way in WAYS {
        for pane in ["block:a", "block:b", "block:c"] {
            let (mut ws, rx) = idle(CloseConfirm::IfProgram);
            busy(&mut ws, pane);
            close(&mut ws, way);
            if ends(way).contains(&pane) {
                assert!(asks(&ws, way), "{way:?} with {pane} busy");
                assert!(rx.is_empty(), "{way:?} with {pane} busy");
                // Confirming sends what it always has, held for the default minute.
                ws.submit(&mut rune::Tx::default());
                assert_eq!(
                    closes(&rx),
                    sent(way, CONFIRMED),
                    "{way:?} with {pane} busy"
                );
            } else {
                assert!(ws.panel.is_none(), "{way:?} with {pane} busy");
                assert_eq!(closes(&rx), sent(way, QUIET), "{way:?} with {pane} busy");
            }
        }
    }
}

#[test]
fn working_or_waiting_asks_and_an_older_server_asks() {
    use rex_rune::connection::activity::{ProgramState, StatusRecord};
    for state in [ProgramState::Working, ProgramState::Blocked] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.activity.insert(
            "block:b".into(),
            [(
                String::new(),
                StatusRecord {
                    state,
                    ..StatusRecord::default()
                },
            )]
            .into(),
        );
        close(&mut ws, Way::Pane);
        assert!(asks(&ws, Way::Pane), "{state:?}");
        assert!(rx.is_empty());
    }
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.protocol.api_revision = Some(32);
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");
    }
}

#[test]
fn always_and_never_ignore_what_is_running() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::Always);
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");

        let (mut ws, rx) = idle(CloseConfirm::Never);
        for pane in ["block:a", "block:b", "block:c"] {
            busy(&mut ws, pane);
        }
        close(&mut ws, way);
        assert!(ws.panel.is_none(), "{way:?}");
        assert_eq!(closes(&rx), sent(way, never(way)), "{way:?}");
    }
}

#[test]
fn returned_actions_and_unclear_keyboard_targets_still_ask() {
    for action in [
        "client.close",
        "pane.close",
        "pane.close_others",
        "client.tab.close",
        "client.tab.close_others",
    ] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        queue_close_action(&mut ws, action);
        assert!(
            matches!(&ws.panel.as_ref().unwrap().kind, PanelKind::Confirm { .. }),
            "{action}"
        );
        assert!(closes(&rx).is_empty(), "{action}");
    }

    // Focus missing, or on a pane of the other tab: the whole tab, behind its question.
    for focused in [None, Some("block:a")] {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.views.get_mut("s").unwrap().windows[1].focused_block_id =
            focused.map(str::to_owned);
        close(&mut ws, Way::Keyboard);
        assert!(asks(&ws, Way::Tab), "{focused:?}");
        assert!(rx.is_empty(), "{focused:?}");
    }
}

#[test]
fn a_session_with_no_tabs_keeps_its_empty_check() {
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.hosts[0]
        .model
        .views
        .get_mut("s")
        .unwrap()
        .windows
        .clear();
    close(&mut ws, Way::Session);
    assert!(ws.panel.is_none());
    assert!(matches!(
        &rx.try_iter().collect::<Vec<_>>()[..],
        [HostCommand::CheckEmptySession { epoch: 7, session, .. }] if session == "s"
    ));
}

#[test]
fn a_cached_view_this_connection_never_attached_asks() {
    for way in WAYS {
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.hosts[0].model.attached.clear();
        close(&mut ws, way);
        assert!(asks(&ws, way), "{way:?}");
        assert!(rx.is_empty(), "{way:?}");
    }
}

/// What each Undo Close time limit asks a close to be held for: none is the default minute,
/// which the worker says, and 0 is no hold.
fn limit_held(limit: UndoClose) -> Option<u32> {
    match limit {
        UndoClose::Off => Some(0),
        UndoClose::Seconds30 => Some(30),
        UndoClose::Minute => None,
        UndoClose::Minutes2 => Some(120),
        UndoClose::Minutes5 => Some(300),
    }
}

#[test]
fn the_undo_close_time_limit_sets_how_long_an_asked_or_unasked_close_is_held() {
    for limit in UndoClose::ALL {
        for way in WAYS {
            // Behind its question, confirmed.
            let (mut ws, rx) = idle(CloseConfirm::Always);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            assert!(asks(&ws, way) && rx.is_empty(), "{limit:?} {way:?}");
            ws.submit(&mut rune::Tx::default());
            let held = limit_held(limit);
            assert_eq!(closes(&rx), sent(way, (None, held)), "{limit:?} {way:?}");

            // Under Never, with no question.
            let (mut ws, rx) = idle(CloseConfirm::Never);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            let bound = never(way).0;
            assert_eq!(closes(&rx), sent(way, (bound, held)), "{limit:?} {way:?}");
        }
    }
}

#[test]
fn a_close_that_skipped_its_question_is_held_ten_minutes_whatever_the_limit() {
    for limit in UndoClose::ALL {
        for way in WAYS {
            let (mut ws, rx) = idle(CloseConfirm::IfProgram);
            ws.settings.interface.undo_close = limit;
            close(&mut ws, way);
            assert!(ws.panel.is_none(), "{limit:?} {way:?}");
            assert_eq!(closes(&rx), sent(way, QUIET), "{limit:?} {way:?}");
        }
        // The same mode's question, once answered, follows the limit like any other.
        let (mut ws, rx) = idle(CloseConfirm::IfProgram);
        ws.settings.interface.undo_close = limit;
        busy(&mut ws, "block:b");
        close(&mut ws, Way::Pane);
        ws.submit(&mut rune::Tx::default());
        assert_eq!(
            closes(&rx),
            sent(Way::Pane, (None, limit_held(limit))),
            "{limit:?}"
        );
    }
}

#[test]
fn undo_close_is_offered_with_the_limit_off_only_while_rex_may_still_hold_a_close() {
    use crate::app::{actions, commands::UNDO_CLOSE_OFF};
    let undo = |ws: &Workspace| {
        ws.commands()
            .into_iter()
            .find(|row| row.id == actions::UNDO_CLOSE)
            .unwrap()
            .entry
    };
    let asked = |ws: &mut Workspace, rx: &flume::Receiver<HostCommand>| {
        rx.drain();
        ws.undo_close();
        rx.try_iter()
            .any(|command| matches!(command, HostCommand::UndoClose { epoch: 7 }))
    };

    // Off, and nothing this client closed is held: no offer, and the reason is said.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(!undo(&ws).enabled);
    assert_eq!(undo(&ws).detail, UNDO_CLOSE_OFF);
    assert!(!asked(&mut ws, &rx));
    assert_eq!(ws.notices.last().unwrap().text, UNDO_CLOSE_OFF);
    // A close sent with the limit Off is not held, so there is still nothing to undo.
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, (None, Some(0))));
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));

    // A close that skipped its question is held for ten minutes even then.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(!undo(&ws).enabled);
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));

    // Rex's answers and reconnects never change the gate (round 2's sequence): a second
    // undo before the UI syncs, then a silent close, then the answers, the second empty.
    // Rex holds that new close, so the command stays offered.
    let answer = |ws: &mut Workspace, notice: Option<&str>| {
        let mut model = ws.hosts[0].model.clone();
        model.notice = notice.map(Into::into);
        *ws.hosts[0].connection.model.lock().unwrap() = model;
        ws.sync(0, &mut rune::Tx::default());
    };
    assert!(asked(&mut ws, &rx));
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    answer(&mut ws, None);
    answer(&mut ws, Some("Nothing to reopen"));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    // After an undo it can stay offered until the time passes: pressing it then shows
    // Rex's "Nothing to reopen", never a refusal of a close Rex still holds. A reconnect
    // leaves the time as it was.
    let id = ws.hosts[0].id;
    let held = ws.undo_until[&id];
    let mut model = ws.hosts[0].model.clone();
    model.connection_epoch += 1;
    *ws.hosts[0].connection.model.lock().unwrap() = model;
    ws.sync(0, &mut rune::Tx::default());
    assert_eq!(ws.undo_until[&id], held);
    assert!(undo(&ws).enabled);

    // Expiry: offered before the deadline, unavailable once it has passed.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Off;
    close(&mut ws, Way::Pane);
    rx.drain();
    let now = std::time::Instant::now();
    let id = ws.hosts[0].id;
    ws.undo_until
        .insert(id, now + std::time::Duration::from_secs(1));
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    ws.undo_until
        .insert(id, now - std::time::Duration::from_millis(1));
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));
    assert_eq!(undo(&ws).detail, UNDO_CLOSE_OFF);

    // A later, shorter hold never shortens an earlier, longer one.
    let (mut ws, rx) = idle(CloseConfirm::IfProgram);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, QUIET));
    let id = ws.hosts[0].id;
    let long = ws.undo_until[&id];
    ws.settings.interface.close_confirm = CloseConfirm::Never;
    close(&mut ws, Way::Pane);
    assert_eq!(closes(&rx), sent(Way::Pane, (None, Some(30))));
    assert_eq!(ws.undo_until[&id], long);
    let left = long - std::time::Instant::now();
    assert!((590..=600).contains(&left.as_secs()), "{left:?}");
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));

    // A close held under an earlier limit keeps its undo after the limit is turned off,
    // until its time is up.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    ws.settings.interface.undo_close = UndoClose::Off;
    assert!(undo(&ws).enabled && asked(&mut ws, &rx));
    let id = ws.hosts[0].id;
    *ws.undo_until.get_mut(&id).unwrap() = std::time::Instant::now();
    assert!(!undo(&ws).enabled && !asked(&mut ws, &rx));

    // An API 20 to 32 server holds any close that is not Off for its own minute.
    let (mut ws, rx) = idle(CloseConfirm::Never);
    ws.hosts[0].model.protocol.api_revision = Some(21);
    ws.settings.interface.undo_close = UndoClose::Seconds30;
    close(&mut ws, Way::Pane);
    let held = ws.undo_until[&ws.hosts[0].id] - std::time::Instant::now();
    assert!((55..=60).contains(&held.as_secs()), "{held:?}");
    rx.drain();

    // With any limit but Off the command is offered as it always was, whatever this
    // client noted of its holds.
    for limit in UndoClose::ALL.into_iter().filter(|l| *l != UndoClose::Off) {
        let (mut ws, rx) = idle(CloseConfirm::Always);
        ws.settings.interface.undo_close = limit;
        assert!(undo(&ws).enabled && asked(&mut ws, &rx), "{limit:?}");
        let past = std::time::Instant::now() - std::time::Duration::from_secs(1);
        ws.undo_until.insert(ws.hosts[0].id, past);
        assert!(undo(&ws).enabled && asked(&mut ws, &rx), "{limit:?}");
    }
}
