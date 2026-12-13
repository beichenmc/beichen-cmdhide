//! cmdhide — per-group command hiding, customizable plugin list reply, and
//! operator allow-list. The policy is in `policy.rs`; this file makes the
//! host calls.
//!
//! - **Command hiding.** A viewer's primary permission group (`player.primary-group`)
//!   selects a group in the config; the command roots it hides go to
//!   `commands.hide-nodes`, which removes them from the viewer's tree and tab-completions.
//!   Applied at join, then re-checked every [`POLICY_PERIOD_TICKS`]: the host resends a
//!   player's tree when permissions refresh, so a group change lands within that period.
//! - **Refusal.** Removing a node from the command tree does not refuse execution on its
//!   own, so this guest cancels the viewer's run in `on-command-preprocess`: a root the
//!   group hides answers with the vanilla unknown-command error for the typed line.
//! - **Plugin list reply.** `/plugins`, `/pl`, `/bukkit:pl`, `/bukkit:plugins`, and
//!   `/version`, `/ver`, `/bukkit:version`, `/bukkit:ver` for players answer `pl-message`
//!   through the same preprocess gate regardless of group; console keeps the real version.
//! - **Operator allow-list** (`op-protection`). An operator outside
//!   `allowed-operators` is de-opped through the console dispatcher (which persists
//!   it, as `/deop` does) and kicked. Both run on the next tick after the join,
//!   because a kick inside the join would remove the player mid-join.
//!
//! Config: `plugins/cmdhide/config.yml`. Missing keys fall back to `policy::Config::default`,
//! which is also used when the file is absent.

mod bindings;
mod policy;

use std::collections::BTreeMap;

use parking_lot::Mutex;

use bindings::beichenmc::plugin::commands::{self, CommandSender, SenderKind};
use bindings::beichenmc::plugin::events::{self, Event, EventKind};
use bindings::beichenmc::plugin::types::{ChatTarget, Priority};
use bindings::beichenmc::plugin::{log, player, scheduler, server, storage};
use bindings::Guest;
use beichen_plugin_fmt::legacy_to_json;

/// The config file in the plugin's data directory (`plugins/cmdhide/`).
const CONFIG_FILE: &str = "config.yml";

/// How often the group of every online viewer is re-read (5 s at 20 TPS).
const POLICY_PERIOD_TICKS: u32 = 100;

/// The vanilla `command.unknown.command` text, English (`command::unknown_command` on the host).
const UNKNOWN_COMMAND: &str = "Unknown or incomplete command. See below for error";

/// What is applied to one viewer: the group the hidden set was built from, the compiled policy,
/// and the hidden root set itself.
struct Applied {
    group: Option<String>,
    /// Whether the bypass permission verdict applied when this was built.
    bypass: bool,
    policy: policy::Policy,
    hidden: Vec<String>,
}

/// Permission verdict with explicit-deny precedence: an explicit `false`
/// from the permission backend wins over grants, defaults and OP.
fn perm_granted(viewer: &str, node: &str) -> bool {
    player::explicit_permission(viewer, node) != Some(false) && player::has_permission(viewer, node)
}

/// Whether `viewer` bypasses group hiding via the configured node
/// (`bypass-permission`, default `beichen.cmdhide.bypass` = `op`).
/// An empty/blank `bypass-permission` disables bypass entirely.
fn viewer_bypasses(viewer: &str) -> bool {
    let Some(node) = with_state(|s| s.config.bypass_node().map(str::to_string)) else {
        return false;
    };
    perm_granted(viewer, &node)
}

fn effective_policy(viewer: &str, group: Option<&str>) -> (bool, policy::Policy) {
    let bypass = viewer_bypasses(viewer);
    let policy = with_state(|s| {
        if bypass {
            policy::Policy::BlockList(Default::default())
        } else {
            s.config.policy_for(group)
        }
    });
    (bypass, policy)
}

struct State {
    config: policy::Config,
    /// Online viewers (player id) with the policy applied.
    viewers: BTreeMap<String, Applied>,
    /// Viewers whose operator check waits for the next tick.
    op_checks: Vec<String>,
    /// The `run-task-timer` id of the group re-check.
    poll_task: u32,
}

/// Never held across a host call: a host call can re-enter the guest (a kick
/// fires the quit event), and this mutex is not reentrant.
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock();
    let state = guard.get_or_insert_with(|| State {
        config: policy::Config::default(),
        viewers: BTreeMap::new(),
        op_checks: Vec::new(),
        poll_task: 0,
    });
    f(state)
}

