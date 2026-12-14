//! Issue #379: this computer's Rex config applies to sessions on other hosts.
//!
//! Every test has two saved hosts: `devbox`, on screen with session "s" and a split tab, and
//! `laptop`, the saved host on this user's own socket ("home"). Both workers' commands are
//! captured, so a test sees everything that would reach either server.
use super::key_mode_tests::ctrl;
use super::*;
use crate::app::{
    actions::{self, Kind, Scope, Unreachable},
    home::{Layer, SWITCH, Unavailable},
    panel::SettingsSection,
};
use rex_rune::{
    connection::keymap::{MergeDeclaration, Merged, Snapshot},
    keymap::{Overrides, Resolved, chain},
};
use rexrs::api::client::{Binding, InspectResponseAction, KeymapResponse, Mode};
use rune::PhysicalKeyCode as Code;
use serde_json::{Value, json};
use std::sync::Arc;

const HOST: usize = 0;
const HOME: usize = 1;

struct Rig {
    ws: Workspace,
    /// Commands to devbox's worker.
    host: flume::Receiver<HostCommand>,
    /// Commands to this computer's worker.
    home: flume::Receiver<HostCommand>,
    /// Commands from devbox's pane, which go to devbox's worker.
    pty: flume::Receiver<HostCommand>,
}

fn rig() -> Rig {
    let (mut ws, host) = with_tabs(workspace_hosts(2), "split");
    ws.settings.hosts[HOST].label = "devbox".into();
    ws.settings.hosts[HOME].label = "laptop".into();
    ws.home.endpoint = ws.settings.hosts[HOME].endpoint.clone();
    let home = capture_host(&mut ws, HOME);
    let (sender, pty) = flume::unbounded();
    live_terminal(&mut ws, "block:b", &sender);
    ws.hosts[HOST].model.connection_epoch = 3;
    ws.hosts[HOME].model.connection_epoch = 5;
    Rig {
        ws,
        host,
        home,
        pty,
    }
}

fn settle(rt: &mut Runtime<Workspace>) {
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
}

fn from(mut binding: Binding, source: &str) -> Binding {
    binding.source = Some(source.into());
    binding
}

fn lua(name: &str) -> InspectResponseAction {
    InspectResponseAction::new(name).kind("lua").title(name)
}

/// What a server answers this client's own request with: the client's layers, with the
/// server's `config` bindings above the defaults, highest first.
fn reply(
    ws: &Workspace,
    instance: &str,
    config: Vec<Binding>,
    actions: Vec<InspectResponseAction>,
    modes: Vec<Mode>,
) -> KeymapResponse {
    let mut reply = KeymapResponse {
        bindings: config,
        actions,
        modes,
        ..Default::default()
    };
    let client = ws.local_keymap.bindings.iter().map(|b| b.binding.clone());
    reply.bindings.extend(client);
    reply.config.instance_id = instance.into();
    reply.config.hash = format!("hash of {instance}");
    reply
}

/// Host `index` answered its keymap request with `reply`.
fn answered(ws: &mut Workspace, index: usize, reply: KeymapResponse) {
    let generation = ws.keymap_generation;
    let model = &mut ws.hosts[index].model;
    model.connected = true;
    model.keymap = Some(Arc::new(Snapshot {
        generation,
        resolved: Resolved::from_server(&reply, &Overrides::default()),
        reply,
    }));
    model.keymap_revision += 1;
    ws.sync_merged();
}

/// The merges this computer's worker was asked for, and nothing else: it is never sent
/// anything but a keymap declaration.
fn declared(home: &flume::Receiver<HostCommand>) -> Vec<MergeDeclaration> {
    home.try_iter()
        .filter_map(|command| match command {
            HostCommand::MergedKeymap(declaration) => Some(*declaration),
            HostCommand::Keymap(_) | HostCommand::DropMergedKeymap { .. } => None,
            _ => panic!("this computer's worker was sent something other than a keymap"),
        })
        .collect()
}

/// This computer's server's answer to `declaration`: its `config` above the layers sent.
fn merged(
    declaration: &MergeDeclaration,
    base: &KeymapResponse,
    config: Vec<Binding>,
) -> KeymapResponse {
    let mut reply = KeymapResponse {
        bindings: config,
        actions: base.actions.clone(),
        modes: base.modes.clone(),
        config: base.config.clone(),
        ..Default::default()
    };
    for layer in declaration.request.defaults.iter().rev() {
        let stamped = layer.bindings.iter().rev().cloned();
        reply
            .bindings
            .extend(stamped.map(|binding| from(binding, &layer.name)));
    }
    reply
}

/// Install the home worker's result for `declaration`, as its model would carry it.
fn resolved(ws: &mut Workspace, declaration: &MergeDeclaration, reply: KeymapResponse) {
    ws.hosts[HOME].model.merged.insert(
        declaration.for_host,
        Arc::new(Merged::new(declaration, reply)),
    );
    ws.sync_merged();
}

