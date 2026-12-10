//! Command-visibility policy: the per-group command list, the operator allow-list,
//! and the customizable plugin-list message, read from `plugins/cmdhide/config.yml`.
//! Pure data: no host calls, so the guest's `lib.rs` owns every side effect.
//!
//! Config list semantics: `!name` blocks `name`, `'*'` marks the block-list mode
//! (everything not blocked is visible), and a group without `'*'` is an allow-list
//! (only its listed names are visible; `Test: commands: []` blocks everything).
//! Extra legacy config keys (`op-message`, `command_spam`, `update-notify`,
//! `blocked-command-message`, `debug`) are not used here: blocked commands answer
//! with the vanilla unknown-command error.
//!
//! Group selection is by primary permission group: the group whose name matches
//! it, else `default`. `priority` is unused. `inherited-groups` entries merge into
//! the main group's list, and the allow/block mode comes from the main group.

use std::collections::BTreeSet;

/// One `groups.<name>` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    /// `commands` — `!name` blocks `name`, `'*'` (main group only) picks the
    /// block-list mode.
    pub commands: Vec<String>,
    /// `inherited-groups` — their entries merge into this group's list.
    pub inherited: Vec<String>,
}

/// The `config.yml` keys with built-in defaults. Missing keys fall back to these defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// `op-protection` — enables the operator allow-list (default `false`).
    pub op_protection: bool,
    /// `allowed-operators`.
    pub allowed_operators: Vec<String>,
    /// `unauthorized-operator-kick-message` (legacy `&` codes).
    pub kick_message: String,
    /// `/pl-message`: the customizable plugin list reply.
    pub pl_message: String,
    /// `groups`, config order.
    pub groups: Vec<Group>,
}

/// The hidden/visible decision for one player.
#[derive(Clone, Debug, PartialEq)]
pub enum Policy {
    /// Main group lists `'*'`: every root except these names is visible.
    BlockList(BTreeSet<String>),
    /// Main group without `'*'`: only these roots are visible (empty = none).
    AllowList(BTreeSet<String>),
}

impl Policy {
    /// Whether root command `root` is hidden for this player.
    pub fn is_hidden(&self, root: &str) -> bool {
        let name = root.to_ascii_lowercase();
        match self {
            Self::BlockList(blocked) => blocked.contains(&name),
            Self::AllowList(allowed) => !allowed.contains(&name),
        }
    }

    /// The roots of `roots` that this policy hides.
    pub fn hidden_roots(&self, roots: &[String]) -> Vec<String> {
        roots.iter().filter(|r| self.is_hidden(r)).cloned().collect()
    }
}

impl Default for Config {
    /// Built-in default policy configuration.
    fn default() -> Self {
        let group = |name: &str, commands: &[&str], inherited: &[&str]| Group {
            name: name.to_string(),
            commands: commands.iter().map(|s| s.to_string()).collect(),
            inherited: inherited.iter().map(|s| s.to_string()).collect(),
        };
        Config {
            op_protection: false,
            allowed_operators: vec!["Player1".to_string(), "Player2".to_string()],
            kick_message: "&cYou are not allowed to be an operator".to_string(),
            pl_message: "Plugins (0):".to_string(),
            groups: vec![
                group(
                    "default",
                    &[
                        "!ver",
                        "!version",
                        "!about",
                        "!bukkit",
                        "!icanhasbukkit",
                        "!help",
                        "!?",
                        "!me",
                        "!minecraft:me",
                        "!minecraft:help",
                        "!bukkit:?",
                        "!bukkit:help",
                        "!plugins",
                        "!pl",
                        "!bukkit:pl",
                        "!bukkit:plugins",
                        "!bukkit:ver",
                        "!bukkit:version",
                        "!bukkit:about",
                        "*",
                    ],
                    &["Test"],
                ),
                group("Test", &[], &[]),
                group("bypass", &["*"], &[]),
            ],
        }
    }
}

