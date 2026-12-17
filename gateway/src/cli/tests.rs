use super::provider::*;
use super::*;
use crate::config::{Config, ModelConfig, ProviderConfig};
use clap::CommandFactory;

#[test]
fn cli_definition_is_valid() {
    Cli::command().debug_assert();
}

#[test]
fn parses_go_compatible_flags() {
    let c = Cli::try_parse_from(["liftgate", "install", "--sync=false", "--unlock-orchestrator"]).unwrap();
    assert!(matches!(c.command, Some(Command::Install { sync: false, unlock_orchestrator: Some(true) })));
    let c = Cli::try_parse_from(["liftgate", "install"]).unwrap();
    assert!(matches!(c.command, Some(Command::Install { sync: true, unlock_orchestrator: None })));
    let c = Cli::try_parse_from(["liftgate", "sync-antigravity", "--unlock-orchestrator=false"]).unwrap();
    assert!(matches!(c.command, Some(Command::SyncAntigravity { unlock_orchestrator: Some(false), remove: false, .. })));
    let c = Cli::try_parse_from(["liftgate", "agy", "--model", "x", "-p", "hi"]).unwrap();
    assert!(matches!(c.command, Some(Command::Agy { ref args }) if args == &["--model", "x", "-p", "hi"]));
    let c = Cli::try_parse_from(["liftgate", "serve", "--port", "24181", "--config", "c.json"]).unwrap();
    assert!(matches!(c.command, Some(Command::Serve { port: Some(24181), .. })));
    for argv in [
        vec!["liftgate", "chatgpt", "models", "--add", "--sync", "--json"],
        vec!["liftgate", "chatgpt", "disable", "acc-1"],
        vec!["liftgate", "chatgpt", "pool", "--strategy", "round-robin", "--sticky", "3"],
        vec!["liftgate", "chatgpt", "usage", "--force"],
        vec!["liftgate", "chatgpt", "list"],
        vec!["liftgate", "detect-local", "--add", "--sync", "--json"],
        vec!["liftgate", "add-provider", "--preset", "anthropic", "--api-key-env", "ANTHROPIC_API_KEY", "--context", "200000", "--sync"],
        vec!["liftgate", "hook", "pre-tool-use"],
        vec!["liftgate", "doctor", "--json"],
    ] {
        Cli::try_parse_from(&argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
    }
}

fn m(id: &str, alias: &str) -> ModelConfig {
    ModelConfig { id: id.into(), alias: alias.into(), ..Default::default() }
}

#[test]
fn alias_dedupe_matches_go() {
    let cfg = Config { providers: vec![ProviderConfig { id: "a".into(), models: vec![m("x", "gpt"), m("y", "b-gpt")], ..Default::default() }], ..Default::default() };
    let mut models = vec![m("gpt", "gpt"), m("other", "other")];
    dedupe_provider_aliases(&cfg, "b", "b", &mut models);
    // "gpt" is taken → "b-gpt" is taken too → "gpt-2".
    assert_eq!(models[0].alias, "gpt-2");
    assert_eq!(models[1].alias, "other");
    let mut models = vec![m("gpt", "gpt")];
    dedupe_provider_aliases(&cfg, "c", "c", &mut models);
    assert_eq!(models[0].alias, "c-gpt");
}

#[test]
fn presets_are_unique_and_valid() {
    let mut keys = std::collections::HashSet::new();
    for p in PRESETS {
        assert!(keys.insert(p.key), "duplicate preset {}", p.key);
        assert!(p.base_url.starts_with("http"), "{}", p.key);
        assert_eq!(crate::config::normalize_api_type(p.api), p.api, "{}", p.key);
    }
    assert!(find_preset("anthropic").is_some());
}

#[test]
fn embedded_plugin_extracts_complete_tree() {
    let dir = tempfile::tempdir().unwrap();
    super::plugin::extract_embedded(dir.path()).unwrap();
    for f in ["plugin.json", "mcp_config.json", "rules/AGENTS.md", "skills/liftgate/SKILL.md", "sidecars/liftgate_studio/main.mjs", "sidecars/liftgate_studio/sidecar.json"] {
        let on_disk = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin").join(f)).unwrap();
        assert_eq!(std::fs::read(dir.path().join(f)).unwrap(), on_disk, "{f} differs from plugin/");
    }
}

#[test]
fn add_provider_applies_known_model_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let run = |extra: &[&str]| {
        let mut argv = vec!["liftgate", "add-provider", "--preset", "openai-responses", "--model", "gpt-6.3-astra,gpt-5.4", "--api-key", "sk-test", "--config", path.to_str().unwrap()];
        argv.extend_from_slice(extra);
        let Some(Command::AddProvider(a)) = Cli::try_parse_from(&argv).unwrap().command else { panic!("not add-provider") };
        cmd_add_provider(a).unwrap();
        crate::config::Store::new(Some(path.clone())).unwrap().get()
    };
    let cfg = run(&[]);
    let models = &cfg.providers[0].models;
    let astra = models.iter().find(|m| m.id == "gpt-6.3-astra").unwrap();
    assert_eq!((astra.context_window, astra.thinking.default_level.as_str()), (272_000, "low"));
    assert!(astra.thinking.efforts.iter().any(|e| e == "ultra"));
    let other = models.iter().find(|m| m.id == "gpt-5.4").unwrap();
    assert_eq!((other.context_window, other.thinking.default_level.as_str()), (400_000, "high"));
    // An explicit --context wins over the table.
    let cfg = run(&["--context", "100000"]);
    assert!(cfg.providers[0].models.iter().all(|m| m.context_window == 100_000));
}