fn actions_sent(host: &flume::Receiver<HostCommand>) -> Vec<Value> {
    host.try_iter()
        .filter_map(|command| match command {
            HostCommand::Action { request, .. } => Some(json!(request)),
            _ => None,
        })
        .collect()
}

fn chip(rt: &Runtime<Workspace>) -> Option<String> {
    has(rt, "mode-chip").then(|| element_text(rt, "mode-name").join(""))
}

/// This computer's config for most tests: a prefix sequence, an exclusive mode, a shared
/// key, a custom action and a Lua function.
fn home_config() -> Vec<Binding> {
    vec![
        from(Binding::new(["ctrl+h"], "client.key.forward"), "init.lua:9"),
        from(Binding::new(["ctrl+e"], "where"), "init.lua:8"),
        from(
            Binding::new(["left"], "pane.resize")
                .args(json!({"direction":"left","amount":1}))
                .mode("resize"),
            "init.lua:7",
        ),
        from(
            Binding::new(["ctrl+r"], "client.mode.enter").args(json!({"name":"resize"})),
            "init.lua:6",
        ),
        from(
            Binding::new(["ctrl+g"], "client.sidebar.toggle"),
            "init.lua:5",
        ),
        from(
            Binding::new(["ctrl+a", "c"], "client.tab.new"),
            "init.lua:4",
        ),
    ]
}

fn home_reply(ws: &Workspace) -> KeymapResponse {
    reply(
        ws,
        "laptop",
        home_config(),
        vec![lua("where")],
        vec![Mode {
            name: "resize".into(),
            exclusive: true,
            blocked: Vec::new(),
        }],
    )
}

/// devbox's own config: a free key, the shared key, a Lua function and its own action.
fn host_reply(ws: &Workspace) -> KeymapResponse {
    reply(
        ws,
        "devbox",
        vec![
            from(Binding::new(["ctrl+y"], "client.key.forward"), "init.lua:3"),
            from(Binding::new(["ctrl+g"], "pane.zoom"), "init.lua:2"),
            from(Binding::new(["ctrl+j"], "ronly"), "keys.lua:1"),
        ],
        vec![lua("ronly")],
        Vec::new(),
    )
}

/// Both servers answered and the home worker resolved the merge.
fn layered() -> (Rig, MergeDeclaration) {
    let mut rig = rig();
    let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));
    (rig, declaration)
}

#[test]
fn a_host_with_no_config_takes_this_computers_sequence_and_exclusive_mode() {
    let mut rig = rig();
    rig.ws.settings.local_rex_config = false;
    let (host, home) = (
        reply(&rig.ws, "devbox", Vec::new(), Vec::new(), Vec::new()),
        home_reply(&rig.ws),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home);
    let mut rt = runtime(rig.ws);
    settle(&mut rt);

    // The issue: with only the host's own keymap, the prefix is the terminal's key.
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    let typed = sent_keys(&rig.pty);
    assert_eq!(typed.len(), 1);
    assert_eq!(
        (&typed[0]["key"], &typed[0]["mods"]),
        (&json!("key_a"), &json!("ctrl"))
    );
    assert!(requests(&rig.host).is_empty());

    // On: the host's config adds nothing, so this computer's own map is the answer and
    // no request is made for it.
    rt.update(|s, _| s.set_local_rex_config(true));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Home { .. }
    ));
    assert!(declared(&rig.home).is_empty());

    // The prefix sequence runs a client action on the session on screen: devbox's.
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(rt.state.bindings.sequence.depth, 1);
    press(&mut rt, Key::Text("c".into()));
    let sent = requests(&rig.host);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (sent[0].0.as_str(), sent[0].1.as_str()),
        ("session.new_window", "s")
    );
    assert!(sent_keys(&rig.pty).is_empty(), "nothing was typed");

    // The exclusive mode: named at once, its own key runs on devbox, and a key it does not
    // bind goes nowhere.
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    press(&mut rt, Key::Left);
    assert_eq!(requests(&rig.host)[0].0, "session.resize_pane");
    press(&mut rt, Key::Text("z".into()));
    assert!(
        sent_keys(&rig.pty).is_empty(),
        "an exclusive mode takes unbound keys"
    );
    press(&mut rt, Key::Escape);
    assert_eq!(chip(&rt), None);

    // Nothing at all reached this computer's server: no session, no action, no key.
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn a_hosts_free_key_runs_on_the_host_and_this_computer_wins_a_shared_key() {
    let mut rig = rig();
    let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());

    // One merge is declared, to this computer's worker only: the host's config as a layer
    // with no sources, under the same actions and overrides as the ordinary request.
    let mut merges = declared(&rig.home);
    assert_eq!(merges.len(), 1);
    let declaration = merges.pop().unwrap();
    assert_eq!(declaration.for_host, rig.ws.hosts[HOST].id.0);
    assert_eq!(declaration.key.epoch, 3);
    assert_eq!(declaration.key.instance, "devbox");
    let ordinary = json!(rig.ws.keymap_declaration().request);
    let request = json!(declaration.request);
    for same in ["actions", "server_actions", "overrides"] {
        assert_eq!(request[same], ordinary[same], "{same}");
    }
    assert_eq!(request["defaults"][0]["name"], "linux");
    assert_eq!(request["defaults"][0], ordinary["defaults"][0]);
    assert_eq!(
        request["defaults"][1],
        json!({"name": "host", "bindings": [
            {"keys": ["ctrl+j"], "action": "ronly"},
            {"keys": ["ctrl+g"], "action": "pane.zoom"},
            {"keys": ["ctrl+y"], "action": "client.key.forward"},
        ]})
    );
    assert!(
        rig.host.try_iter().next().is_none(),
        "the host is asked nothing new"
    );

    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    // Until this computer's server answers, the host keeps its own keymap.
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_eq!(requests(&rig.host)[0].0, "session.zoom_block");

    let reply = merged(&declaration, &home, home_config());
    rt.update(|s, _| resolved(s, &declaration, reply.clone()));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // A free key the host bound to its own action: asked of the host, as it is today.
    ctrl(&mut rt, Code::KeyJ, 'j');
    rt.frame(1. / 60.);
    assert_eq!(
        actions_sent(&rig.host),
        [json!({"action": "ronly", "origin": "key", "session_id": "s", "block_id": "block:b"})]
    );
    // The shared key: this computer's binding runs, the host's does not.
    let open = rt.state.sidebar.is_open();
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_ne!(rt.state.sidebar.is_open(), open);
    assert!(
        requests(&rig.host).is_empty(),
        "the host's zoom lost the key"
    );
    // The host's Lua function still gets its key, through the host's own client.key.
    ctrl(&mut rt, Code::KeyY, 'y');
    rt.frame(1. / 60.);
    let typed = sent_keys(&rig.pty);
    assert_eq!(typed.len(), 1);
    assert_eq!(typed[0]["key"], "key_y");
    assert!(
        declared(&rig.home).is_empty(),
        "and this computer's server heard nothing"
    );
}

