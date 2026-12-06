//! Command visibility through the `cmdhide` guest (`cmdhide.wasm`): the command tree a
//! player is sent, the refusal of hidden roots and their aliases, the custom plugin
//! list reply, and the operator allow-list at join.
//!
//! The guest is staged from `BEICHEN_PLUGIN_WASM_DIR` (a Cargo target dir: the
//! guest lives at `<dir>/wasm32-wasip2/{release,debug}/cmdhide.wasm`). The tests skip
//! when it is not built; `BEICHEN_REQUIRE_PLUGIN_WASM=1` makes that a failure.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use beichen_net::offline_uuid;
use beichen_player::PermSnapshot;
use beichen_testkit::{FakeClient, TestServer};
use mc_protocol::packets::play_clientbound_ui as up;
use mc_protocol::text::{Text, TextContent};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/profiles")
}

/// Boot the `test-cmdhide` fixture, optionally with a `cmdhide/config.yml` in the
/// staged plugins dir (the data directory the guest reads on enable), then
/// install the guests. `None` when the guest is not built.
fn boot(config: Option<&str>) -> Option<TestServer> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let built = ["release", "debug"]
        .into_iter()
        .any(|p| beichen_testkit::plugin_wasm_dir(&root).join(p).join("cmdhide.wasm").is_file());
    if !built {
        assert!(
            std::env::var("BEICHEN_REQUIRE_PLUGIN_WASM").is_err(),
            "the cmdhide guest is not built and BEICHEN_REQUIRE_PLUGIN_WASM is set: \
             (cd plugins && cargo build --release -p cmdhide --target wasm32-wasip2)"
        );
        eprintln!("skipping: cmdhide.wasm absent");
        return None;
    }
    let mut srv = TestServer::with_profile_dir("test-cmdhide", fixtures_dir()).expect("boot the cmdhide fixture");
    if let Some(text) = config {
        let dir = srv.server.core.config.plugins_dir.clone().expect("the staged plugins dir").join("cmdhide");
        std::fs::create_dir_all(&dir).expect("cmdhide data dir");
        std::fs::write(dir.join("config.yml"), text).expect("write cmdhide config");
    }
    beichen_server::plugins::install(&mut srv.server);
    srv.setup_platform();
    register_hidden_roots(&mut srv);
    Some(srv)
}