impl Config {
    /// Parse a `config.yml` document over the defaults. A present `groups` map
    /// replaces the default groups: the file's groups are the plugin's whole
    /// group table.
    pub fn from_yaml_over_defaults(text: &str) -> Result<Self, serde_yaml::Error> {
        let v: serde_yaml::Value = serde_yaml::from_str(text)?;
        let mut cfg = Self::default();
        if let Some(flag) = v.get("op-protection").and_then(|x| x.as_bool()) {
            cfg.op_protection = flag;
        }
        if let Some(list) = v.get("allowed-operators").and_then(|x| x.as_sequence()) {
            cfg.allowed_operators = list.iter().filter_map(|x| x.as_str()).map(str::to_string).collect();
        }
        if let Some(s) = v.get("unauthorized-operator-kick-message").and_then(|x| x.as_str()) {
            cfg.kick_message = s.to_string();
        }
        if let Some(s) = v.get("/pl-message").and_then(|x| x.as_str()) {
            cfg.pl_message = s.to_string();
        }
        if let Some(map) = v.get("groups").and_then(|x| x.as_mapping()) {
            cfg.groups = map
                .iter()
                .filter_map(|(k, g)| {
                    let name = k.as_str()?;
                    let list = |key: &str| -> Vec<String> {
                        g.get(key)
                            .and_then(|x| x.as_sequence())
                            .map(|seq| seq.iter().filter_map(|x| x.as_str()).map(str::to_string).collect())
                            .unwrap_or_default()
                    };
                    Some(Group {
                        name: name.to_string(),
                        commands: list("commands"),
                        inherited: list("inherited-groups"),
                    })
                })
                .collect();
        }
        Ok(cfg)
    }

    /// `allowed-operators` membership (case-insensitive).
    pub fn is_allowed_operator(&self, name: &str) -> bool {
        self.allowed_operators.iter().any(|op| op.eq_ignore_ascii_case(name))
    }

    /// The command policy for a primary permission group. The main group's own
    /// `'*'` picks the mode, `!name` entries block, and `inherited-groups`
    /// entries merge (the group mode comes from the main group). No
    /// matching group → `default`; no `default` either → nothing hidden.
    pub fn policy_for(&self, primary_group: Option<&str>) -> Policy {
        let main = primary_group
            .and_then(|g| self.groups.iter().find(|x| x.name.eq_ignore_ascii_case(g)))
            .or_else(|| self.groups.iter().find(|x| x.name.eq_ignore_ascii_case("default")));
        let Some(main) = main else {
            return Policy::BlockList(BTreeSet::new());
        };
        // Inherited entries (transitively, cycle-safe).
        let mut inherited_entries: Vec<String> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        seen.insert(main.name.to_ascii_lowercase());
        let mut queue: Vec<String> = main.inherited.clone();
        while let Some(name) = queue.pop() {
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            if let Some(g) = self.groups.iter().find(|x| x.name.eq_ignore_ascii_case(&name)) {
                inherited_entries.extend(g.commands.iter().cloned());
                queue.extend(g.inherited.iter().cloned());
            }
        }
        if main.commands.iter().any(|c| c == "*") {
            let mut blocked: BTreeSet<String> = inherited_entries
                .iter()
                .filter_map(|e| e.strip_prefix('!').map(str::to_ascii_lowercase))
                .collect();
            for c in &main.commands {
                if let Some(neg) = c.strip_prefix('!') {
                    blocked.insert(neg.to_ascii_lowercase());
                } else if c != "*" {
                    // Explicit positive entry in main group unblocks an inherited `!cmd`.
                    blocked.remove(&c.to_ascii_lowercase());
                }
            }
            Policy::BlockList(blocked)
        } else {
            let mut allowed: BTreeSet<String> = inherited_entries
                .iter()
                .filter(|c| !c.starts_with('!') && c.as_str() != "*")
                .map(|c| c.to_ascii_lowercase())
                .collect();
            for e in &inherited_entries {
                if let Some(neg) = e.strip_prefix('!') {
                    allowed.remove(&neg.to_ascii_lowercase());
                }
            }
            for c in &main.commands {
                if let Some(neg) = c.strip_prefix('!') {
                    allowed.remove(&neg.to_ascii_lowercase());
                } else if c != "*" {
                    allowed.insert(c.to_ascii_lowercase());
                }
            }
            Policy::AllowList(allowed)
        }
    }

    /// The roots of `roots` (every command root the server knows) that the
    /// policy for `primary_group` hides.
    #[cfg(test)]
    pub fn hidden_roots(&self, primary_group: Option<&str>, roots: &[String]) -> Vec<String> {
        self.policy_for(primary_group).hidden_roots(roots)
    }
}

/// `/pl`, `/plugins` and their `bukkit:` forms: the commands that answer the fake
/// plugin list.
pub fn is_plugin_list_name(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "pl" | "plugins" | "bukkit:pl" | "bukkit:plugins")
}