#[test]
fn what_this_computer_cannot_run_for_another_host_is_skipped_and_said_once() {
    let (rig, _) = layered();
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    // A custom action and a Lua function of this computer's config: neither is sent to
    // either server, and the terminal gets the keys.
    ctrl(&mut rt, Code::KeyE, 'e');
    ctrl(&mut rt, Code::KeyH, 'h');
    rt.frame(1. / 60.);
    assert!(actions_sent(&rig.host).is_empty());
    let typed: Vec<_> = sent_keys(&rig.pty)
        .iter()
        .map(|key| key["key"].clone())
        .collect();
    assert_eq!(typed, [json!("key_e"), json!("key_h")]);
    assert!(rig.home.try_iter().next().is_none());
    // One Problems line for each kind, and neither promises a release.
    let problems = rt.state.keymap_problems();
    assert_eq!(
        problems,
        [
            "Ctrl H is bound to a Lua function in this computer's Rex config. A function cannot run for a session on another host, so the key is skipped here.",
            "Ctrl E is bound to an action of this computer's Rex config. Those actions cannot run for a session on another host yet, so the key is skipped here.",
        ]
    );
    // On this computer's own sessions both run as they always did.
    rt.update(|s, _| {
        s.active = HOME;
        s.update_visibility();
    });
    assert_eq!(rt.state.keymap_for(HOME).layer, Layer::Own);
    assert!(rt.state.keymap_problems().is_empty());
    let effective = rt.state.keymap_for(HOME);
    let kinds: Vec<_> = effective.resolved.bindings[..2]
        .iter()
        .map(|row| actions::classify_in(&row.binding, effective.scope))
        .collect();
    assert!(matches!(kinds[0], Kind::Forward));
    assert!(matches!(kinds[1], Kind::Server { .. }));
}

