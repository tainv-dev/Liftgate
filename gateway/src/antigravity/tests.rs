use super::*;
use crate::config::{ModelConfig, ProviderConfig};
use std::sync::Arc;

fn sandbox(dir: &tempfile::TempDir, windows: bool) -> HostEnv {
    HostEnv {
        home: dir.path().join("home"),
        config_dir: dir.path().join("cfg"),
        appdata: Some(dir.path().join("appdata")),
        xdg_config_home: Some(dir.path().join("xdg")),
        shell: "/bin/bash".into(),
        zdotdir: None,
        windows,
        macos: false,
        user_env: crate::antigravity::UserEnv::File(dir.path().join("user-env.json")),
    }
}

fn cfg() -> Config {
    let mut c = Config::default();
    c.providers.push(ProviderConfig {
        id: "oai".into(),
        enabled: true,
        models: vec![
            ModelConfig { id: "gpt-6.3-astra".into(), name: "GPT-6.3-Astra".into(), enabled: true, ..Default::default() },
            ModelConfig { id: "off".into(), enabled: false, ..Default::default() },
        ],
        ..Default::default()
    });
    c.antigravity.model_prefix = "Liftgate/".into();
    c
}

#[test]
fn apply_and_remove_preserve_user_settings() {
    let dir = tempfile::tempdir().unwrap();
    let env = sandbox(&dir, false);
    std::fs::create_dir_all(env.home.join(".gemini/antigravity-cli")).unwrap();
    std::fs::write(env.home.join(".bashrc"), "alias ll='ls -l'\n").unwrap();
    let settings = env.default_settings_path();
    std::fs::write(&settings, r#"{"oauth":{"token":"keep-me"},"customModelsConfig":{"customModels":[{"modelName":"gemini-api://other/models/x","label":"Mine"}]}}"#).unwrap();
    // IDE installed (XDG layout) with JSONC and a real user key
    let ide_dir = env.xdg_config_home.clone().unwrap().join("Antigravity IDE/User");
    std::fs::create_dir_all(&ide_dir).unwrap();
    std::fs::write(ide_dir.join("settings.json"), "{\n // theme\n \"workbench.colorTheme\": \"Dark\",\n \"codeiumDev.languageServerEnv\": {\"GEMINI_API_KEY\": \"real-key\"},\n}").unwrap();

    let c = cfg();
    let st = apply_sync_with(&c, &env).unwrap();
    assert!(st.settings_changed);
    assert!(st.in_sync, "{st:?}");
    assert_eq!(st.synced_keys, vec!["Liftgate/GPT-6.3-Astra".to_string()]);
    assert!(st.backup_exists && st.desktop_hook.installed && st.ide.installed);
    let doc: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(doc["oauth"]["token"], "keep-me");
    let models = doc["customModelsConfig"]["customModels"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[1]["modelName"], "gemini-api://http://127.0.0.1:24180/models/gpt-6.3-astra");

    let ide: Value = serde_json::from_slice(&std::fs::read(ide_dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(ide["workbench.colorTheme"], "Dark");
    assert_eq!(ide["jetski.cloudCodeUrl"], "http://127.0.0.1:24180");
    assert_eq!(ide["codeiumDev.disableOneLS"], true);
    assert_eq!(ide["codeiumDev.languageServerEnv"]["GEMINI_API_KEY"], "real-key", "never clobber a real key");
    assert!(!st.ide.in_sync, "real key means the IDE is not routed through liftgate");

    let bashrc = std::fs::read_to_string(env.home.join(".bashrc")).unwrap();
    assert!(bashrc.starts_with("alias ll") && bashrc.contains(envhook::MARKER_BEGIN));
    assert!(std::fs::read_to_string(env.config_dir.join("env.sh")).unwrap().contains("ANTIGRAVITY_RESOLVING_ENVIRONMENT"));

    // second apply is a no-op
    assert!(!apply_sync_with(&c, &env).unwrap().settings_changed);

    let st = remove_sync_with(&c, &env).unwrap();
    assert!(st.settings_changed);
    let doc: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(doc["customModelsConfig"]["customModels"].as_array().unwrap().len(), 1);
    assert_eq!(doc["oauth"]["token"], "keep-me");
    assert_eq!(std::fs::read_to_string(env.home.join(".bashrc")).unwrap(), "alias ll='ls -l'\n");
    assert!(!env.config_dir.join("env.sh").exists());
    let ide: Value = serde_json::from_slice(&std::fs::read(ide_dir.join("settings.json")).unwrap()).unwrap();
    assert!(ide.get("jetski.cloudCodeUrl").is_none());
    assert_eq!(ide["codeiumDev.languageServerEnv"]["GEMINI_API_KEY"], "real-key");
    assert!(!remove_sync_with(&c, &env).unwrap().settings_changed);
}

#[test]
fn windows_routes_antigravity_through_user_env() {
    let dir = tempfile::tempdir().unwrap();
    let env = sandbox(&dir, true);
    let st = apply_sync_with(&cfg(), &env).unwrap();
    assert!(st.desktop_hook.installed);
    let script = std::fs::read_to_string(env.config_dir.join("launch-antigravity.cmd")).unwrap();
    assert!(script.contains("set \"CLOUD_CODE_URL=http://127.0.0.1:24180\""));
    assert!(script.contains("\r\n"));
    assert!(!env.home.join(".profile").exists(), "no shell RC files on Windows");

    let vars = envhook::read_user_env(&env).unwrap();
    for k in ["CLOUD_CODE_URL", "GOOGLE_GEMINI_BASE_URL", "AICODE_ENDPOINT_URL"] {
        assert_eq!(vars[k], "http://127.0.0.1:24180", "{k}");
    }
    assert_eq!(vars["GEMINI_API_KEY"], "liftgate-local");

    assert_eq!(st.desktop_hook.routing, "gateway");
    assert!(st.desktop_hook.warning.is_empty());

    remove_sync_with(&cfg(), &env).unwrap();
    assert!(envhook::read_user_env(&env).unwrap().is_empty(), "everything Liftgate set is removed");
}

#[test]
fn registry_failure_does_not_block_model_sync() {
    let dir = tempfile::tempdir().unwrap();
    let mut env = sandbox(&dir, true);
    // A directory where the environment file should be: every read and write fails.
    let bad = dir.path().join("env-is-a-dir");
    std::fs::create_dir_all(&bad).unwrap();
    env.user_env = UserEnv::File(bad);
    let st = apply_sync_with(&cfg(), &env).expect("models still sync");
    assert!(st.in_sync, "{st:?}");
    assert!(!st.desktop_hook.installed);
    assert!(st.desktop_hook.warning.contains("routing variables"), "{}", st.desktop_hook.warning);
    let doc: Value = serde_json::from_slice(&std::fs::read(env.default_settings_path()).unwrap()).unwrap();
    assert_eq!(doc["customModelsConfig"]["customModels"].as_array().unwrap().len(), 1);
}

#[test]
fn routing_classification() {
    use std::collections::BTreeMap;
    let m = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
    let base = "http://127.0.0.1:24180";
    let all = |v: &str| m(&[("CLOUD_CODE_URL", v), ("GOOGLE_GEMINI_BASE_URL", v), ("AICODE_ENDPOINT_URL", v)]);
    assert_eq!(envhook::classify_routing(&m(&[]), base), "missing");
    assert_eq!(envhook::classify_routing(&all("http://127.0.0.1:24180/"), base), "gateway");
    assert_eq!(envhook::classify_routing(&all("http://localhost:9000"), base), "stale");
    assert_eq!(envhook::classify_routing(&m(&[("CLOUD_CODE_URL", "https://proxy.example")]), base), "custom");
    assert_eq!(envhook::classify_routing(&m(&[("CLOUD_CODE_URL", base)]), base), "stale", "partly set");
}

#[test]
fn user_env_keeps_values_the_user_set() {
    use std::collections::BTreeMap;
    let m = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
    let base = Some("http://127.0.0.1:24180");
    // The user's own endpoint and API key stay; an old port and MoonAGY's placeholder are updated.
    let cur = m(&[("CLOUD_CODE_URL", "https://my-proxy.example"), ("GOOGLE_GEMINI_BASE_URL", "http://localhost:9999/"), ("GEMINI_API_KEY", "moonagy-local")]);
    let ch = envhook::user_env_changes(&cur, base);
    assert!(!ch.iter().any(|(k, _)| k == "CLOUD_CODE_URL"));
    assert!(ch.contains(&("GOOGLE_GEMINI_BASE_URL".into(), Some("http://127.0.0.1:24180".into()))));
    assert!(ch.contains(&("AICODE_ENDPOINT_URL".into(), Some("http://127.0.0.1:24180".into()))));
    assert!(ch.contains(&("GEMINI_API_KEY".into(), Some("liftgate-local".into()))));
    // Already in place: nothing to write.
    let done =
        m(&[("CLOUD_CODE_URL", "http://127.0.0.1:24180"), ("GOOGLE_GEMINI_BASE_URL", "http://127.0.0.1:24180/"), ("AICODE_ENDPOINT_URL", "http://127.0.0.1:24180"), ("GEMINI_API_KEY", "real-key")]);
    assert!(envhook::user_env_changes(&done, base).is_empty());
    // Removing never touches a real key or a remote URL.
    let ch = envhook::user_env_changes(&m(&[("CLOUD_CODE_URL", "https://my-proxy.example"), ("GEMINI_API_KEY", "real-key"), ("AICODE_ENDPOINT_URL", "http://127.0.0.1:24180")]), None);
    assert_eq!(ch, vec![("AICODE_ENDPOINT_URL".to_string(), None)]);
}

#[test]
fn broken_cli_settings_are_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let env = sandbox(&dir, true);
    let settings = env.default_settings_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "{not json").unwrap();
    assert!(apply_sync_with(&cfg(), &env).is_err());
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{not json");
}

#[test]
fn concurrent_applies_do_not_lose_entries() {
    let dir = Arc::new(tempfile::tempdir().unwrap());
    let env = sandbox(&dir, true);
    let threads: Vec<_> = (0..6)
        .map(|_| {
            let env = env.clone();
            std::thread::spawn(move || apply_sync_with(&cfg(), &env).unwrap())
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let doc: Value = serde_json::from_slice(&std::fs::read(env.default_settings_path()).unwrap()).unwrap();
    assert_eq!(doc["customModelsConfig"]["customModels"].as_array().unwrap().len(), 1);
}

#[test]
fn sync_lock_excludes_second_holder_across_handles() {
    let dir = tempfile::tempdir().unwrap();
    let a = lock_sync_settings(dir.path()).unwrap();
    let f = std::fs::OpenOptions::new().read(true).write(true).open(dir.path().join(SYNC_LOCK_NAME)).unwrap();
    assert!(matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    drop(a);
    assert!(f.try_lock().is_ok());
}

#[test]
fn marker_block_roundtrip() {
    let block = format!("{}\nX\n{}\n", envhook::MARKER_BEGIN, envhook::MARKER_END);
    let text = format!("a\n\n{block}\nb\n");
    assert_eq!(envhook::strip_marker_block(&text), "a\n\nb\n");
    assert_eq!(envhook::strip_marker_block(&block), "");
    assert_eq!(envhook::strip_marker_block("plain"), "plain");
}

#[test]
fn interactive_hang_detector() {
    use mcp::detect_interactive_hang_risk as d;
    assert!(d("vim foo").is_some());
    assert!(d("git commit").is_some());
    assert!(d("git commit -m \"x\"").is_none());
    assert!(d("git rebase -i HEAD~2").is_some());
    assert!(d("ls -la").is_none());
    let out = mcp::pre_tool_use_decision(br#"{"toolCall":{"name":"run_command","args":{"CommandLine":"less x"}}}"#);
    assert!(out.contains("\"ask\""));
    assert_eq!(mcp::pre_tool_use_decision(b"garbage"), r#"{"decision":"allow"}"#);
}

#[tokio::test]
async fn mcp_protocol() {
    let client = reqwest::Client::new();
    let base = "http://127.0.0.1:9";
    assert!(mcp::handle_request(&client, base, &serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"})).await.is_none());
    let r = mcp::handle_request(&client, base, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await.unwrap();
    assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 3);
    let r = mcp::handle_request(&client, base, &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"nope"})).await.unwrap();
    assert_eq!(r["error"]["code"], -32601);
    let r = mcp::handle_request(&client, base, &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"liftgate_status"}})).await.unwrap();
    assert_eq!(r["result"]["isError"], true);
}

#[test]
fn service_templates_and_errors() {
    assert!(service::systemd_unit("/opt/my app/liftgate").contains("ExecStart=\"/opt/my app/liftgate\" serve"));
    assert!(service::launch_agent_plist("/a&b", "/l").contains("<string>/a&amp;b</string>"));
    let vbs = service::windows_startup_vbs(r#"C:\x "y"\liftgate.exe"#);
    assert!(vbs.contains(r#"exe = "C:\x ""y""\liftgate.exe""#), "{vbs}");
    assert!(vbs.contains(r#"sh.Run("""" & exe & """ serve", 0, True)"#));
    assert!(vbs.contains("If code = 0 Or code = 3 Then WScript.Quit"));
    assert!(!vbs.replace("\r\n", "").contains('\n'), "CRLF line endings");
    let dir = tempfile::tempdir().unwrap();
    let fail = |_: &str, args: &[&str]| if args.contains(&"enable") { Err(("exit status: 1".to_string(), b"Failed to connect to bus".to_vec())) } else { Ok(vec![]) };
    let err = service::install_systemd_user("/bin/liftgate", dir.path(), &fail).unwrap_err().to_string();
    assert!(err.contains("systemctl --user enable liftgate.service") && err.contains("Failed to connect to bus"));
    let ok = |_: &str, _: &[&str]| Ok(vec![]);
    assert!(service::install_systemd_user("/bin/liftgate", dir.path(), &ok).unwrap().contains("liftgate.service"));
    let launch_fail = |_: &str, args: &[&str]| if args[0] == "bootstrap" || args[0] == "load" { Err(("exit 5".to_string(), vec![])) } else { Ok(vec![]) };
    assert!(service::install_launch_agent("/bin/liftgate", dir.path(), &launch_fail).unwrap_err().to_string().contains("load fallback"));
}

#[test]
fn strips_legacy_moonagy_hook_block() {
    let text = "export A=1\n\n# >>> moonagy (Antigravity Desktop App integration) >>>\n[ -f \"/h/.config/moonagy/env.sh\" ] && . \"/h/.config/moonagy/env.sh\"\n# <<< moonagy <<<\n\nexport B=2\n";
    assert_eq!(super::envhook::strip_marker_block(text), "export A=1\n\nexport B=2\n");
}

#[test]
fn routing_follows_the_gateway_lifetime() {
    let dir = tempfile::tempdir().unwrap();
    let env = sandbox(&dir, true);
    // Not synced yet: starting the gateway routes nothing.
    assert!(!envhook::resume_desktop_routing(&cfg(), &env).unwrap());
    assert!(envhook::read_user_env(&env).unwrap().is_empty());

    apply_sync_with(&cfg(), &env).unwrap();
    envhook::suspend_desktop_routing(&env).unwrap();
    assert!(envhook::read_user_env(&env).unwrap().is_empty(), "stopped gateway: Antigravity uses its own backend");
    assert!(envhook::env_script_path(&env).exists(), "the launcher marks that routing is wanted");

    assert!(envhook::resume_desktop_routing(&cfg(), &env).unwrap());
    assert_eq!(envhook::read_user_env(&env).unwrap().len(), 4);

    // POSIX hooks check /healthz themselves; nothing to do there.
    let posix = sandbox(&dir, false);
    assert!(!envhook::resume_desktop_routing(&cfg(), &posix).unwrap());
}

/// Lays out ~/.gemini/config with our plugin, the old MoonAGY one and an
/// unrelated plugin, each with a plugin entry, sidecar entry and project.
fn fake_gemini_config(home: &std::path::Path) -> std::path::PathBuf {
    let root = home.join(".gemini/config");
    for name in ["liftgate", "moonagy", "other"] {
        std::fs::create_dir_all(root.join("plugins").join(name).join("sidecars")).unwrap();
        std::fs::write(root.join("plugins").join(name).join("plugin.json"), "{}").unwrap();
    }
    std::fs::create_dir_all(root.join("projects")).unwrap();
    for (id, sidecar) in [("p1", "liftgate/liftgate_studio"), ("p2", "moonagy/moonagy_studio"), ("p3", "other/board")] {
        std::fs::write(root.join("projects").join(format!("{id}.json")), serde_json::json!({"id": id, "sidecar": {"sidecarId": sidecar}}).to_string()).unwrap();
    }
    let cfg = serde_json::json!({
        "plugins": {"other": {"enabled": true}, "moonagy": {"enabled": true}, "liftgate": {"enabled": true}},
        "sidecars": {"liftgate/liftgate_studio": {"projectId": "p1"}, "moonagy/moonagy_studio": {"projectId": "p2"}, "other/board": {"projectId": "p3"}, "liftgate-fake/x": {"projectId": "p9"}},
        "userSettings": {"keep": 1}
    });
    std::fs::write(root.join("config.json"), serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    root
}

#[test]
fn plugin_removal_cleans_only_liftgate() {
    let dir = tempfile::tempdir().unwrap();
    let root = fake_gemini_config(dir.path());
    let r = plugin::request_removal(dir.path()).unwrap();
    assert_eq!(r, plugin::PluginRemoval { removed: vec!["liftgate".into(), "moonagy".into()], config_entries: 4, project_files: 2, pending: false });
    assert!(!root.join("plugins/liftgate").exists() && !root.join("plugins/moonagy").exists());
    assert!(root.join("plugins/other/plugin.json").is_file());
    let cfg: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("config.json")).unwrap()).unwrap();
    assert_eq!(cfg["plugins"], serde_json::json!({"other": {"enabled": true}}));
    assert_eq!(cfg["sidecars"].as_object().unwrap().keys().collect::<Vec<_>>(), ["other/board", "liftgate-fake/x"]);
    assert_eq!(cfg["userSettings"]["keep"], 1);
    assert!(!root.join("projects/p1.json").exists() && !root.join("projects/p2.json").exists());
    assert!(root.join("projects/p3.json").is_file());
    assert!(!plugin::removal_pending(dir.path()));
    assert!(std::fs::read_dir(&root).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".liftgate-plugin")), "no trash or marker left");

    // Nothing left: a second removal is a no-op.
    assert_eq!(plugin::request_removal(dir.path()).unwrap(), plugin::PluginRemoval::default());
}

#[test]
fn pending_plugin_removal_finishes_or_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let root = fake_gemini_config(dir.path());
    std::fs::write(root.join(".liftgate-plugin.remove-pending"), "x").unwrap();
    assert!(plugin::removal_pending(dir.path()));
    assert!(plugin::cancel_removal(dir.path()));
    assert_eq!(plugin::finish_pending_removal(dir.path()).unwrap(), None, "cancelled: nothing to finish");
    assert!(root.join("plugins/liftgate").is_dir());

    std::fs::write(root.join(".liftgate-plugin.remove-pending"), "x").unwrap();
    let r = plugin::finish_pending_removal(dir.path()).unwrap().expect("finished");
    assert_eq!(r.removed, ["liftgate", "moonagy"]);
    assert!(!plugin::removal_pending(dir.path()));
}

/// A running Antigravity keeps plugin files open: everything stays in place
/// and the removal is marked pending until the files are released.
#[cfg(windows)]
#[test]
fn held_plugin_folder_leaves_removal_pending() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = fake_gemini_config(dir.path());
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(root.join("plugins/moonagy/plugin.json")).unwrap();
    let r = plugin::request_removal(dir.path()).unwrap();
    assert!(r.pending, "{r:?}");
    assert!(root.join("plugins/liftgate/plugin.json").is_file(), "the folder moved first is put back");
    assert!(plugin::removal_pending(dir.path()));
    let cfg: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("config.json")).unwrap()).unwrap();
    assert!(cfg["plugins"].get("liftgate").is_some(), "config untouched while pending");
    assert_eq!(plugin::finish_pending_removal(dir.path()).unwrap(), None);
    drop(held);
    assert!(plugin::finish_pending_removal(dir.path()).unwrap().is_some());
    assert!(!root.join("plugins/liftgate").exists() && !plugin::removal_pending(dir.path()));
}