/// `/version`, `/ver` and their `bukkit:` forms: the commands a player gets the
/// custom plugin list reply for (console keeps the real version).
pub fn is_version_alias_name(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "version" | "ver" | "bukkit:version" | "bukkit:ver")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_defaults_match_the_deployed_config() {
        let cfg = Config::default();
        assert!(!cfg.op_protection);
        assert_eq!(cfg.allowed_operators, vec!["Player1", "Player2"]);
        assert_eq!(cfg.pl_message, "Plugins (0):");
        assert_eq!(cfg.groups.len(), 3);
        let policy = cfg.policy_for(Some("player1")); // unknown primary → default
        assert!(policy.is_hidden("me") && policy.is_hidden("Bukkit:Pl"));
        assert!(!policy.is_hidden("give") && !policy.is_hidden("tp"));
    }

    #[test]
    fn groups_by_primary_group() {
        let cfg = Config::default();
        // `bypass` lists `'*'` only → nothing hidden.
        let bypass = cfg.policy_for(Some("bypass"));
        assert!(!bypass.is_hidden("me") && !bypass.is_hidden("give"));
        // `Test` (`commands: []`) hides everything; `default` inherits `Test`
        // but keeps its own block-list mode (the mode comes from the main group).
        assert!(cfg.policy_for(Some("Test")).is_hidden("give"));
        assert!(cfg.policy_for(Some("Test")).is_hidden("anything"));
        let default = cfg.policy_for(Some("default"));
        assert!(default.is_hidden("me") && !default.is_hidden("give"));
        // No primary group → `default`.
        assert_eq!(cfg.policy_for(None), default);
    }

    #[test]
    fn inherited_entries_merge_but_the_main_group_picks_the_mode() {
        let cfg = Config::from_yaml_over_defaults(
            "groups:\n  main:\n    commands: ['*', '!give']\n    inherited-groups: [extra]\n  extra:\n    commands: ['!tp']\n    inherited-groups: []\n",
        )
        .expect("parse");
        let policy = cfg.policy_for(Some("main"));
        assert!(policy.is_hidden("give") && policy.is_hidden("tp"), "inherited block merges: {policy:?}");
        assert!(!policy.is_hidden("me"));
    }

    #[test]
    fn allow_list_group_only_shows_listed_roots() {
        let cfg = Config::from_yaml_over_defaults("groups:\n  only:\n    commands: ['give']\n    inherited-groups: []\n")
            .expect("parse");
        let policy = cfg.policy_for(Some("only"));
        assert!(!policy.is_hidden("give"));
        assert!(policy.is_hidden("me") && policy.is_hidden("tp"));
    }

    #[test]
    fn hidden_roots_of_a_block_list_and_an_allow_list() {
        let cfg = Config::default();
        let roots: Vec<String> = ["me", "give", "version", "list"].iter().map(|s| s.to_string()).collect();
        assert_eq!(cfg.hidden_roots(Some("default"), &roots), ["me", "version"]);
        assert!(cfg.hidden_roots(Some("bypass"), &roots).is_empty());
        assert_eq!(cfg.hidden_roots(Some("Test"), &roots), roots);
    }

    #[test]
    fn plugin_list_names() {
        for r in ["pl", "plugins", "bukkit:pl", "bukkit:Plugins"] {
            assert!(is_plugin_list_name(r), "{r}");
        }
        for r in ["ver", "version", "minecraft:pl", "give"] {
            assert!(!is_plugin_list_name(r), "{r}");
        }
        for r in ["ver", "version", "bukkit:ver", "BUKKIT:version"] {
            assert!(is_version_alias_name(r), "{r}");
        }
        assert!(!is_version_alias_name("bukkit:about"));
    }

    #[test]
    fn main_group_overrides_inherited_blocks_and_allows_without_cycling() {
        let cfg = Config::from_yaml_over_defaults(
            "groups:\n\
             \x20 base_block:\n\
             \x20   commands: ['*', '!me', '!ver']\n\
             \x20   inherited-groups: []\n\
             \x20 vip_block:\n\
             \x20   commands: ['*', 'me']\n\
             \x20   inherited-groups: [base_block]\n\
             \x20 base_allow:\n\
             \x20   commands: ['help', 'spawn', 'msg']\n\
             \x20   inherited-groups: [sub_allow]\n\
             \x20 sub_allow:\n\
             \x20   commands: ['!spawn']\n\
             \x20   inherited-groups: [base_allow]\n",
        )
        .expect("parse");

        // Block-list child re-allows `me` while keeping `!ver` blocked.
        let vip = cfg.policy_for(Some("vip_block"));
        assert!(!vip.is_hidden("me"));
        assert!(vip.is_hidden("ver"));

        // Allow-list child excludes `spawn` inherited from `base_allow` and terminates on cycle.
        let sub = cfg.policy_for(Some("sub_allow"));
        assert!(!sub.is_hidden("help"));
        assert!(!sub.is_hidden("msg"));
        assert!(sub.is_hidden("spawn"));
    }
}