#[test]
fn a_hosts_binding_never_means_this_computers_action() {
    let home = [lua("where"), lua("shared")];
    let host = [lua("shared")];
    let scope = Scope {
        host: &host,
        home: Some(&home[..]),
    };
    // The server stamps a host layer's bindings `host`, whatever the host called them.
    let hosts = from(Binding::new(["ctrl+j"], "where"), chain::HOST_LAYER);
    assert_eq!(actions::unreachable(&hosts, scope), None);
    assert!(matches!(actions::classify_in(&hosts, scope), Kind::Skip));
    // A name both define is the host's own when the host bound it.
    let both = from(Binding::new(["ctrl+j"], "shared"), chain::HOST_LAYER);
    assert_eq!(actions::unreachable(&both, scope), None);
    assert!(matches!(
        actions::classify_in(&both, scope),
        Kind::Server { .. }
    ));
    // A binding with no source at all is treated as a host's, never as this computer's.
    let unsourced = Binding::new(["ctrl+j"], "where");
    assert_eq!(actions::unreachable(&unsourced, scope), None);
    assert!(matches!(
        actions::classify_in(&unsourced, scope),
        Kind::Skip
    ));
    // This computer's own binding, and a name bound from shortcuts.json, mean its action.
    for source in ["init.lua:4", "settings", "recorded"] {
        let ours = from(Binding::new(["ctrl+j"], "shared"), source);
        assert_eq!(
            actions::unreachable(&ours, scope),
            Some(Unreachable::Action),
            "{source}"
        );
        assert!(matches!(actions::classify_in(&ours, scope), Kind::Skip));
    }
    // A function: the host's goes to the host, this computer's goes nowhere.
    let function = Binding::new(["ctrl+y"], "client.key.forward");
    assert!(matches!(
        actions::classify_in(&from(function.clone(), chain::HOST_LAYER), scope),
        Kind::Forward
    ));
    assert_eq!(
        actions::unreachable(&from(function, "init.lua:9"), scope),
        Some(Unreachable::Function)
    );

    // End to end, with a host that forges its sources: it names a binding after a file of
    // this computer's config and after the client's own layers. Each is sent as the host's
    // layer, comes back stamped as the host's, and runs nothing of this computer's.
    let mut rig = rig();
    let forged = reply(
        &rig.ws,
        "devbox",
        vec![
            from(Binding::new(["ctrl+e"], "where"), "init.lua:8"),
            from(Binding::new(["ctrl+j"], "where"), "settings"),
            from(Binding::new(["ctrl+u"], "where"), "linux"),
        ],
        Vec::new(),
        Vec::new(),
    );
    let home = reply(
        &rig.ws,
        "laptop",
        Vec::new(),
        vec![lua("where")],
        Vec::new(),
    );
    answered(&mut rig.ws, HOST, forged);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let layers = json!(declaration.request.defaults);
    assert_eq!(layers[1]["bindings"].as_array().unwrap().len(), 3);
    assert!(
        layers[0]["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|binding| binding["action"] != "where")
    );
    let reply = merged(&declaration, &home, Vec::new());
    resolved(&mut rig.ws, &declaration, reply);
    let effective = rig.ws.keymap_for(HOST);
    let forged: Vec<_> = effective
        .resolved
        .bindings
        .iter()
        .filter(|row| row.binding.action == "where")
        .collect();
    assert_eq!(forged.len(), 3);
    for row in forged {
        assert_eq!(row.binding.source.as_deref(), Some(chain::HOST_LAYER));
        assert_eq!(actions::unreachable(&row.binding, effective.scope), None);
        assert!(matches!(
            actions::classify_in(&row.binding, effective.scope),
            Kind::Skip
        ));
    }
    assert!(rig.ws.keymap_problems().is_empty());
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyE, 'e');
    rt.frame(1. / 60.);
    assert!(actions_sent(&rig.host).is_empty());
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn the_switch_off_ends_a_mode_at_once_and_restores_the_hosts_own_keymap() {
    let (rig, declaration) = layered();
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));

    rt.update(|s, _| s.set_local_rex_config(false));
    rt.frame(1. / 60.);
    assert_eq!(
        chip(&rt),
        None,
        "the mode ended with its keymap, before any key"
    );
    assert!(rt.state.bindings.modes.is_empty());
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    // The merge is dropped on this computer's worker, and nothing else is sent anywhere.
    let dropped: Vec<_> = rig.home.try_iter().collect();
    assert!(matches!(
        dropped.as_slice(),
        [HostCommand::DropMergedKeymap { for_host }] if *for_host == declaration.for_host
    ));
    assert!(rig.host.try_iter().next().is_none());
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert_eq!(saved["local_rex_config"], false);

    // The host's own keymap again: its zoom has the shared key, and this computer's
    // sequence is the terminal's key.
    ctrl(&mut rt, Code::KeyG, 'g');
    rt.frame(1. / 60.);
    assert_eq!(requests(&rig.host)[0].0, "session.zoom_block");
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(sent_keys(&rig.pty)[0]["key"], "key_a");

    // On again: the same merge is declared again, and the setting is no longer written.
    rt.update(|s, _| s.set_local_rex_config(true));
    let again = declared(&rig.home);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].key, declaration.key);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
    assert!(saved.get("local_rex_config").is_none());
}

