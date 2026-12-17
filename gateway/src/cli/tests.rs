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
    let c = Cli::try_parse_from(["moonagy", "install", "--sync=false", "--unlock-orchestrator"]).unwrap();
    assert!(matches!(c.command, Some(Command::Install { sync: false, unlock_orchestrator: Some(true) })));
    let c = Cli::try_parse_from(["moonagy", "install"]).unwrap();
    assert!(matches!(c.command, Some(Command::Install { sync: true, unlock_orchestrator: None })));
    let c = Cli::try_parse_from(["moonagy", "sync-antigravity", "--unlock-orchestrator=false"]).unwrap();
    assert!(matches!(c.command, Some(Command::SyncAntigravity { unlock_orchestrator: Some(false), remove: false, .. })));
    let c = Cli::try_parse_from(["moonagy", "agy", "--model", "x", "-p", "hi"]).unwrap();
    assert!(matches!(c.command, Some(Command::Agy { ref args }) if args == &["--model", "x", "-p", "hi"]));
    let c = Cli::try_parse_from(["moonagy", "serve", "--port", "24181", "--config", "c.json"]).unwrap();
    assert!(matches!(c.command, Some(Command::Serve { port: Some(24181), .. })));
    for argv in [
        vec!["moonagy", "chatgpt", "models", "--add", "--sync", "--json"],
        vec!["moonagy", "chatgpt", "disable", "acc-1"],
        vec!["moonagy", "chatgpt", "pool", "--strategy", "round-robin", "--sticky", "3"],
        vec!["moonagy", "chatgpt", "usage", "--force"],
        vec!["moonagy", "chatgpt", "list"],
        vec!["moonagy", "detect-local", "--add", "--sync", "--json"],
        vec!["moonagy", "add-provider", "--preset", "anthropic", "--api-key-env", "ANTHROPIC_API_KEY", "--context", "200000", "--sync"],
        vec!["moonagy", "hook", "pre-tool-use"],
        vec!["moonagy", "doctor", "--json"],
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
    for f in ["plugin.json", "mcp_config.json", "rules/AGENTS.md", "skills/moonagy/SKILL.md", "sidecars/moonagy_studio/main.mjs", "sidecars/moonagy_studio/sidecar.json"] {
        let on_disk = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin").join(f)).unwrap();
        assert_eq!(std::fs::read(dir.path().join(f)).unwrap(), on_disk, "{f} differs from plugin/");
    }
}

#[test]
fn add_provider_applies_known_model_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let run = |extra: &[&str]| {
        let mut argv = vec!["moonagy", "add-provider", "--preset", "openai-responses", "--model", "gpt-6.3-astra,gpt-5.4", "--api-key", "sk-test", "--config", path.to_str().unwrap()];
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