fn chat_target(sender: &CommandSender) -> ChatTarget {
    match sender.kind {
        SenderKind::Console => ChatTarget::Console,
        SenderKind::Player => {
            ChatTarget::Player(sender.player.clone().unwrap_or_else(|| sender.name.clone()))
        }
    }
}

/// Whether the viewer's group hides the command root `name` (lowercase).
/// Uses the cached viewer policy when available to avoid a per-command host lookup.
fn group_hides(viewer: &str, name: &str) -> bool {
    if let Some(hidden) = with_state(|s| s.viewers.get(viewer).map(|a| a.policy.is_hidden(name))) {
        return hidden;
    }
    let group = player::primary_group(viewer);
    effective_policy(viewer, group.as_deref()).1.is_hidden(name)
}

/// Make the hidden set of `viewer` match `group` against an already-fetched `roots` list:
/// show the roots that no longer hide, hide the new ones. Each call resends the viewer's tree once.
fn apply_with_roots(viewer: &str, group: Option<String>, roots: &[String]) {
    let (bypass, policy) = effective_policy(viewer, group.as_deref());
    let (policy, hidden, previous) = with_state(|s| {
        let hidden = policy.hidden_roots(roots);
        let previous = s.viewers.get(viewer).map(|a| a.hidden.clone()).unwrap_or_default();
        (policy, hidden, previous)
    });
    let added: Vec<String> = hidden.iter().filter(|h| !previous.contains(h)).cloned().collect();
    let removed: Vec<String> = previous.iter().filter(|h| !hidden.contains(h)).cloned().collect();
    if !removed.is_empty() {
        commands::show_nodes(viewer, &removed);
    }
    if !added.is_empty() {
        commands::hide_nodes(viewer, &added);
    }
    with_state(|s| {
        s.viewers.insert(viewer.to_string(), Applied { group, bypass, policy, hidden });
    });
}

/// Make the hidden set of `viewer` match `group`: show the roots that no
/// longer hide, hide the new ones. Each call resends the viewer's tree once.
fn apply(viewer: &str, group: Option<String>) {
    let roots = commands::root_names();
    apply_with_roots(viewer, group, &roots);
}

/// Re-read the group of every online viewer and re-apply the ones that changed.
/// When `op-protection` is enabled, also sweep online players in case someone was opped mid-session.
/// Hoists `commands::root_names()` once outside the loop (and skips it entirely when unchanged).
fn regroup_all() {
    let op_protection = with_state(|s| s.config.op_protection);
    let mut changed = Vec::new();
    for snapshot in player::online_players() {
        let group = player::primary_group(&snapshot.player);
        let bypass = viewer_bypasses(&snapshot.player);
        let is_changed = with_state(|s| {
            s.viewers
                .get(&snapshot.player)
                .is_none_or(|a| a.group != group || a.bypass != bypass)
        });
        if op_protection {
            check_operator(&snapshot.player);
        }
        if is_changed {
            changed.push((snapshot.player, group));
        }
    }
    if changed.is_empty() {
        return;
    }
    let roots = commands::root_names();
    for (viewer, group) in changed {
        apply_with_roots(&viewer, group, &roots);
    }
}

/// `PlayerJoin`: apply the viewer's group now, and queue the operator check.
fn on_join(viewer: &str) {
    apply(viewer, player::primary_group(viewer));
    with_state(|s| s.op_checks.push(viewer.to_string()));
    let _ = scheduler::run_task_later(1);
}

/// Enforce the operator allow-list for one joined viewer.
fn check_operator(viewer: &str) {
    let Some(info) = server::get_player_info(viewer) else { return };
    let (enabled, allowed) = with_state(|s| (s.config.op_protection, s.config.is_allowed_operator(&info.name)));
    if !enabled || !info.op || allowed {
        return;
    }
    // De-op first, so a rejoin lands as a normal player; `/deop` persists the
    // change and updates the live operator level.
    server::run_command_as_console(&format!("deop {}", info.name));
    let reason = with_state(|s| legacy_to_json(&s.config.kick_message));
    player::kick(viewer, &reason);
}

struct CmdHide;