/// Every request a worker would put on the wire comes from a command. With the switch off,
/// or with no host on this user's own socket, the commands are today's.
#[test]
fn off_or_without_a_home_host_every_command_is_todays() {
    for no_home in [false, true] {
        let mut rig = rig();
        if no_home {
            rig.ws.home.endpoint = "unix:///nonexistent/no-such-home.sock".into();
        } else {
            rig.ws.settings.local_rex_config = false;
        }
        let (host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
        answered(&mut rig.ws, HOST, host);
        answered(&mut rig.ws, HOME, home);
        assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
        let mut rt = runtime(rig.ws);
        settle(&mut rt);
        ctrl(&mut rt, Code::KeyJ, 'j');
        ctrl(&mut rt, Code::KeyG, 'g');
        ctrl(&mut rt, Code::KeyA, 'a');
        rt.frame(1. / 60.);
        // A shortcut is recorded: the one request every host gets is declared again.
        rt.update(|s, _| s.keymap_changed());
        let today = json!(
            rexrs::api::client::Keymap::new()
                .actions(actions::declarations())
                .server_actions("all")
                .defaults([rex_rune::keymap::defaults()])
                .overrides(crate::app::recorder::layers(&rt.state.settings))
        );
        assert_eq!(today["defaults"].as_array().unwrap().len(), 1);
        for (name, worker) in [("devbox", &rig.host), ("laptop", &rig.home)] {
            let mut keymaps = 0;
            for command in worker.try_iter() {
                match command {
                    HostCommand::Keymap(declaration) => {
                        assert_eq!(json!(declaration.request), today, "{name}");
                        keymaps += 1;
                    }
                    HostCommand::Action { request, .. } => assert_eq!(
                        json!(request),
                        json!({"action": "ronly", "origin": "key", "session_id": "s",
                            "block_id": "block:b"}),
                    ),
                    HostCommand::Request { method, .. } => {
                        assert_eq!((name, method.as_str()), ("devbox", "session.zoom_block"))
                    }
                    HostCommand::MergedKeymap(_) | HostCommand::DropMergedKeymap { .. } => {
                        panic!("{name} was sent a merge (no_home: {no_home})")
                    }
                    _ => panic!("{name} was sent an unexpected command"),
                }
            }
            assert_eq!(keymaps, 1, "{name}");
        }
        assert_eq!(sent_keys(&rig.pty)[0]["key"], "key_a");
    }
}

#[test]
fn home_going_away_mid_sequence_drops_the_prefix_and_replays_nothing() {
    let mut rig = rig();
    let (host, home) = (
        reply(&rig.ws, "devbox", Vec::new(), Vec::new(), Vec::new()),
        home_reply(&rig.ws),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let mut rt = runtime(rig.ws);
    settle(&mut rt);
    ctrl(&mut rt, Code::KeyA, 'a');
    rt.frame(1. / 60.);
    assert_eq!(rt.state.bindings.sequence.depth, 1);

    // This computer's server stops: its worker's model says so, as on a real disconnect.
    let stopped = |s: &mut Workspace, tx: &mut rune::Tx| {
        let mut model = s.hosts[HOME].model.clone();
        model.connected = false;
        model.keymap = None;
        model.merged.clear();
        model.keymap_revision += 1;
        *s.hosts[HOME].connection.model.lock().unwrap() = model;
        s.sync_host(s.hosts[HOME].id, tx);
    };
    rt.update(stopped);
    assert_eq!(
        rt.state.bindings.sequence.depth, 0,
        "dropped where it happened"
    );
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    assert_eq!(rt.state.home_unavailable(), Some(Unavailable::NotRunning));
    // The rest of the sequence is an ordinary key now, and the prefix is not sent after it.
    press(&mut rt, Key::Text("c".into()));
    let typed = sent_keys(&rig.pty);
    assert!(typed.iter().all(|key| key["key"] != "key_a"), "{typed:?}");
    assert!(requests(&rig.host).is_empty(), "no tab was made");

    // The server comes back with its config: the layer applies again, and a mode entered
    // under it ends when the config is loaded again, not at the next key.
    rt.update(|s, _| answered(s, HOME, home.clone()));
    assert!(matches!(
        rt.state.keymap_for(HOST).layer,
        Layer::Home { .. }
    ));
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    rt.update(|s, _| answered(s, HOME, home.clone()));
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt), None);
    // The same when the new config's keymap is slow to arrive: the worker drops the old
    // one as soon as it hears of the change, while still connected.
    ctrl(&mut rt, Code::KeyR, 'r');
    rt.frame(1. / 60.);
    assert_eq!(chip(&rt).as_deref(), Some("resize"));
    rt.update(|s, tx| {
        let mut model = s.hosts[HOME].model.clone();
        model.keymap = None;
        model.keymap_revision += 1;
        *s.hosts[HOME].connection.model.lock().unwrap() = model;
        s.sync_host(s.hosts[HOME].id, tx);
    });
    rt.frame(1. / 60.);
    assert_eq!(
        chip(&rt),
        None,
        "no mode outlives the keymap it was entered under"
    );
    assert_eq!(rt.state.keymap_for(HOST).layer, Layer::Own);
    // Nothing started, stopped or reconnected this computer's server, and no session or
    // action was asked of it.
    assert!(rig.home.try_iter().next().is_none());
}