#[test]
fn legacy_config_dir_moves_once() {
    let base = tempfile::tempdir().unwrap();
    let (old, new) = (base.path().join("moonagy"), base.path().join("liftgate"));
    std::fs::create_dir_all(old.join("data")).unwrap();
    std::fs::write(old.join("config.json"), "{}").unwrap();
    std::fs::write(old.join("data").join("metrics.json"), "[]").unwrap();
    assert_eq!(crate::config::migrate_dir(&old, &new).unwrap().as_deref(), Some(new.as_path()));
    assert!(!old.exists());
    assert_eq!(std::fs::read_to_string(new.join("config.json")).unwrap(), "{}");
    assert!(new.join("data").join("metrics.json").is_file());
    // An existing Liftgate directory is never overwritten.
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("config.json"), "old").unwrap();
    assert!(crate::config::migrate_dir(&old, &new).unwrap().is_none());
    assert_eq!(std::fs::read_to_string(new.join("config.json")).unwrap(), "{}");
    // Nothing to move.
    assert!(crate::config::migrate_dir(&base.path().join("missing"), &base.path().join("x")).unwrap().is_none());
}

#[test]
fn plugin_replace_swaps_whole_folder() {
    let root = tempfile::tempdir().unwrap();
    let dst = root.path().join("config").join("plugins").join("liftgate");
    std::fs::create_dir_all(&dst).unwrap();
    std::fs::write(dst.join("stale.txt"), "old").unwrap();
    super::plugin::replace_dir(&dst, super::plugin::extract_embedded).unwrap();
    assert!(dst.join("plugin.json").is_file());
    assert!(!dst.join("stale.txt").exists(), "old files are not merged in");
    let leftovers: Vec<_> = std::fs::read_dir(root.path().join("config")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(leftovers, ["plugins"], "staging and backup folders are cleaned up");
    // A failing build leaves the installed plugin untouched.
    assert!(super::plugin::replace_dir(&dst, |_| anyhow::bail!("boom")).is_err());
    assert!(dst.join("plugin.json").is_file());
}

#[test]
fn plugin_update_in_place_overwrites_and_prunes() {
    let root = tempfile::tempdir().unwrap();
    let (src, dst) = (root.path().join("new"), root.path().join("old"));
    std::fs::create_dir_all(src.join("sidecars/studio")).unwrap();
    std::fs::create_dir_all(dst.join("sidecars/studio")).unwrap();
    std::fs::create_dir_all(dst.join("gone")).unwrap();
    std::fs::write(src.join("plugin.json"), "new").unwrap();
    std::fs::write(src.join("sidecars/studio/main.mjs"), "new").unwrap();
    std::fs::write(dst.join("plugin.json"), "old").unwrap();
    std::fs::write(dst.join("sidecars/studio/main.mjs"), "old").unwrap();
    std::fs::write(dst.join("sidecars/studio/stale.mjs"), "old").unwrap();
    std::fs::write(dst.join("gone/x"), "old").unwrap();
    super::plugin::update_in_place(&src, &dst).unwrap();
    assert_eq!(std::fs::read_to_string(dst.join("plugin.json")).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(dst.join("sidecars/studio/main.mjs")).unwrap(), "new");
    assert!(!dst.join("sidecars/studio/stale.mjs").exists());
    assert!(!dst.join("gone").exists());
}

#[test]
fn subscription_models_merge_keeps_user_settings() {
    let mut off = super::chatgpt::subscription_model(&crate::auth::ChatGPTModelInfo { id: "gpt-6-sol".into(), ..Default::default() }, 272_000);
    off.enabled = false;
    off.alias = "my-sol".into();
    let manual = super::chatgpt::subscription_model(&crate::auth::ChatGPTModelInfo { id: "gpt-manual".into(), ..Default::default() }, 272_000);
    let fetched: Vec<_> =
        ["gpt-6.3-astra", "gpt-6-sol"].iter().map(|id| super::chatgpt::subscription_model(&crate::auth::ChatGPTModelInfo { id: id.to_string(), ..Default::default() }, 272_000)).collect();
    let merged = super::chatgpt::merge_subscription_models(&[off, manual], fetched);
    let ids: Vec<_> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gpt-6.3-astra", "gpt-6-sol", "gpt-manual"], "hand-added models are kept at the end");
    assert!(merged[0].enabled, "new models are added enabled");
    assert!(!merged[1].enabled && merged[1].alias == "my-sol", "existing settings are kept");
}
