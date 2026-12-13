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
    /// `bypass-permission` — viewers holding this node (and not explicitly
    /// denied it) see every root regardless of group policy. The manifest
    /// defaults it to `op`, so operators bypass through the permission
    /// system and an explicit deny in the permission backend wins over OP.
    pub bypass_permission: String,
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
            bypass_permission: "beichen.cmdhide.bypass".to_string(),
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
    /// merges over the default groups by name (a file group replaces the
    /// default group of the same name; unmentioned defaults such as
    /// `default` and `bypass` are retained), so a partial deployment config
    /// cannot silently drop the fallback group.
    pub fn from_yaml_over_defaults(text: &str) -> Result<Self, serde_yaml::Error> {
        let v: serde_yaml::Value = serde_yaml::from_str(text)?;
        let mut cfg = Self::default();
        if let Some(raw_perm) = v.get("bypass-permission") {
            match raw_perm {
                serde_yaml::Value::String(perm) => cfg.bypass_permission = perm.trim().to_string(),
                serde_yaml::Value::Null => cfg.bypass_permission.clear(),
                _ => {}
            }
        }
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
            for (k, g) in map.iter() {
                let Some(name) = k.as_str() else { continue };
                let list = |key: &str| -> Vec<String> {
                    g.get(key)
                        .and_then(|x| x.as_sequence())
                        .map(|seq| seq.iter().filter_map(|x| x.as_str()).map(str::to_string).collect())
                        .unwrap_or_default()
                };
                let group = Group {
                    name: name.to_string(),
                    commands: list("commands"),
                    inherited: list("inherited-groups"),
                };
                match cfg.groups.iter_mut().find(|existing| existing.name.eq_ignore_ascii_case(name)) {
                    Some(existing) => *existing = group,
                    None => cfg.groups.push(group),
                }
            }
        }
        Ok(cfg)
    }

    /// A starter `config.yml` written on first enable when the file is
    /// absent, so the deployed groups are visible and editable instead of
    /// existing only as built-in defaults. Deployment-specific groups are
    /// added here by the operator (see README); this template is generic.
    pub fn default_yaml_template(&self) -> String {
        let scalar = |s: &str| serde_yaml::to_string(s).expect("serialize YAML string");
        let mut out = String::new();
        out.push_str("# cmdhide — per-group command hiding. Groups merge over the\n# built-in defaults by name; `!name` blocks a root, `'*'` in a group\n# selects block-list mode (without it, only listed roots are visible).\n");
        out.push_str(&format!("bypass-permission: {}\n", scalar(&self.bypass_permission).trim_end()));
        out.push_str(&format!("op-protection: {}\n", self.op_protection));
        out.push_str("/pl-message: ");
        out.push_str(scalar(&self.pl_message).trim_end());
        out.push('\n');
        out.push_str("allowed-operators:\n");
        for op in &self.allowed_operators {
            out.push_str(&format!("  - {}\n", scalar(op).trim_end()));
        }
        out.push_str(&format!(
            "unauthorized-operator-kick-message: {}\n",
            scalar(&self.kick_message).trim_end()
        ));
        out.push_str("groups:\n");
        for g in &self.groups {
            out.push_str(&format!("  {}:\n", scalar(&g.name).trim_end()));
            if g.commands.is_empty() {
                out.push_str("    commands: []\n");
            } else {
                out.push_str("    commands:\n");
                for c in &g.commands {
                    out.push_str(&format!("      - {}\n", scalar(c).trim_end()));
                }
            }
            if g.inherited.is_empty() {
                out.push_str("    inherited-groups: []\n");
            } else {
                out.push_str("    inherited-groups:\n");
                for c in &g.inherited {
                    out.push_str(&format!("      - {}\n", scalar(c).trim_end()));
                }
            }
        }
        out
    }

    /// The trimmed bypass permission node, or `None` when empty (bypass disabled).
    pub fn bypass_node(&self) -> Option<&str> {
        let node = self.bypass_permission.trim();
        if node.is_empty() { None } else { Some(node) }
    }

    /// `allowed-operators` membership (case-insensitive).
    pub fn is_allowed_operator(&self, name: &str) -> bool {
        self.allowed_operators.iter().any(|op| op.eq_ignore_ascii_case(name))
    }

    /// The command policy for a primary permission group. The main group's own
    /// `'*'` picks the mode, `!name` entries block, and `inherited-groups`
    /// resolve ancestor-first (cycle-safe) so intermediate groups' positive
    /// re-allows or negations are preserved and overridden by descendants.
    /// No matching group → `default`; no `default` either → nothing hidden.
    pub fn policy_for(&self, primary_group: Option<&str>) -> Policy {
        let main = primary_group
            .and_then(|g| self.groups.iter().find(|x| x.name.eq_ignore_ascii_case(g)))
            .or_else(|| self.groups.iter().find(|x| x.name.eq_ignore_ascii_case("default")));
        let Some(main) = main else {
            return Policy::BlockList(BTreeSet::new());
        };

        // Post-order DFS collects reachable groups ancestor-first, cycle-safe,
        // with `main` always last so each tier applies its `!neg` and positive
        // entries on top of its resolved parent(s).
        fn collect_postorder<'a>(
            groups: &'a [Group],
            group: &'a Group,
            seen: &mut BTreeSet<String>,
            order: &mut Vec<&'a Group>,
        ) {
            if !seen.insert(group.name.to_ascii_lowercase()) {
                return;
            }
            for parent_name in &group.inherited {
                if let Some(parent) = groups.iter().find(|x| x.name.eq_ignore_ascii_case(parent_name)) {
                    collect_postorder(groups, parent, seen, order);
                }
            }
            order.push(group);
        }

        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut order: Vec<&Group> = Vec::new();
        collect_postorder(&self.groups, main, &mut seen, &mut order);

        if main.commands.iter().any(|c| c == "*") {
            let mut blocked: BTreeSet<String> = BTreeSet::new();
            for group in order {
                for c in &group.commands {
                    if let Some(neg) = c.strip_prefix('!') {
                        blocked.insert(neg.to_ascii_lowercase());
                    } else if c != "*" {
                        // Explicit positive entry unblocks an inherited `!cmd`.
                        blocked.remove(&c.to_ascii_lowercase());
                    }
                }
            }
            Policy::BlockList(blocked)
        } else {
            let mut allowed: BTreeSet<String> = BTreeSet::new();
            for group in order {
                for c in &group.commands {
                    if let Some(neg) = c.strip_prefix('!') {
                        allowed.remove(&neg.to_ascii_lowercase());
                    } else if c != "*" {
                        allowed.insert(c.to_ascii_lowercase());
                    }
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
    fn file_groups_merge_over_defaults_retaining_fallback_groups() {
        // A deployment config defining only its staff tier must not drop
        // the built-in `default` fallback or `bypass` groups.
        let cfg = Config::from_yaml_over_defaults(
            "groups:\n  staff:\n    commands: ['*', '!reload']\n    inherited-groups: [default]\n",
        )
        .expect("parse");
        assert!(cfg.groups.iter().any(|g| g.name == "default"));
        assert!(cfg.groups.iter().any(|g| g.name == "bypass"));
        assert!(cfg.groups.iter().any(|g| g.name == "staff"));
        // Unknown primary falls back to the retained default group.
        assert!(cfg.policy_for(Some("player1")).is_hidden("me"));
        // Staff inherits default blocks (`me`) plus its own (`reload`).
        let staff = cfg.policy_for(Some("staff"));
        assert!(staff.is_hidden("me") && staff.is_hidden("reload"));
        assert!(!staff.is_hidden("give"));
        // A file group replaces the same-named default instead of duplicating it.
        let cfg2 = Config::from_yaml_over_defaults(
            "groups:\n  default:\n    commands: ['*', '!give']\n",
        )
        .expect("parse");
        assert_eq!(cfg2.groups.iter().filter(|g| g.name.eq_ignore_ascii_case("default")).count(), 1);
        assert!(cfg2.policy_for(None).is_hidden("give"));
        assert!(!cfg2.policy_for(None).is_hidden("me"));
    }

    #[test]
    fn default_template_roundtrips_to_the_default_config() {
        let rendered = Config::default().default_yaml_template();
        let parsed = Config::from_yaml_over_defaults(&rendered).expect("template parses");
        assert_eq!(parsed, Config::default());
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

    #[test]
    fn multi_level_blocklist_preserves_intermediate_positive_reallows() {
        // C05 3-level chain: default blocks `!invsee` & `!co` -> host inherits default
        // and re-allows `invsee` -> staff inherits host and re-allows `co`.
        let cfg = Config::from_yaml_over_defaults(
            "groups:\n\
             \x20 default:\n\
             \x20   commands: ['*', '!invsee', '!co', '!reload']\n\
             \x20   inherited-groups: []\n\
             \x20 host:\n\
             \x20   commands: ['*', 'invsee']\n\
             \x20   inherited-groups: [default]\n\
             \x20 staff:\n\
             \x20   commands: ['*', 'co']\n\
             \x20   inherited-groups: [host]\n",
        )
        .expect("parse");

        let default = cfg.policy_for(Some("default"));
        assert!(default.is_hidden("invsee"));
        assert!(default.is_hidden("co"));
        assert!(default.is_hidden("reload"));

        let host = cfg.policy_for(Some("host"));
        assert!(!host.is_hidden("invsee"), "host re-allows invsee");
        assert!(host.is_hidden("co"), "host still inherits !co");
        assert!(host.is_hidden("reload"));

        let staff = cfg.policy_for(Some("staff"));
        assert!(!staff.is_hidden("invsee"), "staff must keep host's re-allow of invsee");
        assert!(!staff.is_hidden("co"), "staff re-allows co");
        assert!(staff.is_hidden("reload"), "staff still inherits !reload from default");
    }

    #[test]
    fn multi_level_allowlist_and_cycles_apply_ancestor_first() {
        let cfg = Config::from_yaml_over_defaults(
            "groups:\n\
             \x20 tier1:\n\
             \x20   commands: ['help', 'spawn', '!secret']\n\
             \x20   inherited-groups: []\n\
             \x20 tier2:\n\
             \x20   commands: ['!spawn', 'secret', 'home']\n\
             \x20   inherited-groups: [tier1]\n\
             \x20 tier3:\n\
             \x20   commands: ['tpa']\n\
             \x20   inherited-groups: [tier2]\n\
             \x20 cyc_a:\n\
             \x20   commands: ['*', '!ban', 'kick']\n\
             \x20   inherited-groups: [cyc_b]\n\
             \x20 cyc_b:\n\
             \x20   commands: ['*', '!kick', 'ban']\n\
             \x20   inherited-groups: [cyc_a]\n",
        )
        .expect("parse");

        // tier3 inherits tier2's re-allow of `secret` and removal of `spawn`, plus `help`, `home`, `tpa`.
        let t3 = cfg.policy_for(Some("tier3"));
        assert!(!t3.is_hidden("help"));
        assert!(!t3.is_hidden("secret"), "intermediate re-allow must survive grandparent negation");
        assert!(!t3.is_hidden("home"));
        assert!(!t3.is_hidden("tpa"));
        assert!(t3.is_hidden("spawn"), "intermediate negation must survive");

        // Cycle terminates cleanly with the main group's overrides winning last.
        let ca = cfg.policy_for(Some("cyc_a"));
        assert!(ca.is_hidden("ban"));
        assert!(!ca.is_hidden("kick"));
        let cb = cfg.policy_for(Some("cyc_b"));
        assert!(!cb.is_hidden("ban"));
        assert!(cb.is_hidden("kick"));
    }

    #[test]
    fn bypass_permission_trims_and_empty_disables_bypass() {
        let trimmed = Config::from_yaml_over_defaults("bypass-permission: '  custom.bypass  '\n").unwrap();
        assert_eq!(trimmed.bypass_node(), Some("custom.bypass"));

        let empty = Config::from_yaml_over_defaults("bypass-permission: ''\n").unwrap();
        assert_eq!(empty.bypass_node(), None);

        let spaces = Config::from_yaml_over_defaults("bypass-permission: '   '\n").unwrap();
        assert_eq!(spaces.bypass_node(), None);

        let null_val = Config::from_yaml_over_defaults("bypass-permission: null\n").unwrap();
        assert_eq!(null_val.bypass_node(), None);
    }
}