#[test]
fn a_stale_or_refused_merge_is_never_used() {
    let (mut rig, declaration) = layered();
    let serial = rig.ws.keymap_for(HOST).layer;
    // The host reconnects: its key changes, and the old merge is not used meanwhile.
    rig.ws.hosts[HOST].model.connection_epoch += 1;
    rig.ws.sync_merged();
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    let again = declared(&rig.home)
        .pop()
        .expect("declared again for the new connection");
    assert_eq!(again.key.epoch, declaration.key.epoch + 1);
    let home = home_reply(&rig.ws);
    resolved(&mut rig.ws, &again, merged(&again, &home, home_config()));
    assert_ne!(rig.ws.keymap_for(HOST).layer, serial);
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // This computer's config is loaded again: the merge over the old config is stale
    // until the worker's new one arrives.
    let mut reloaded = home.clone();
    reloaded.config.hash = "another hash".into();
    answered(&mut rig.ws, HOME, reloaded.clone());
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(
        declared(&rig.home).is_empty(),
        "the worker asks again by itself"
    );
    resolved(
        &mut rig.ws,
        &again,
        merged(&again, &reloaded, home_config()),
    );
    assert!(matches!(
        rig.ws.keymap_for(HOST).layer,
        Layer::Merged { .. }
    ));

    // This computer's server refuses the merge: the host keeps its own keymap and
    // Settings says why.
    let id = rig.ws.hosts[HOST].id.0;
    rig.ws.hosts[HOME].model.merged.remove(&id);
    // A refusal of an earlier merge, made from a keymap the host no longer has, says
    // nothing about this one: it is not shown, and the merge still counts as pending.
    let refused = |ws: &mut Workspace, key: &rex_rune::connection::keymap::MergeKey| {
        let errors = &mut ws.hosts[HOME].model.merged_errors;
        errors.insert(id, (key.clone(), "no layers here".into()));
        ws.sync_merged();
    };
    refused(&mut rig.ws, &declaration.key);
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(rig.ws.keymap_problems().is_empty());
    assert!(rig.ws.merge_pending(HOST));
    refused(&mut rig.ws, &again.key);
    assert!(!rig.ws.merge_pending(HOST));
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert_eq!(
        rig.ws.keymap_problems(),
        ["This computer's Rex config is not applied to sessions on devbox: no layers here"]
    );

    // A host that runs as the same machine and account reads the same files: not layered.
    let same = |ws: &mut Workspace, index: usize| {
        ws.hosts[index].model.server_info.process =
            rex_rune::connection::server_info::Answer::Reported(
                rex_rune::connection::server_info::Process {
                    host_id: Some("host:1".into()),
                    ..Default::default()
                },
            );
    };
    same(&mut rig.ws, HOST);
    same(&mut rig.ws, HOME);
    rig.ws.sync_merged();
    assert_eq!(rig.ws.keymap_for(HOST).layer, Layer::Own);
    assert!(rig.ws.keymap_problems().is_empty());
    let dropped: Vec<_> = rig.home.try_iter().collect();
    assert!(matches!(
        dropped.as_slice(),
        [HostCommand::DropMergedKeymap { .. }]
    ));
}

#[test]
fn hints_commands_and_settings_agree_with_what_the_keys_do() {
    let (rig, _) = layered();
    let ws = rig.ws;
    let effective = ws.keymap_for(HOST);
    // The hint cache is built from the map and scope dispatch reads.
    let cached: Vec<_> = ws
        .effective_bindings()
        .into_iter()
        .map(|row| row.binding.clone())
        .collect();
    let direct: Vec<_> = actions::effective_indices_in(effective.resolved, effective.scope)
        .into_iter()
        .map(|index| effective.resolved.bindings[index].binding.clone())
        .collect();
    assert_eq!(cached, direct);
    assert_eq!(
        ws.shortcut_detail("client.sidebar.toggle", &Value::Null),
        "Ctrl G"
    );
    assert_eq!(
        ws.shortcut_detail("client.tab.new", &Value::Null),
        "Ctrl A, C"
    );
    assert_eq!(
        ws.shortcut_detail("pane.zoom", &Value::Null),
        "Ctrl Shift Enter",
        "the host's Ctrl G lost to this computer's, so the default is the hint"
    );
    // What cannot run has no hint; the host's own action keeps its key.
    assert_eq!(ws.shortcut_detail("where", &Value::Null), "");
    let commands = ws.commands();
    let row = |id: &str| commands.iter().find(|command| command.id == id);
    assert_eq!(
        row("server:ronly").expect("the host's action").entry.detail,
        "Ctrl J"
    );
    assert!(
        row("server:where").is_none(),
        "Server actions are the host's own"
    );

    // Settings, Shortcuts: each binding says whose config it is from.
    let rows = ws.shortcut_rows();
    let notes = |action: &str| {
        let row = rows.iter().find(|row| row.action == action).expect(action);
        row.notes.join(" · ")
    };
    assert!(
        notes("client.sidebar.toggle")
            .contains("Ctrl G from this computer's Rex config, init.lua:5"),
        "{}",
        notes("client.sidebar.toggle")
    );
    assert_eq!(notes("ronly"), "devbox's Rex config, keys.lua:1");
    assert!(
        notes("pane.zoom").contains("Ctrl G is taken by"),
        "{}",
        notes("pane.zoom")
    );
    assert!(
        notes("client.tab.new").contains("Ctrl A, C from this computer's Rex config, init.lua:4"),
        "{}",
        notes("client.tab.new")
    );
    // On a row with one binding the note stands alone.
    assert_eq!(
        notes("client.mode.enter"),
        "This computer's Rex config, init.lua:6"
    );
    assert!(rows.iter().all(|row| row.action != "where"));
}