/// Root command names of the tree the client currently holds (the root's direct literal children).
fn root_names(tree: &up::Commands) -> Vec<String> {
    let Some(root) = tree.entries.get(tree.root_index as usize) else {
        return Vec::new();
    };
    root.children
        .iter()
        .filter_map(|&i| match &tree.entries.get(i as usize)?.stub {
            up::CommandNodeStub::Literal { name } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// Visible text of a component tree.
fn flat(t: &Text) -> String {
    let head = match &t.content {
        TextContent::Text(s) => s.clone(),
        _ => String::new(),
    };
    head + &t.extra.iter().map(flat).collect::<String>()
}

/// All SystemChat lines received so far.
fn chats(c: &FakeClient) -> Vec<String> {
    c.all::<up::SystemChat>().into_iter().map(|m| flat(&m.content)).collect()
}

/// Land the primary permission group on the player and resend the tree. The guest
/// re-reads groups every 100 ticks and applies the change then, so callers wait on
/// the tree they expect (`FakeClient::until`).
fn set_group(srv: &mut TestServer, client: &FakeClient, group: &str) {
    let perms = Arc::new(PermSnapshot::new(Vec::new(), group.to_string(), None, None, 0));
    srv.player_mut(&client.name).perms = Some(perms);
    srv.server.send_permission_level(client.eid);
}

/// `/me` and `/help` are extra command roots not shipped by default — register
/// them like production so the default-group block list is observable on the wire tree.
fn register_hidden_roots(srv: &mut TestServer) {
    for name in ["me", "help"] {
        let n = srv.server.services.commands.literal(name);
        srv.server.services.commands.mark_executable(n);
        srv.server.services.commands.on(n, 0, |ctx| {
            ctx.output.push("VISIBLE".into());
            Ok(())
        });
    }
}

#[test]
fn tree_contents_per_cmdhide_group() {
    let Some(mut srv) = boot(None) else { return };

    let mut a = FakeClient::connect(&mut srv, "GrpA");
    assert!(a.joined, "GrpA did not reach play: {:?}", a.kicked);
    a.until(&mut srv, "join command tree", 3000, |c| c.commands.is_some());

    // Join (no perms snapshot → `default` group): `me`/`help` are on the block list, and so are the
    // version roots. `tps` is absent for another reason: it is the Bukkit `bukkit.command.tps`
    // diagnostic, op-default (its node is op 2), so a non-op player does not get it whatever the group
    // allows. `list` is an op-0 builtin and stays.
    let roots = root_names(a.commands.as_ref().expect("join tree"));
    assert!(!roots.contains(&"me".to_string()) && !roots.contains(&"help".to_string()), "{roots:?}");
    assert!(!roots.contains(&"version".to_string()) && !roots.contains(&"ver".to_string()), "{roots:?}");
    assert!(!roots.contains(&"tps".to_string()), "tps is op-only: {roots:?}");
    assert!(roots.contains(&"list".to_string()), "{roots:?}");

    // `bypass` primary group (`commands: ['*']`) → nothing hidden.
    set_group(&mut srv, &a, "bypass");
    a.until(&mut srv, "bypass command tree", 3000, |c| {
        c.commands.as_ref().is_some_and(|t| {
            let r = root_names(t);
            r.contains(&"me".to_string()) && r.contains(&"help".to_string())
        })
    });
    let roots = root_names(a.commands.as_ref().expect("bypass tree"));
    assert!(roots.contains(&"me".to_string()) && roots.contains(&"help".to_string()), "{roots:?}");
    assert!(roots.contains(&"list".to_string()), "{roots:?}");

    // `Test` primary group (`commands: []`) → block-all: the root has no children at all.
    set_group(&mut srv, &a, "Test");
    a.until(&mut srv, "block-all command tree", 3000, |c| {
        c.commands.as_ref().is_some_and(|t| root_names(t).is_empty())
    });
    let roots = root_names(a.commands.as_ref().expect("test tree"));
    assert!(roots.is_empty(), "block-all group: {roots:?}");

    // An unknown primary group falls back to `default`.
    set_group(&mut srv, &a, "unknown-group");
    a.until(&mut srv, "default-fallback command tree", 3000, |c| {
        c.commands.as_ref().is_some_and(|t| {
            let r = root_names(t);
            !r.contains(&"me".to_string()) && r.contains(&"list".to_string())
        })
    });
    let roots = root_names(a.commands.as_ref().expect("default tree"));
    assert!(!roots.contains(&"me".to_string()) && roots.contains(&"list".to_string()), "{roots:?}");
}

#[test]
fn hidden_root_is_the_unknown_command_error_and_visible_one_runs() {
    let Some(mut srv) = boot(None) else { return };

    let mut a = FakeClient::connect(&mut srv, "GrpA");
    assert!(a.joined, "GrpA did not reach play: {:?}", a.kicked);
    a.sync(&mut srv, 2);

    // `default` group hides `me` → the vanilla unknown-command error with the input
    // (`dispatcherUnknownCommand`), same as a command that does not exist.
    a.command(&mut srv, "me hello");
    a.sync(&mut srv, 2);
    assert!(
        chats(&a).contains(&"Unknown or incomplete command. See below for errorme hello<--[HERE]".to_string()),
        "hidden root: {:?}",
        chats(&a)
    );

    // The same root for `bypass` runs its handler (no arguments — `me` is registered without a message child).
    set_group(&mut srv, &a, "bypass");
    a.until(&mut srv, "bypass tree shows me", 3000, |c| {
        c.commands.as_ref().is_some_and(|t| root_names(t).contains(&"me".to_string()))
    });
    a.command(&mut srv, "me");
    a.sync(&mut srv, 2);
    assert!(chats(&a).contains(&"VISIBLE".to_string()), "visible root: {:?}", chats(&a));
}

#[test]
fn plugin_list_roots_answer_the_fake_list_in_every_group() {
    let Some(mut srv) = boot(None) else { return };
    let mut a = FakeClient::connect(&mut srv, "GrpA");
    assert!(a.joined, "GrpA did not reach play: {:?}", a.kicked);
    a.sync(&mut srv, 2);

    // The eight plugin-list roots (`/pl`, `/plugins`, `/ver`, `/version` and the `bukkit:` forms) answer
    // the custom list for every player regardless of group: `default` hides `version`/`ver`, so the answer
    // is the custom list, not the unknown-command error.
    let list_roots = [
        "pl", "plugins", "ver", "version", "bukkit:pl", "bukkit:plugins", "bukkit:ver", "bukkit:version",
    ];
    let before = chats(&a).len();
    for cmd in list_roots {
        a.command(&mut srv, cmd);
        a.sync(&mut srv, 2);
    }
    let all = chats(&a);
    let fake = all[before..].iter().filter(|l| l.as_str() == "Plugins (0):").count();
    assert_eq!(fake, 8, "one fake list per root under default: {all:?}");

    // A root the default group hides (`me`) is refused with the unknown-command error and the typed line,
    // and does not dispatch.
    a.command(&mut srv, "me hello");
    a.sync(&mut srv, 2);
    assert!(
        chats(&a).contains(&"Unknown or incomplete command. See below for errorme hello<--[HERE]".to_string()),
        "hidden root refused: {:?}",
        chats(&a)
    );

    // `bypass` hides nothing: the same eight roots still answer the fake list, and `me` runs its handler.
    set_group(&mut srv, &a, "bypass");
    // `ver`/`version` need op 2 (`d.require(.., OP_VERSION)`), so a non-op viewer sees `me` as the group change marker.
    a.until(&mut srv, "bypass tree shows me", 3000, |c| {
        c.commands.as_ref().is_some_and(|t| root_names(t).contains(&"me".to_string()))
    });
    a.sync(&mut srv, 2);
    let before = chats(&a).len();
    for cmd in list_roots {
        a.command(&mut srv, cmd);
        a.sync(&mut srv, 2);
    }
    let all = chats(&a);
    let fake = all[before..].iter().filter(|l| l.as_str() == "Plugins (0):").count();
    assert_eq!(fake, 8, "one fake list per root under bypass: {all:?}");
    a.command(&mut srv, "me");
    a.sync(&mut srv, 2);
    assert!(chats(&a).contains(&"VISIBLE".to_string()), "dispatch intact: {:?}", chats(&a));
}

/// `grant_op` + `disk_level` (the `ops.rs` helpers).
fn grant_op(srv: &mut TestServer, name: &str, level: u8) {
    let uuid = offline_uuid(name);
    assert!(srv.server.core.ops.op(uuid, name, level), "grant {name}");
    let path = srv.server.core.config.ops_file.clone();
    srv.server.core.ops.queue_save(&path).expect("queue ops.toml");
    beichen_world::fswriter::drain();
}

/// The de-op is written by `fswriter::write_atomic` (off the tick thread), so wait for the writer before reading the file.
fn disk_level(srv: &TestServer, name: &str) -> u8 {
    beichen_world::fswriter::drain();
    beichen_net::config::OpsFile::load(&srv.server.core.config.ops_file).level_of(&offline_uuid(name), name)
}

#[test]
fn unlisted_operator_is_deopped_and_kicked_at_join() {
    // The feature flag gates the whole allow-list (defaults ship `false`; this config turns it on
    // the way an operator would in `plugins/cmdhide/config.yml`).
    let Some(mut srv) = boot(Some("op-protection: true\n")) else { return };
    grant_op(&mut srv, "BadOp", 4);

    let mut c = FakeClient::connect(&mut srv, "BadOp");
    assert!(c.joined, "BadOp must reach play before cmdhide's next-tick kick");
    c.until(&mut srv, "cmdhide disconnect reason", 2000, |c| c.kicked.is_some());
    assert_eq!(c.kicked.as_deref(), Some("You are not allowed to be an operator"));
    // Do not send a client FIN: the backend must flush the reason and close on its own.
    srv.tick_until("cmdhide kick closes the socket and removes BadOp", 2000, |s| {
        s.services.shared_net.conns.lock().is_empty() && s.players.players.values().all(|p| p.identity.name != "BadOp")
    });
    c.pump(&mut srv);
    let disconnect = mc_data::packets::play::clientbound::DISCONNECT;
    let ids = c.seen_ids();
    assert_eq!(ids.last(), Some(&disconnect), "disconnect must be the final packet");
    assert_eq!(ids.iter().filter(|&&id| id == disconnect).count(), 1);
    // De-op persisted, so the rejoin lands as a normal player.
    assert_eq!(disk_level(&srv, "BadOp"), 0, "de-op persisted at join");

    // Allow-listed operators (the snapshot list: Player1, Player2) join fine.
    grant_op(&mut srv, "Player1", 4);
    let mut d = FakeClient::connect(&mut srv, "Player1");
    assert!(d.joined, "Player1 did not reach play: {:?}", d.kicked);
    d.sync(&mut srv, 5);
    assert_eq!(disk_level(&srv, "Player1"), 4, "allow-listed op keeps op");
    let perm = d
        .all::<mc_protocol::packets::play_clientbound_world::EntityEvent>()
        .into_iter()
        .rev()
        .find(|e| e.entity_id == d.eid && (24..=28).contains(&e.event_id))
        .map(|e| e.event_id);
    assert_eq!(perm, Some(28), "op level 4 permission event");
}

#[test]
fn op_protection_off_in_the_snapshot_keeps_unlisted_ops() {
    // No config file → the shipped `op-protection: false`: the allow-list is dormant, matching production
    // (an unlisted operator still connects).
    let Some(mut srv) = boot(None) else { return };
    grant_op(&mut srv, "BadOp", 4);
    let mut c = FakeClient::connect(&mut srv, "BadOp");
    assert!(c.joined, "BadOp did not reach play: {:?}", c.kicked);
    c.sync(&mut srv, 5);
    assert_eq!(disk_level(&srv, "BadOp"), 4, "op kept while the flag is off");
    assert!(
        srv.server.players.players.values().any(|p| p.identity.name == "BadOp" && p.op_level == 4),
        "unlisted op stays connected and op'd while the flag is off"
    );
}

#[test]
fn plugins_and_pl_answer_the_fake_list_for_a_non_op_default_viewer() {
    // `[permissions] "bukkit.command.plugins" = "true"` lets a non-op reach
    // `/plugins` and `/pl`. cmdhide then answers with the custom list for that
    // viewer, never the real plugin list.
    let Some(mut srv) = boot(None) else { return };
    let mut a = FakeClient::connect(&mut srv, "GrpA");
    assert!(a.joined, "GrpA did not reach play: {:?}", a.kicked);
    a.sync(&mut srv, 2);
    assert_eq!(srv.player("GrpA").op_level, 0, "the viewer must be a non-op");
    for cmd in ["plugins", "pl"] {
        let before = chats(&a).len();
        a.command(&mut srv, cmd);
        a.sync(&mut srv, 2);
        let got: Vec<String> = chats(&a)[before..].to_vec();
        assert!(got.iter().any(|l| l == "Plugins (0):"), "/{cmd} is not the fake list: {got:?}");
        assert!(!got.iter().any(|l| l.contains("cmdhide")), "/{cmd} leaked the real plugin list: {got:?}");
    }
}