impl Guest for CmdHide {
    fn on_enable() {
        events::register(EventKind::PlayerJoin, Priority::Normal, false);
        events::register(EventKind::PlayerQuit, Priority::Normal, false);
        // Ignore cancelled: a line another listener already stopped gets no custom list reply.
        events::register(EventKind::PlayerCommandPreprocess, Priority::Normal, true);
        let config = match storage::read_config(CONFIG_FILE) {
            Some(text) => policy::Config::from_yaml_over_defaults(&text).unwrap_or_else(|e| {
                log::log(log::Level::Warn, &format!("cmdhide: {CONFIG_FILE} unreadable ({e}), using the defaults"));
                policy::Config::default()
            }),
            None => {
                // Materialize the generic starter config on first enable so
                // the deployed group table is a file operators can edit
                // (deployment tiers are added there, not in the defaults).
                let cfg = policy::Config::default();
                let template = cfg.default_yaml_template();
                let _ = storage::write_file(CONFIG_FILE, template.as_bytes());
                cfg
            }
        };
        let poll_task = scheduler::run_task_timer(POLICY_PERIOD_TICKS, POLICY_PERIOD_TICKS);
        *STATE.lock() = Some(State {
            config,
            viewers: BTreeMap::new(),
            op_checks: Vec::new(),
            poll_task,
        });
    }

    fn on_event(_handler: u32, event: Event) -> Event {
        match event {
            Event::PlayerJoin(e) => {
                on_join(&e.player);
                Event::PlayerJoin(e)
            }
            Event::PlayerQuit(e) => {
                with_state(|s| {
                    s.viewers.remove(&e.player);
                    s.op_checks.retain(|p| *p != e.player);
                });
                Event::PlayerQuit(e)
            }
            Event::PlayerCommandPreprocess(mut e) => {
                if let Some(viewer) = e.player.clone() {
                    let name = e.name.to_ascii_lowercase();
                    // An explicit deny of the underlying node suppresses even
                    // the fake list/version reply for typed lines.
                    let list_denied = policy::is_plugin_list_name(&name)
                        && player::explicit_permission(&viewer, "bukkit.command.plugins") == Some(false);
                    let version_denied = policy::is_version_alias_name(&name)
                        && player::explicit_permission(&viewer, "bukkit.command.version") == Some(false);
                    if !list_denied
                        && !version_denied
                        && (policy::is_plugin_list_name(&name) || policy::is_version_alias_name(&name))
                    {
                        // Answer plugin-list and version-alias roots for players regardless of group.
                        let reply = with_state(|s| legacy_to_json(&s.config.pl_message));
                        server::send_chat(&ChatTarget::Player(viewer), &reply);
                        e.cancelled = true;
                    } else if group_hides(&viewer, &name) {
                        // Match vanilla's 2-line unknown-command error (red message line + gray
                        // click-to-suggest context line with red underlined typed line and red
                        // italic `command.context.here`).
                        let line = std::iter::once(e.name.as_str())
                            .chain(e.args.iter().map(String::as_str))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let line1 = serde_json::json!({
                            "text": UNKNOWN_COMMAND,
                            "color": "red",
                        })
                        .to_string();
                        let line2 = serde_json::json!({
                            "text": "",
                            "color": "gray",
                            "click_event": {
                                "action": "suggest_command",
                                "command": format!("/{line}"),
                            },
                            "extra": [
                                {
                                    "text": line,
                                    "color": "red",
                                    "underlined": true,
                                },
                                {
                                    "translate": "command.context.here",
                                    "color": "red",
                                    "italic": true,
                                },
                            ],
                        })
                        .to_string();
                        server::send_chat(&ChatTarget::Player(viewer.clone()), &line1);
                        server::send_chat(&ChatTarget::Player(viewer), &line2);
                        e.cancelled = true;
                    }
                }
                Event::PlayerCommandPreprocess(e)
            }
            other => other,
        }
    }

    fn on_command(sender: CommandSender, name: String, _args: Vec<String>) -> bool {
        if !policy::is_plugin_list_name(&name) {
            return false;
        }
        if matches!(sender.kind, SenderKind::Player) {
            let viewer = sender.player.as_deref().unwrap_or(&sender.name);
            if player::explicit_permission(viewer, "bukkit.command.plugins") == Some(false) {
                return false;
            }
        }
        let reply = with_state(|s| legacy_to_json(&s.config.pl_message));
        server::send_chat(&chat_target(&sender), &reply);
        true
    }

    fn on_task(task: u32) {
        if with_state(|s| s.poll_task) == task {
            regroup_all();
        }
        let checks = with_state(|s| std::mem::take(&mut s.op_checks));
        for viewer in checks {
            check_operator(&viewer);
        }
    }

    fn on_disable() {
        if let Some(state) = STATE.lock().take() {
            if state.poll_task != 0 {
                scheduler::cancel_task(state.poll_task);
            }
        }
    }

    fn on_tab_complete(_sender: CommandSender, _label: String, _args: Vec<String>) -> Vec<String> {
        Vec::new()
    }
}

bindings::export!(CmdHide with_types_in bindings);