#[test]
fn the_switch_is_found_by_settings_search_saved_only_when_off_and_says_why_it_is_disabled() {
    let (rig, _) = layered();
    let mut rt = polled_runtime_at(rig.ws, (640., 480.));
    rt.update(|s, tx| s.perform(Intent::Settings, tx));
    settle(&mut rt);
    rt.update(|s, _| {
        // A filter left on the Shortcuts page would hide the section the hit opens.
        s.shortcut_filter = rune::TextEdit::new("ctrl+g");
        s.settings_nav.search.text = "computer's Rex config".into();
        s.settings_search_changed();
    });
    let hit = &rt.state.settings_nav.hits()[0];
    assert_eq!(hit.label, SWITCH);
    assert_eq!(hit.page, SettingsSection::Shortcuts);
    settle(&mut rt);
    click(&mut rt, "settings-hit:0");
    settle(&mut rt);
    assert_eq!(rt.state.shortcut_filter.text, "");
    let switch = |rt: &Runtime<Workspace>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("local-rex-config"))
            .expect("the switch")
    };
    assert_eq!(
        switch(&rt).rect,
        switch(&rt).visible,
        "the hit scrolls to it"
    );
    assert!(!switch(&rt).disabled);
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides this computer's Rex config, which overrides the host's"));
    for on in [false, true] {
        click(&mut rt, "local-rex-config");
        settle(&mut rt);
        assert_eq!(rt.state.settings.local_rex_config, on);
        let saved: Value =
            serde_json::from_slice(&std::fs::read(&rt.state.settings_path).unwrap()).unwrap();
        assert_eq!(
            saved.get("local_rex_config"),
            (!on).then_some(&json!(false))
        );
    }

    // This computer's server is not running: disabled, and the helper says why.
    let texts = |rt: &Runtime<Workspace>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    rt.update(|s, _| {
        s.hosts[HOME].model.connected = false;
        s.sync_merged();
    });
    settle(&mut rt);
    assert!(switch(&rt).disabled);
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t == Unavailable::NotRunning.reason())
    );
    click(&mut rt, "local-rex-config");
    settle(&mut rt);
    assert!(
        rt.state.settings.local_rex_config,
        "a disabled switch keeps the saved choice"
    );
    // The footnote under it describes the layers in effect, which are the host's own now.
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides the host's Rex configuration"));
    assert!(!layers.contains("this computer's Rex config"));
    // No saved host is on this user's own socket.
    rt.update(|s, _| {
        s.home.endpoint = "unix:///nonexistent/no-such-home.sock".into();
        s.sync_merged();
    });
    settle(&mut rt);
    assert!(switch(&rt).disabled);
    assert!(texts(&rt).iter().any(|t| t == Unavailable::NoHost.reason()));
    let layers = element_text(&rt, "shortcuts-layers").join("");
    assert!(layers.contains("overrides the host's Rex configuration"));
}

// Run alone with REX_TEST_SNAP_DIR and --ignored; the app's real fonts are process-global.
// REX_M379_MINIMUM selects 640×480; REX_M379_STOPPED draws the switch with home not running.
#[test]
#[ignore = "real-font capture"]
fn home_shortcuts_draw() {
    use super::pane_verb_tests::{Camera, studio};
    let Some(mut camera) = Camera::new() else {
        return;
    };
    let (mut rig, _) = layered();
    let stopped = std::env::var_os("REX_M379_STOPPED").is_some();
    if stopped {
        rig.ws.hosts[HOME].model.connected = false;
        rig.ws.sync_merged();
    }
    let size = if std::env::var_os("REX_M379_MINIMUM").is_some() {
        (640., 480.)
    } else {
        (1024., 700.)
    };
    let mut rt = studio(rig.ws, size, Env::new(true, 1.), true);
    rt.poll = Some(crate::app::poll);
    rt.update(|s, tx| s.perform(Intent::Settings, tx));
    settle(&mut rt);
    rt.update(|s, _| {
        s.settings_nav.search.text = "computer's Rex config".into();
        s.settings_search_changed();
    });
    settle(&mut rt);
    click(&mut rt, "settings-hit:0");
    settle(&mut rt);
    camera.snap(
        &mut rt,
        if stopped {
            "home-switch-stopped"
        } else {
            "home-switch"
        },
    );
    if !stopped {
        // The rows that say whose config a binding is from: the filter finds them by key.
        rt.update(|s, _| s.shortcut_filter = rune::TextEdit::new("ctrl+g"));
        settle(&mut rt);
        camera.snap(&mut rt, "home-origin-notes");
    }
}

#[test]
fn a_stopped_home_keeps_no_merge_for_a_host_that_changed_or_left() {
    let away = |ws: &mut Workspace| {
        let model = &mut ws.hosts[HOME].model;
        model.connected = false;
        model.merged.clear();
        ws.sync_merged();
    };
    let dropped = |home: &flume::Receiver<HostCommand>, host: u64| {
        let sent: Vec<_> = home.try_iter().collect();
        matches!(sent.as_slice(),
            [HostCommand::DropMergedKeymap { for_host }] if *for_host == host)
    };
    // The host is still here with the keymap its merge was made from: the worker keeps
    // the declaration and asks again by itself when this computer's server is back.
    let (mut rig, declaration) = layered();
    away(&mut rig.ws);
    assert!(rig.home.try_iter().next().is_none());
    // The host reconnects meanwhile: that declaration is about a keymap it no longer has.
    rig.ws.hosts[HOST].model.connection_epoch += 1;
    rig.ws.sync_merged();
    assert!(dropped(&rig.home, declaration.for_host));

    // The host is removed while this computer's server is away: its bindings must not be
    // sent again when the server comes back.
    let (mut rig, declaration) = layered();
    away(&mut rig.ws);
    rig.ws.settings.hosts.remove(HOST);
    drop(rig.ws.hosts.remove(HOST));
    rig.ws.active = 0;
    rig.ws.sync_merged();
    assert!(dropped(&rig.home, declaration.for_host));
    let home = home_reply(&rig.ws);
    answered(&mut rig.ws, 0, home);
    assert!(declared(&rig.home).is_empty());
}

#[test]
fn a_problem_on_the_hosts_layer_names_the_host_not_the_layer() {
    let mut rig = rig();
    let (mut host, home) = (host_reply(&rig.ws), home_reply(&rig.ws));
    // The host's config binds an action this client names but cannot run.
    host.bindings.insert(
        0,
        from(
            Binding::new(["ctrl+n"], "pane.move_to_new_tab"),
            "init.lua:4",
        ),
    );
    answered(&mut rig.ws, HOST, host);
    answered(&mut rig.ws, HOME, home.clone());
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    // As a wake of this computer's worker applies its result.
    let result = rig.ws.hosts[HOME]
        .model
        .merged
        .get_mut(&declaration.for_host);
    actions::diagnose_compatibility(&mut Arc::make_mut(result.unwrap()).resolved);
    let problems = rig.ws.keymap_problems();
    assert!(
        problems
            .iter()
            .any(|line| line.starts_with("devbox's Rex config: ")),
        "{problems:?}"
    );
    assert!(problems.iter().all(|line| !line.starts_with("host:")));
}

#[test]
fn a_pending_merge_holds_back_the_hosts_own_shortcut_problems() {
    // devbox's own reply warns that a shortcuts.json removal found nothing, because the
    // binding it removes is in this computer's config.
    let warned = |ws: &Workspace| {
        let mut reply = host_reply(ws);
        reply.diagnostics.push(rexrs::api::client::Diagnostic {
            severity: "warning".into(),
            source: Some("settings".into()),
            message: "nothing is bound to \"ctrl+a c\"".into(),
            action: None,
            key: Some("ctrl+a c".into()),
            mode: None,
        });
        reply
    };
    // A worker's wake for host `index`, with the model the test set up.
    let wake = |ws: &mut Workspace, index: usize| {
        let model = ws.hosts[index].model.clone();
        *ws.hosts[index].connection.model.lock().unwrap() = model;
        ws.sync_host(ws.hosts[index].id, &mut rune::Tx::default());
    };
    let toasts = |ws: &Workspace| {
        let notices = ws.notices.iter();
        notices
            .filter(|notice| notice.text.contains("shortcut problem"))
            .count()
    };
    // Without the layer the warning is the keymap's, and is announced as it always was.
    let mut off = rig();
    off.ws.settings.local_rex_config = false;
    let host = warned(&off.ws);
    answered(&mut off.ws, HOST, host);
    wake(&mut off.ws, HOST);
    assert_eq!(toasts(&off.ws), 1);

    // With it, the host answers before this computer's server has resolved the merge.
    let mut rig = rig();
    let (host, home) = (warned(&rig.ws), home_reply(&rig.ws));
    answered(&mut rig.ws, HOME, home.clone());
    answered(&mut rig.ws, HOST, host);
    assert!(rig.ws.merge_pending(HOST));
    wake(&mut rig.ws, HOST);
    assert_eq!(
        toasts(&rig.ws),
        0,
        "the host's reply is about to be replaced"
    );
    // The merge lands clean: the removal found this computer's binding. Nothing to say.
    let declaration = declared(&rig.home).pop().expect("one merge");
    let reply = merged(&declaration, &home, home_config());
    resolved(&mut rig.ws, &declaration, reply);
    wake(&mut rig.ws, HOME);
    wake(&mut rig.ws, HOST);
    assert!(!rig.ws.merge_pending(HOST));
    assert_eq!(toasts(&rig.ws), 0);
    // A merge that does report a problem is announced when it arrives, on a wake of this
    // computer's worker, under the host's name.
    let mut reply = merged(&declaration, &home, home_config());
    reply.diagnostics = warned(&rig.ws).diagnostics;
    resolved(&mut rig.ws, &declaration, reply);
    wake(&mut rig.ws, HOME);
    assert_eq!(toasts(&rig.ws), 1);
    assert!(rig.ws.notices.iter().any(|n| n.text.contains("on devbox")));
}
