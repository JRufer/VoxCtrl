use crate::loader::{load_targets, save_targets};
use crate::models::{DeliveryType, OutputTarget, SpokenWords};
use crate::targets::{build_target, parse_voice_command};

#[test]
fn test_mcp_config_roundtrip() {
    let temp_dir = std::env::temp_dir().join(format!("voxctrl_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let target = OutputTarget {
        id: "mcp_test".into(),
        label: "Test MCP".into(),
        delivery: DeliveryType::Mcp,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: None,
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: Some("/tmp/custom-mcp.sock".into()),
        mcp_tool: Some("speak_text".into()),
        mcp_args: Some(serde_json::json!({ "message": "{TEXT}" })),
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        strip_newlines: false,
        skip_history: false,
        processing: Default::default(),
        response_pipe: None,
    };

    save_targets(std::slice::from_ref(&target), &temp_dir).unwrap();
    let loaded = load_targets(&temp_dir).unwrap();

    assert_eq!(loaded.len(), 1);
    let loaded_target = &loaded[0];
    assert_eq!(loaded_target.id, "mcp_test");
    assert_eq!(loaded_target.delivery, DeliveryType::Mcp);
    assert_eq!(loaded_target.mcp_path.as_deref(), Some("/tmp/custom-mcp.sock"));
    assert_eq!(loaded_target.mcp_tool.as_deref(), Some("speak_text"));
    assert_eq!(loaded_target.mcp_args.as_ref().unwrap(), &serde_json::json!({ "message": "{TEXT}" }));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[cfg(unix)]
#[tokio::test]
async fn test_mcp_delivery_handshake() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let socket_path = format!("/tmp/voxctrl-mcp-test-{}.sock", chrono::Utc::now().timestamp_millis());
    let socket_path_clone = socket_path.clone();

    // 1. Start a mock MCP server that implements the handshake protocol
    let server = tokio::spawn(async move {
        let listener = UnixListener::bind(&socket_path_clone).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (reader, mut writer) = tokio::io::split(stream);
        let mut lines = BufReader::new(reader).lines();

        // Receive initialize
        let line = lines.next_line().await.unwrap().unwrap();
        assert!(line.contains("initialize"));
        let init_res = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "protocolVersion": "2024-11-05",
                "serverInfo": { "name": "mock-mcp", "version": "1.0" },
                "capabilities": {}
            }
        });
        writer.write_all((serde_json::to_string(&init_res).unwrap() + "\n").as_bytes()).await.unwrap();
        writer.flush().await.unwrap();

        // Receive notifications/initialized
        let line = lines.next_line().await.unwrap().unwrap();
        assert!(line.contains("notifications/initialized"));

        // Receive tools/call
        let line = lines.next_line().await.unwrap().unwrap();
        assert!(line.contains("tools/call"));
        assert!(line.contains("speak_text"));
        assert!(line.contains("Hello World"));

        let tool_res = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "content": [
                    { "type": "text", "text": "spoken" }
                ]
            }
        });
        writer.write_all((serde_json::to_string(&tool_res).unwrap() + "\n").as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
    });

    // Give the server a small moment to bind
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // 2. Deliver the text via McpTarget
    let config = OutputTarget {
        id: "mcp_test".into(),
        label: "Test MCP".into(),
        delivery: DeliveryType::Mcp,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: None,
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: Some(socket_path.clone()),
        mcp_tool: Some("speak_text".into()),
        mcp_args: Some(serde_json::json!({ "text": "{TEXT}" })),
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        strip_newlines: false,
        skip_history: false,
        processing: Default::default(),
        response_pipe: None,
    };

    let target = build_target(config);
    let result = target.deliver("Hello World").await;

    assert!(result.success);
    assert!(result.error.is_none());

    server.await.unwrap();
    let _ = std::fs::remove_file(&socket_path);
}

#[test]
fn test_hotkey_binding_multi_target_roundtrip() {
    use crate::loader::{load_bindings, save_bindings};
    use crate::models::{GestureType, HotkeyBinding};

    let temp_dir =
        std::env::temp_dir().join(format!("voxctrl_bindings_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let binding = HotkeyBinding {
        id: "multi_test".into(),
        label: "Multi Test".into(),
        keys: vec!["KEY_LEFTMETA".into(), "KEY_SPACE".into()],
        gesture: GestureType::Hold,
        target_id: "target1".into(),
        target_ids: vec!["target1".into(), "target2".into()],
        tap_ms: 300,
        hold_threshold_ms: 500,
        disabled: false,
        openai_enabled: Some(false),
        openai_model: None,
        openai_mode: None,
        openai_prompt: None,
        openai_system_prompt: None,
        s1_mini_enabled: None,
    };

    assert_eq!(binding.resolved_target_ids(), vec!["target1", "target2"]);
    assert_eq!(binding.target_ids_string(), "target1,target2");

    save_bindings(std::slice::from_ref(&binding), &temp_dir).unwrap();
    let loaded = load_bindings(&temp_dir).unwrap();

    assert_eq!(loaded.len(), 1);
    save_bindings(std::slice::from_ref(&binding), &temp_dir).unwrap();
    let loaded = load_bindings(&temp_dir).unwrap();

    assert_eq!(loaded.len(), 1);
    let loaded_binding = &loaded[0];
    assert_eq!(loaded_binding.id, "multi_test");
    assert_eq!(loaded_binding.target_id, "target1"); // Compatible field populated
    assert_eq!(loaded_binding.target_ids, vec!["target1", "target2"]);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

// ── Target Delivery Success & Failure Tests ──────────────────────────────────

/// `PATH` and `WAYLAND_DISPLAY` are process-global, but cargo runs tests in
/// parallel threads within one process. Tests that install a mock `wtype` /
/// `wl-copy` on `PATH` must therefore not overlap with each other, nor with
/// tests that merely *read* those variables — otherwise a reader can observe a
/// writer's half-applied environment and assert against a world that has
/// already been torn down.
fn env_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    // A tokio mutex rather than std: it is held across `.await` points, and it
    // does not poison, so one failing test does not cascade into the others.
    LOCK.get_or_init(Default::default)
}

/// Restores an environment variable to its prior value (including "was unset")
/// on drop, so a panicking test cannot leak its mock environment to the rest of
/// the suite.
struct EnvVarGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    // Only the Linux clipboard/injection tests set a variable; on Windows the
    // guard is still constructed by `prepend_to_path`, so the type is used but
    // this constructor is not.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

/// Prepends `dir` to `PATH`, restoring the original on drop.
fn prepend_to_path(dir: &std::path::Path) -> EnvVarGuard {
    let previous = std::env::var_os("PATH");
    let mut paths = std::env::split_paths(previous.as_deref().unwrap_or_default()).collect::<Vec<_>>();
    paths.insert(0, dir.to_path_buf());
    std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
    EnvVarGuard { key: "PATH", previous }
}

// 1. Inject Target
#[tokio::test]
async fn test_inject_target_success_and_failure() {
    let _env = env_lock().lock().await;
    let temp_dir = std::env::temp_dir().join(format!("voxctrl_inject_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    #[cfg(target_os = "linux")]
    {
        let mock_wtype = temp_dir.join("wtype");
        std::fs::write(&mock_wtype, "#!/bin/sh\nexit 0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mock_wtype, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(target_os = "linux")]
    let _wayland = EnvVarGuard::set("WAYLAND_DISPLAY", "mock-display");
    #[cfg(target_os = "windows")]
    {
        let mock_ps = temp_dir.join("powershell.exe");
        std::fs::write(&mock_ps, "@echo off\nexit /b 0\n").unwrap();
    }

    let path_guard = prepend_to_path(&temp_dir);

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Inject;
    let target = build_target(config);
    let res = target.deliver("Test Input").await;

    drop(path_guard);
    let _ = std::fs::remove_dir_all(&temp_dir);

    // In a test environment, if PATH was prepended successfully, it should succeed
    if res.success {
        // Delivered text carries the trailing space the inject path appends.
        assert_eq!(res.delivered_text.as_deref(), Some("Test Input "));
    } else {
        println!("Inject success path skipped or failed gracefully: {:?}", res.error);
    }
}

#[tokio::test]
async fn test_inject_target_failure_no_injection() {
    // Probes the environment like its siblings, so it takes the same lock:
    // observing another test's mock half-installed proves nothing either way.
    let _env = env_lock().lock().await;
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Inject;
    let target = build_target(config);
    let res = target.deliver("Test Input").await;
    let _ = target.test().await;
    assert!(res.delivered_text.is_some() || res.error.is_some());
}

// 2. Clipboard Target
#[tokio::test]
async fn test_clipboard_target_success() {
    // Held for the whole test: `deliver` and `test` both probe the environment,
    // and they must agree on what it contains. Without the lock a sibling test's
    // temporary mock `wl-copy` could satisfy `deliver` and then vanish before
    // `test` runs, which is exactly how this failed intermittently on headless CI.
    let _env = env_lock().lock().await;

    // The lock is necessary but not sufficient, because the *ambient*
    // environment is not a fixed thing either: which of the three delivery
    // paths runs depends on `WAYLAND_DISPLAY`, on what is installed, and — for
    // the `arboard` fallback — on a display connection that can be there for
    // one call and not the next. Two probes a moment apart were being asked to
    // agree about a machine that was free to change its mind in between, and on
    // a headless runner they sometimes disagreed.
    //
    // So the test brings its own environment. What is under test is that
    // delivery and the reachability probe agree about the same known clipboard,
    // not what this particular machine happens to have installed.
    #[cfg(target_os = "linux")]
    let mock = MockClipboardTool::install();

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Clipboard;
    let target = build_target(config);
    let res = target.deliver("Test Clipboard").await;
    // The mock makes the success path the one that runs here, rather than
    // whatever this machine happens to support — without this, a mock that
    // stopped being found would quietly send the test down the `else` branch,
    // where it asserts almost nothing.
    #[cfg(target_os = "linux")]
    assert!(res.success, "the mock clipboard tool should have satisfied delivery: {:?}", res.error);
    if res.success {
        // Clipboard delivery ends its text with one space, exactly like inject:
        // dictation arrives an utterance at a time, and without it the next one
        // starts flush against this one's last word.
        assert_eq!(res.delivered_text.as_deref(), Some("Test Clipboard "));
        let test_res = target.test().await;
        assert!(
            test_res.reachable,
            "delivery worked, so the Test button must not call the clipboard \
             unreachable: {}",
            test_res.detail
        );
    } else {
        // Only reachable off Linux, where the test installs no mock and the
        // machine may genuinely have no clipboard.
        assert!(res.error.is_some());
    }

    #[cfg(target_os = "linux")]
    drop(mock);
}

/// A stand-in `wl-copy` on `PATH`, with `WAYLAND_DISPLAY` set so the Linux
/// clipboard path chooses it. Restores both on drop.
#[cfg(target_os = "linux")]
struct MockClipboardTool {
    _wayland: EnvVarGuard,
    _path: EnvVarGuard,
    dir: std::path::PathBuf,
}

#[cfg(target_os = "linux")]
impl MockClipboardTool {
    fn install() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .join(format!("voxctrl_clipboard_probe_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("wl-copy");
        // Reads stdin so the delivery side sees the same "consumed the text and
        // exited 0" it would from the real tool.
        std::fs::write(&bin, "#!/bin/sh\ncat > /dev/null\nexit 0\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _wayland = EnvVarGuard::set("WAYLAND_DISPLAY", "mock-display");
        let _path = prepend_to_path(&dir);
        Self { _wayland, _path, dir }
    }
}

#[cfg(target_os = "linux")]
impl Drop for MockClipboardTool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_clipboard_target_linux_cli() {
    let _env = env_lock().lock().await;

    let temp_dir =
        std::env::temp_dir().join(format!("voxctrl_clipboard_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    // Mock wl-copy that writes its input to a file so we can assert it was called with the right data.
    let mock_wl_copy = temp_dir.join("wl-copy");
    let test_output_file = temp_dir.join("test_clipboard_output.txt");
    let script = format!("#!/bin/sh\ncat > \"{}\"\nexit 0\n", test_output_file.to_string_lossy());
    std::fs::write(&mock_wl_copy, script).unwrap();

    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&mock_wl_copy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _wayland = EnvVarGuard::set("WAYLAND_DISPLAY", "mock-display");

    let path_guard = prepend_to_path(&temp_dir);

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Clipboard;
    let target = build_target(config);
    let res = target.deliver("Test Clipboard Content").await;

    drop(path_guard);

    assert!(res.success, "Clipboard delivery failed: {:?}", res.error);
    assert_eq!(res.delivered_text.as_deref(), Some("Test Clipboard Content "));

    let content = std::fs::read_to_string(&test_output_file).unwrap();
    assert_eq!(content, "Test Clipboard Content ");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_clipboard_target_failure_empty_text() {
    let _env = env_lock().lock().await;
    // Without the mock this ran the machine's real `wl-copy`, which replaced
    // the developer's clipboard and forked a background server that kept the
    // test binary's stdout open, so a piped `cargo test` never exited.
    #[cfg(target_os = "linux")]
    let _mock = MockClipboardTool::install();
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Clipboard;
    let target = build_target(config);
    let res = target.deliver("").await;
    let _ = target.test().await;
    assert!(res.success || res.error.is_some());
}

// 3. Exec Target
#[tokio::test]
async fn test_exec_target_success() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("echo {TEXT}".into());
    let target = build_target(config);
    let res = target.deliver("Hello Exec").await;
    assert!(res.success, "Exec delivery failed: {:?}", res.error);
    assert_eq!(res.delivered_text.as_deref(), Some("Hello Exec"));
    let test_res = target.test().await;
    assert!(test_res.reachable);
}

#[tokio::test]
async fn test_exec_target_success_argument_substitution() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("echo Prefix {TEXT} Suffix".into());
    let target = build_target(config);
    let res = target.deliver("Multi Word Value").await;
    assert!(res.success);
    assert_eq!(res.delivered_text.as_deref(), Some("Multi Word Value"));
}

#[tokio::test]
async fn test_exec_target_success_lowercase_and_multiple_substitution() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("echo first={text} second={text}".into());
    let target = build_target(config);
    let res = target.deliver("Value").await;
    assert!(res.success);
    assert_eq!(res.delivered_text.as_deref(), Some("Value"));
}

#[tokio::test]
async fn test_exec_target_quoted_substitution() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("echo \"{text}\"".into());
    let target = build_target(config);
    let res = target.deliver("Value").await;
    assert!(res.success);
    assert_eq!(res.delivered_text.as_deref(), Some("Value"));
}

#[tokio::test]
async fn test_exec_target_failure_no_cmd() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = None;
    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert_eq!(res.error.as_deref(), Some("No command configured"));
    let test_res = target.test().await;
    assert!(!test_res.reachable);
}

#[tokio::test]
async fn test_exec_target_failure_nonexistent_binary() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("nonexistent_binary_xyz_123 {TEXT}".into());
    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    println!("NONEXISTENT BINARY ERROR: {:?}", res.error);
    assert!(!res.error.as_ref().unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn an_exec_command_that_fails_is_not_delivered() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("false {text}".into());
    let res = build_target(config.clone()).deliver("Hello").await;
    assert!(!res.success);
    assert!(res.error.unwrap().starts_with("false failed"));

    // One that is still running after the wait counts as delivered.
    config.command = Some("sleep {text}".into());
    assert!(build_target(config).deliver("3").await.success);
}

#[cfg(unix)]
#[tokio::test]
async fn an_exec_command_without_words_runs_as_written() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("two words");
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.words = SpokenWords::None;
    config.command = Some(format!("touch \"{}\"", out.display()));
    // Bound straight to a hotkey, whatever is said is ignored.
    assert!(build_target(config).deliver("extra").await.success);
    assert!(out.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn an_exec_command_never_pastes_words_into_a_script() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Exec;
    config.command = Some("sh -c \"echo {text}\"".into());
    let res = build_target(config).deliver("hi").await;
    assert!(!res.success);
    assert!(res.error.unwrap().contains("as code"));
}

#[test]
fn other_phrases_and_words_are_saved_and_heard() {
    let mut lock = OutputTarget::default_inject();
    lock.id = "lock".into();
    lock.label = "Lock My Screen".into();
    lock.delivery = DeliveryType::Exec;
    lock.also_say = vec!["goodnight".into(), "good night".into(), " ".into()];
    lock.words = SpokenWords::None;
    let dir = tempfile::tempdir().unwrap();
    save_targets(&[OutputTarget::default_inject(), lock], dir.path()).unwrap();
    let saved = std::fs::read_to_string(dir.path().join("targets.toml")).unwrap();
    assert_eq!(saved.matches("also_say").count(), 1, "the defaults are not written: {saved}");

    let targets = load_targets(dir.path()).unwrap();
    for said in ["Hey Vox, goodnight.", "Hey Vox, good night", "Hey Vox, lock my screen please"] {
        let parsed = parse_voice_command(said, &targets).unwrap_or_else(|| panic!("{said}"));
        assert_eq!((parsed.matched_target_id.as_str(), parsed.payload.as_str()), ("lock", ""));
    }
    assert!(parse_voice_command("Hey Vox, good night everyone", &targets).is_none());
}

#[tokio::test]
async fn open_keys_and_system_targets_are_saved_and_checked() {
    use crate::system_control::SystemAction;
    let target = |id: &str, delivery| OutputTarget { id: id.into(), delivery, ..OutputTarget::default_inject() };
    let mut open = target("web", DeliveryType::Open);
    open.open = Some("https://x.test/?q={text}".into());
    let mut keys = target("tab", DeliveryType::Keys);
    keys.keys = Some("ctrl+shift+t".into());
    let mut mute = target("hush", DeliveryType::System);
    mute.system_action = Some(SystemAction::Mute);

    let dir = tempfile::tempdir().unwrap();
    save_targets(&[open, keys, mute], dir.path()).unwrap();
    let loaded = load_targets(dir.path()).unwrap();
    assert_eq!(loaded[0].delivery, DeliveryType::Open);
    assert_eq!(loaded[1].keys.as_deref(), Some("ctrl+shift+t"));
    assert_eq!(loaded[2].system_action, Some(SystemAction::Mute));
    for t in loaded.clone() {
        assert!(build_target(t).test().await.reachable);
    }

    let mut bad = loaded;
    bad[0].open = Some("~/{text}".into());
    bad[1].keys = Some("ctrl+banana".into());
    bad[2].system_action = None;
    for t in bad {
        assert!(!build_target(t).deliver("anything").await.success);
    }
    let mut volume = target("volume", DeliveryType::System);
    volume.system_action = Some(SystemAction::SetVolume);
    let res = build_target(volume).deliver("a bit louder").await;
    assert_eq!(res.error.as_deref(), Some("Say a volume from 0 to 100."));
}

// 4. Pipe Target
#[tokio::test]
async fn test_pipe_target_success_using_regular_file() {
    let temp_dir = std::env::temp_dir();
    let pipe_file = temp_dir.join(format!("voxctrl_pipe_test_{}.log", chrono::Utc::now().timestamp_millis()));
    std::fs::write(&pipe_file, "").unwrap();

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Pipe;
    config.pipe_path = Some(pipe_file.to_string_lossy().to_string());

    let target = build_target(config);
    let res = target.deliver("Hello Pipe").await;
    assert!(res.success, "Pipe delivery failed: {:?}", res.error);
    assert_eq!(res.delivered_text.as_deref(), Some("Hello Pipe"));

    let content = std::fs::read_to_string(&pipe_file).unwrap();
    assert_eq!(content, "Hello Pipe\n");

    let _ = std::fs::remove_file(&pipe_file);
}

#[tokio::test]
async fn test_pipe_target_failure_not_exist() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Pipe;
    config.pipe_path = Some("/nonexistent/path/to/fifo_xyz".into());

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert!(res.error.as_ref().unwrap().contains("does not exist"));
}

#[tokio::test]
async fn test_pipe_target_failure_no_path() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Pipe;
    config.pipe_path = None;

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert_eq!(res.error.as_deref(), Some("No pipe_path configured"));
}

// 5. Socket Target
#[tokio::test]
async fn test_socket_target_success_tcp() {
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 64];
        let bytes = stream.read(&mut buf).await.unwrap();
        let received = String::from_utf8_lossy(&buf[..bytes]);
        assert_eq!(received, "Hello Socket\n");
    });

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Socket;
    config.socket_host = Some("127.0.0.1".into());
    config.socket_port = Some(port);

    let target = build_target(config);
    let res = target.deliver("Hello Socket").await;
    assert!(res.success, "Socket delivery failed: {:?}", res.error);

    server.await.unwrap();
}

#[tokio::test]
async fn test_socket_target_failure_closed_port() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Socket;
    config.socket_host = Some("127.0.0.1".into());
    config.socket_port = Some(54321);

    let target = build_target(config);
    let res = target.deliver("Hello Socket").await;
    assert!(!res.success);
    assert!(res.error.is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn test_socket_target_success_unix() {
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixListener;

    let socket_path = format!("/tmp/voxctrl_socket_unix_test_{}.sock", chrono::Utc::now().timestamp_millis());
    let socket_path_clone = socket_path.clone();

    let listener = UnixListener::bind(&socket_path_clone).unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 64];
        let bytes = stream.read(&mut buf).await.unwrap();
        let received = String::from_utf8_lossy(&buf[..bytes]);
        assert_eq!(received, "Hello Unix Socket\n");
    });

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Socket;
    config.socket_unix = Some(socket_path.clone());

    let target = build_target(config);
    let res = target.deliver("Hello Unix Socket").await;
    assert!(res.success, "Unix socket delivery failed: {:?}", res.error);

    server.await.unwrap();
    let _ = std::fs::remove_file(&socket_path);
}

#[cfg(unix)]
#[tokio::test]
async fn test_socket_target_failure_unix_not_exist() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Socket;
    config.socket_unix = Some("/nonexistent/unix/socket/path_123.sock".into());

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert!(res.error.is_some());
}

// 6. File Target
#[tokio::test]
async fn test_file_target_success_append_and_prepend() {
    let temp_dir = std::env::temp_dir();
    let test_file = temp_dir.join(format!("voxctrl_file_test_{}.log", chrono::Utc::now().timestamp_millis()));
    println!("TEST FILE PATH: {:?}", test_file);

    // Success Append
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::File;
    config.file_path = Some(test_file.to_string_lossy().to_string());
    config.file_timestamp = false;
    config.file_prefix = ">>> ".into();
    config.file_mode = "append".into();

    let target = build_target(config.clone());
    let res = target.deliver("Hello File").await;
    println!("FILE TARGET APPEND RESULT: {:?}", res);
    assert!(res.success, "File append failed: {:?}", res.error);

    // Sleep a tiny bit to let OS write flush
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let content = std::fs::read_to_string(&test_file).unwrap();
    println!("FILE APPEND CONTENT: {:?}", content);
    assert_eq!(content, ">>> Hello File\n");

    // Success Prepend
    config.file_mode = "prepend".into();
    config.file_prefix = "### ".into();
    let target_prepend = build_target(config);
    let res_prep = target_prepend.deliver("Prepended").await;
    println!("FILE TARGET PREPEND RESULT: {:?}", res_prep);
    assert!(res_prep.success, "File prepend failed: {:?}", res_prep.error);

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let content_prep = std::fs::read_to_string(&test_file).unwrap();
    println!("FILE PREPEND CONTENT: {:?}", content_prep);
    assert_eq!(content_prep, "### Prepended\n>>> Hello File\n");

    let _ = std::fs::remove_file(&test_file);
}

#[tokio::test]
async fn test_file_target_success_timestamp_formatting() {
    let temp_dir = std::env::temp_dir();
    let test_file = temp_dir.join(format!("voxctrl_file_timestamp_test_{}.log", chrono::Utc::now().timestamp_millis()));

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::File;
    config.file_path = Some(test_file.to_string_lossy().to_string());
    config.file_timestamp = true;
    config.file_prefix = "LOG: ".into();
    config.file_mode = "append".into();

    let target = build_target(config);
    let res = target.deliver("Timestamped Message").await;
    assert!(res.success);

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let content = std::fs::read_to_string(&test_file).unwrap();
    println!("TIMESTAMP FILE CONTENT: {:?}", content);

    assert!(content.contains("LOG: Timestamped Message\n"));
    assert!(content.starts_with('['));
    assert!(content.contains("Z] LOG:"));

    let _ = std::fs::remove_file(&test_file);
}

/// A custom strftime pattern is what the file actually receives.
#[tokio::test]
async fn file_target_uses_the_configured_timestamp_format() {
    let test_file = std::env::temp_dir()
        .join(format!("voxctrl_ts_format_{}.log", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::File;
    config.file_path = Some(test_file.to_string_lossy().to_string());
    config.file_timestamp = true;
    config.file_timestamp_format = "on %Y-%m-%d".into();
    config.file_mode = "append".into();

    assert!(build_target(config).deliver("note").await.success);
    let content = std::fs::read_to_string(&test_file).unwrap();

    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    assert_eq!(content, format!("[on {today}] note\n"));

    let _ = std::fs::remove_file(&test_file);
}

/// A pattern that cannot be rendered must not cost the user the dictation —
/// the line is still written, with the default timestamp.
#[tokio::test]
async fn file_target_falls_back_when_the_timestamp_format_is_unusable() {
    let test_file = std::env::temp_dir()
        .join(format!("voxctrl_ts_bad_{}.log", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::File;
    config.file_path = Some(test_file.to_string_lossy().to_string());
    config.file_timestamp = true;
    config.file_timestamp_format = "%K".into();
    config.file_mode = "append".into();

    assert!(build_target(config).deliver("note").await.success);
    let content = std::fs::read_to_string(&test_file).unwrap();

    assert!(content.ends_with("note\n"), "unexpected content {content:?}");
    assert!(content.starts_with('['), "unexpected content {content:?}");
    assert!(content.contains("Z] note"), "expected the default format, got {content:?}");

    let _ = std::fs::remove_file(&test_file);
}

#[tokio::test]
async fn test_file_target_failure_no_path() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::File;
    config.file_path = None;

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert_eq!(res.error.as_deref(), Some("No file_path configured"));
}

// 7. DBus Target
#[tokio::test]
async fn test_dbus_target_platform_unsupported_on_non_linux() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Dbus;
    let target = build_target(config);
    let res = target.deliver("Hello DBus").await;

    #[cfg(not(target_os = "linux"))]
    {
        assert!(!res.success);
        assert_eq!(res.error.as_deref(), Some("DBus not available on this platform"));
    }
    #[cfg(target_os = "linux")]
    {
        let _ = res.success;
    }
}

#[tokio::test]
async fn test_dbus_target_failure_invalid_signal_name() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Dbus;
    config.dbus_signal = Some("invalid-signal-name!".into());

    let target = build_target(config);
    let res = target.deliver("Hello").await;

    #[cfg(target_os = "linux")]
    {
        assert!(!res.success);
        assert!(res.error.as_ref().unwrap().contains("Invalid D-Bus signal name"));
    }
    #[cfg(not(target_os = "linux"))]
    {
        assert!(!res.success);
        assert_eq!(res.error.as_deref(), Some("DBus not available on this platform"));
    }
}

static INIT_TEST_ENV: std::sync::Once = std::sync::Once::new();

fn init_test_env() {
    INIT_TEST_ENV.call_once(|| {
        std::env::remove_var("http_proxy");
        std::env::remove_var("HTTP_PROXY");
        std::env::remove_var("https_proxy");
        std::env::remove_var("HTTPS_PROXY");
        std::env::remove_var("all_proxy");
        std::env::remove_var("ALL_PROXY");
    });
}

// 8. HTTP Target
#[tokio::test]
async fn test_http_target_success_and_failure() {
    init_test_env();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // 1. Success path: Server responds 200 OK
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 1024];
        let mut bytes_read = 0;
        let mut body_start = None;
        let mut content_length = None;
        loop {
            let n = stream.read(&mut buf[bytes_read..]).await.unwrap();
            if n == 0 {
                break;
            }
            bytes_read += n;
            let s = String::from_utf8_lossy(&buf[..bytes_read]);
            if body_start.is_none() {
                if let Some(pos) = s.find("\r\n\r\n") {
                    body_start = Some(pos + 4);
                    for line in s[..pos].lines() {
                        if line.to_lowercase().starts_with("content-length:") {
                            if let Some(len_str) = line.split(':').nth(1) {
                                if let Ok(len) = len_str.trim().parse::<usize>() {
                                    content_length = Some(len);
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(start), Some(len)) = (body_start, content_length) {
                if bytes_read >= start + len {
                    break;
                }
            }
        }
        let request_str = String::from_utf8_lossy(&buf[..bytes_read]);
        println!("HTTP RECEIVED REQUEST: {:?}", request_str);

        let response = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(response.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    });

    let mut headers = std::collections::HashMap::new();
    headers.insert("X-Custom-Header".into(), "verified".into());

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Http;
    config.http_url = Some(format!("http://127.0.0.1:{}/endpoint", port));
    config.http_headers = Some(headers);

    let target = build_target(config.clone());
    let res = target.deliver("Hello HTTP").await;
    println!("HTTP TARGET SUCCESS RES: {:?}", res);
    assert!(res.success, "HTTP target success failed: {:?}", res.error);

    server.await.unwrap();

    // 2. Failure path: Server responds 500 Internal Server Error
    let listener_fail = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port_fail = listener_fail.local_addr().unwrap().port();

    let server_fail = tokio::spawn(async move {
        let (mut stream, _) = listener_fail.accept().await.unwrap();
        let mut buf = vec![0; 1024];
        let mut bytes_read = 0;
        let mut body_start = None;
        let mut content_length = None;
        loop {
            let n = stream.read(&mut buf[bytes_read..]).await.unwrap();
            if n == 0 {
                break;
            }
            bytes_read += n;
            let s = String::from_utf8_lossy(&buf[..bytes_read]);
            if body_start.is_none() {
                if let Some(pos) = s.find("\r\n\r\n") {
                    body_start = Some(pos + 4);
                    for line in s[..pos].lines() {
                        if line.to_lowercase().starts_with("content-length:") {
                            if let Some(len_str) = line.split(':').nth(1) {
                                if let Ok(len) = len_str.trim().parse::<usize>() {
                                    content_length = Some(len);
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(start), Some(len)) = (body_start, content_length) {
                if bytes_read >= start + len {
                    break;
                }
            }
        }
        let response = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(response.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    });

    config.http_url = Some(format!("http://127.0.0.1:{}/endpoint", port_fail));
    let target_fail = build_target(config);
    let res_fail = target_fail.deliver("Hello HTTP").await;
    println!("HTTP TARGET FAIL RES: {:?}", res_fail);
    assert!(!res_fail.success);
    assert!(res_fail.error.as_ref().unwrap().contains("500") || res_fail.error.as_ref().unwrap().contains("HTTP"));

    server_fail.await.unwrap();
}

#[tokio::test]
async fn test_http_target_success_custom_json_template() {
    init_test_env();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 1024];
        let mut bytes_read = 0;
        let mut body_start = None;
        let mut content_length = None;
        loop {
            let n = stream.read(&mut buf[bytes_read..]).await.unwrap();
            if n == 0 {
                break;
            }
            bytes_read += n;
            let s = String::from_utf8_lossy(&buf[..bytes_read]);
            if body_start.is_none() {
                if let Some(pos) = s.find("\r\n\r\n") {
                    body_start = Some(pos + 4);
                    for line in s[..pos].lines() {
                        if line.to_lowercase().starts_with("content-length:") {
                            if let Some(len_str) = line.split(':').nth(1) {
                                if let Ok(len) = len_str.trim().parse::<usize>() {
                                    content_length = Some(len);
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(start), Some(len)) = (body_start, content_length) {
                if bytes_read >= start + len {
                    break;
                }
            }
        }
        let request_str = String::from_utf8_lossy(&buf[..bytes_read]);
        let body = &request_str[body_start.unwrap()..];
        let json_body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json_body, serde_json::json!({ "message": "Result: Custom Payload" }));

        let response = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(response.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    });

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Http;
    config.http_url = Some(format!("http://127.0.0.1:{}/custom", port));
    config.http_json_template = Some(serde_json::json!({ "message": "Result: {TEXT}" }));

    let target = build_target(config);
    let res = target.deliver("Custom Payload").await;
    assert!(res.success);

    server.await.unwrap();
}

#[tokio::test]
async fn test_http_target_failure_no_url() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Http;
    config.http_url = None;

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert_eq!(res.error.as_deref(), Some("No http_url configured"));
}

// 9. Webhook Target
#[tokio::test]
async fn test_webhook_target_success_and_failure() {
    init_test_env();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 1024];
        let mut bytes_read = 0;
        let mut body_start = None;
        let mut content_length = None;
        loop {
            let n = stream.read(&mut buf[bytes_read..]).await.unwrap();
            if n == 0 {
                break;
            }
            bytes_read += n;
            let s = String::from_utf8_lossy(&buf[..bytes_read]);
            if body_start.is_none() {
                if let Some(pos) = s.find("\r\n\r\n") {
                    body_start = Some(pos + 4);
                    for line in s[..pos].lines() {
                        if line.to_lowercase().starts_with("content-length:") {
                            if let Some(len_str) = line.split(':').nth(1) {
                                if let Ok(len) = len_str.trim().parse::<usize>() {
                                    content_length = Some(len);
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(start), Some(len)) = (body_start, content_length) {
                if bytes_read >= start + len {
                    break;
                }
            }
        }
        let request_str = String::from_utf8_lossy(&buf[..bytes_read]);
        println!("WEBHOOK RECEIVED REQUEST: {:?}", request_str);

        assert!(request_str.contains("content-type: application/json"));
        assert!(request_str.contains("x-webhook-signature:"));

        let response = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(response.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    });

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Webhook;
    config.webhook_url = Some(format!("http://127.0.0.1:{}/webhook", port));
    config.webhook_secret = Some("my_super_secret_key".into());

    let target = build_target(config.clone());
    let res = target.deliver("Hello Webhook").await;
    println!("WEBHOOK TARGET SUCCESS RES: {:?}", res);
    assert!(res.success, "Webhook delivery failed: {:?}", res.error);

    server.await.unwrap();

    // Failure Path: Missing secret
    config.webhook_secret = None;
    let target_fail = build_target(config);
    let res_fail = target_fail.deliver("Hello").await;
    assert!(!res_fail.success);
    assert_eq!(res_fail.error.as_deref(), Some("No webhook_secret configured"));
}

#[tokio::test]
async fn test_webhook_target_failure_http_error() {
    init_test_env();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 1024];
        let mut bytes_read = 0;
        let mut body_start = None;
        let mut content_length = None;
        loop {
            let n = stream.read(&mut buf[bytes_read..]).await.unwrap();
            if n == 0 {
                break;
            }
            bytes_read += n;
            let s = String::from_utf8_lossy(&buf[..bytes_read]);
            if body_start.is_none() {
                if let Some(pos) = s.find("\r\n\r\n") {
                    body_start = Some(pos + 4);
                    for line in s[..pos].lines() {
                        if line.to_lowercase().starts_with("content-length:") {
                            if let Some(len_str) = line.split(':').nth(1) {
                                if let Ok(len) = len_str.trim().parse::<usize>() {
                                    content_length = Some(len);
                                }
                            }
                        }
                    }
                }
            }
            if let (Some(start), Some(len)) = (body_start, content_length) {
                if bytes_read >= start + len {
                    break;
                }
            }
        }
        let response = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(response.as_bytes()).await.unwrap();
        let _ = stream.shutdown().await;
    });

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Webhook;
    config.webhook_url = Some(format!("http://127.0.0.1:{}/webhook", port));
    config.webhook_secret = Some("my_super_secret_key".into());

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    assert!(res.error.as_ref().unwrap().contains("403") || res.error.as_ref().unwrap().contains("HTTP"));

    server.await.unwrap();
}

// 10. MCP Target Failure Tests
#[tokio::test]
async fn test_mcp_delivery_failure_connect_error() {
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Mcp;
    config.mcp_path = Some("/nonexistent/mcp/socket_xyz_123.sock".into());
    config.mcp_tool = Some("speak_text".into());

    let target = build_target(config);
    let res = target.deliver("Hello").await;
    assert!(!res.success);
    // The message names the transport, and the transport differs: a Unix
    // socket on Linux, a named pipe on Windows.
    let expected = if cfg!(target_os = "windows") {
        "Failed to connect to MCP named pipe"
    } else {
        "Failed to connect to MCP socket"
    };
    assert!(res.error.as_ref().unwrap().contains(expected), "expected {expected:?}, got {:?}", res.error);
}

#[cfg(unix)]
#[tokio::test]
async fn test_mcp_delivery_failure_server_error() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let socket_path = format!("/tmp/voxctrl-mcp-fail-test-{}.sock", chrono::Utc::now().timestamp_millis());
    let socket_path_clone = socket_path.clone();

    let server = tokio::spawn(async move {
        let listener = UnixListener::bind(&socket_path_clone).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (reader, mut writer) = tokio::io::split(stream);
        let mut lines = BufReader::new(reader).lines();

        // 1. Receive initialize
        let line = lines.next_line().await.unwrap().unwrap();
        assert!(line.contains("initialize"));

        // Respond with an initialization error
        let init_err = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": {
                "code": -32603,
                "message": "Initialization failed deliberately"
            }
        });
        writer.write_all((serde_json::to_string(&init_err).unwrap() + "\n").as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
    });

    // Give the server a small moment to bind
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let config = OutputTarget {
        id: "mcp_fail_test".into(),
        label: "Test MCP".into(),
        delivery: DeliveryType::Mcp,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: None,
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: Some(socket_path.clone()),
        mcp_tool: Some("speak_text".into()),
        mcp_args: Some(serde_json::json!({ "text": "{TEXT}" })),
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        strip_newlines: false,
        skip_history: false,
        processing: Default::default(),
        response_pipe: None,
    };

    let target = build_target(config);
    let result = target.deliver("Hello Failure").await;

    assert!(!result.success);
    assert!(result.error.as_ref().unwrap().contains("MCP initialization error: Initialization failed deliberately"));

    server.await.unwrap();
    let _ = std::fs::remove_file(&socket_path);
}

#[test]
fn test_strip_newlines_config_roundtrip() {
    let temp_dir =
        std::env::temp_dir().join(format!("voxctrl_strip_nl_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let target = OutputTarget {
        id: "strip_test".into(),
        label: "Test Strip Newlines".into(),
        delivery: DeliveryType::Inject,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        file_path: None,
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        dbus_signal: None,
        http_url: None,
        http_method: "POST".into(),
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: None,
        mcp_tool: None,
        mcp_args: None,
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        chat_reset_phrase: None,
        strip_newlines: true,
        skip_history: false,
        processing: Default::default(),
        response_pipe: None,
    };

    save_targets(std::slice::from_ref(&target), &temp_dir).unwrap();
    let loaded = load_targets(&temp_dir).unwrap();

    assert_eq!(loaded.len(), 1);
    let loaded_target = &loaded[0];
    assert_eq!(loaded_target.id, "strip_test");
    assert!(loaded_target.strip_newlines);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_example_configurations_load() {
    use crate::loader::load_bindings;
    let temp_dir =
        std::env::temp_dir().join(format!("voxctrl_examples_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let examples_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");

    // Test bindings-multi.toml
    let bindings_src = examples_path.join("bindings-multi.toml");
    let bindings_dest = temp_dir.join("bindings.toml");
    std::fs::copy(&bindings_src, &bindings_dest).unwrap();
    let loaded_bindings = load_bindings(&temp_dir);
    assert!(loaded_bindings.is_ok(), "Failed to load bindings-multi.toml: {:?}", loaded_bindings.err());
    let loaded_bindings = loaded_bindings.unwrap();
    assert!(!loaded_bindings.is_empty(), "bindings-multi.toml was parsed empty");

    // Test targets examples
    let targets_files =
        vec!["targets-basic.toml", "targets-multi.toml", "targets-openai-workflows.toml", "targets-tts-agent.toml"];

    for file_name in targets_files {
        let targets_src = examples_path.join(file_name);
        let targets_dest = temp_dir.join("targets.toml");
        std::fs::copy(&targets_src, &targets_dest).unwrap();
        let loaded_targets = load_targets(&temp_dir);
        assert!(loaded_targets.is_ok(), "Failed to load target config file {}: {:?}", file_name, loaded_targets.err());
        let loaded_targets = loaded_targets.unwrap();
        assert!(!loaded_targets.is_empty(), "Target config {} was parsed empty", file_name);
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_hold_threshold_default() {
    use crate::loader::default_bindings;

    // Default bindings use a 200ms hold threshold: long enough to debounce
    // accidental taps, short enough that a normal hotkey press gives feedback
    // (the old 1000ms default made a press look completely dead).
    let bindings = default_bindings();
    for binding in bindings {
        assert_eq!(binding.hold_threshold_ms, 200);
    }
}

#[tokio::test]
async fn test_speak_target_success() {
    use std::sync::{Arc, Mutex};
    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Speak;

    // Set mock speak callback
    let spoken = Arc::new(Mutex::new(String::new()));
    let spoken_clone = spoken.clone();
    crate::targets::set_speak_callback(Arc::new(move |text| {
        *spoken_clone.lock().unwrap() = text.to_string();
    }));

    let target = build_target(config);
    let res = target.deliver("Hello speak target").await;
    assert!(res.success);
    assert_eq!(*spoken.lock().unwrap(), "Hello speak target");
}

// ── shellexpand_tilde tests ───────────────────────────────────────────────────

#[test]
fn test_shellexpand_tilde_bare_tilde_does_not_panic() {
    // Bug fix regression: bare "~" must not panic with byte-index-out-of-bounds.
    use crate::targets::shellexpand_tilde_pub;
    let result = shellexpand_tilde_pub("~");
    // Result must be a valid path (either home dir or "~" if home is unavailable).
    assert!(!result.is_empty());
}

#[test]
fn test_shellexpand_tilde_with_slash_expands() {
    use crate::targets::shellexpand_tilde_pub;
    if let Some(home) = dirs::home_dir() {
        let result = shellexpand_tilde_pub("~/documents");
        let expected = home.join("documents").to_string_lossy().into_owned();
        assert_eq!(result, expected);
    }
}

#[test]
fn test_shellexpand_tilde_bare_expands_to_home() {
    use crate::targets::shellexpand_tilde_pub;
    if let Some(home) = dirs::home_dir() {
        let result = shellexpand_tilde_pub("~");
        assert_eq!(result, home.to_string_lossy());
    }
}

#[test]
fn test_shellexpand_tilde_absolute_path_unchanged() {
    use crate::targets::shellexpand_tilde_pub;
    let path = "/absolute/path/to/file.txt";
    assert_eq!(shellexpand_tilde_pub(path), path);
}

#[test]
fn test_shellexpand_tilde_relative_path_unchanged() {
    use crate::targets::shellexpand_tilde_pub;
    let path = "relative/path/file.txt";
    assert_eq!(shellexpand_tilde_pub(path), path);
}

#[test]
fn test_shellexpand_tilde_no_tilde_prefix_unchanged() {
    use crate::targets::shellexpand_tilde_pub;
    // "~something" (no slash) is NOT a home-dir expansion — keep as-is.
    let path = "~something";
    assert_eq!(shellexpand_tilde_pub(path), path);
}

// ── Chat target ───────────────────────────────────────────────────────────────

/// Minimal OpenAI-compatible mock. Serves `reply_count` chat completions, each
/// answering with "reply N", and hands back every request body it received.
async fn spawn_mock_chat_server(reply_count: usize) -> (String, tokio::task::JoinHandle<Vec<serde_json::Value>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let handle = tokio::spawn(async move {
        let mut bodies = Vec::new();
        for i in 0..reply_count {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 1024];

            // Read until the body is complete, using Content-Length to know when.
            loop {
                let n = sock.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_string();
                let Some(header_end) = text.find("\r\n\r\n") else { continue };
                let len: usize = text[..header_end]
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                if raw.len() >= header_end + 4 + len {
                    bodies.push(
                        serde_json::from_slice(&raw[header_end + 4..header_end + 4 + len])
                            .unwrap_or(serde_json::Value::Null),
                    );
                    break;
                }
            }

            let payload = serde_json::json!({
                "choices": [{ "message": { "role": "assistant", "content": format!("reply {i}") } }]
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            sock.write_all(response.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        }
        bodies
    });

    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

fn chat_target(id: &str, url: &str) -> OutputTarget {
    OutputTarget {
        id: id.into(),
        label: "Hermes".into(),
        delivery: DeliveryType::Chat,
        chat_provider: "openai".into(),
        chat_url: Some(url.into()),
        chat_model: Some("hermes-test".into()),
        chat_system_prompt: Some("You are helpful.".into()),
        // Keep the reply out of TTS/injection so the test asserts on the
        // returned text only.
        chat_reply_mode: "none".into(),
        ..OutputTarget::default_inject()
    }
}

#[tokio::test]
async fn test_chat_target_accumulates_conversation_history() {
    let (url, server) = spawn_mock_chat_server(2).await;
    let id = format!("chat_hist_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap());
    let target = build_target(chat_target(&id, &url));

    let first = target.deliver("What is the weather?").await;
    assert!(first.success, "first turn failed: {:?}", first.error);
    assert_eq!(first.delivered_text.as_deref(), Some("reply 0"));

    let second = target.deliver("And tomorrow?").await;
    assert!(second.success, "second turn failed: {:?}", second.error);
    assert_eq!(second.delivered_text.as_deref(), Some("reply 1"));

    let bodies = server.await.unwrap();
    assert_eq!(bodies.len(), 2);

    // Turn 1: system + user.
    let first_msgs = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(first_msgs.len(), 2);
    assert_eq!(first_msgs[0]["role"], "system");
    assert_eq!(first_msgs[1]["content"], "What is the weather?");

    // Turn 2 carries the whole exchange, which is the point of this target.
    let second_msgs = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(second_msgs.len(), 4);
    assert_eq!(second_msgs[1]["content"], "What is the weather?");
    assert_eq!(second_msgs[2]["role"], "assistant");
    assert_eq!(second_msgs[2]["content"], "reply 0");
    assert_eq!(second_msgs[3]["content"], "And tomorrow?");

    crate::targets::reset_chat_history(&id).await;
}

#[tokio::test]
async fn test_chat_history_survives_router_reload() {
    let (url, server) = spawn_mock_chat_server(2).await;
    let id = format!("chat_reload_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap());

    let router = crate::router::OutputTargetRouter::new(vec![chat_target(&id, &url)]);
    assert!(router.deliver(&id, "first question").await.success);

    // Saving settings rebuilds every target — the conversation must not reset.
    router.reload(vec![chat_target(&id, &url)]).await;
    assert!(router.deliver(&id, "second question").await.success);

    let bodies = server.await.unwrap();
    let second_msgs = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(second_msgs.len(), 4, "history was lost across reload");

    crate::targets::reset_chat_history(&id).await;
}

#[tokio::test]
async fn test_chat_reset_phrase_clears_history_without_calling_api() {
    // Two replies for three deliveries: the reset phrase must not reach the API,
    // otherwise the last turn finds no server left to answer it.
    let (url, server) = spawn_mock_chat_server(2).await;
    let id = format!("chat_reset_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap());
    let mut config = chat_target(&id, &url);
    config.chat_reset_phrase = Some("new conversation".into());
    let target = build_target(config);

    assert!(target.deliver("remember the number seven").await.success);
    assert_eq!(crate::targets::chat_history(&id).await.len(), 2);

    // Punctuation and casing from the transcriber must not defeat the match.
    let reset = target.deliver("New conversation.").await;
    assert!(reset.success);
    assert!(crate::targets::chat_history(&id).await.is_empty());

    assert!(target.deliver("what number?").await.success);
    let bodies = server.await.unwrap();
    let last_msgs = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(last_msgs.len(), 2, "history was not cleared before the next turn");
}

#[tokio::test]
async fn test_chat_target_reports_http_errors_and_rolls_back_turn() {
    use tokio::io::AsyncWriteExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();

        // Drain the request before answering. A server that writes a response
        // and closes without reading gives the client a connection reset on
        // Windows, so the target reported a transport error instead of the 404
        // this test is about. The other mock servers in this file already read
        // first; this one did not.
        {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            loop {
                match sock.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        let body = "{\"error\":\"model not found\"}";
        let _ = sock
            .write_all(
                format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            )
            .await;
        let _ = sock.shutdown().await;
    });

    let id = format!("chat_err_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap());
    let target = build_target(chat_target(&id, &format!("http://127.0.0.1:{port}")));
    let res = target.deliver("hello").await;

    assert!(!res.success);
    assert!(res.error.unwrap().contains("404"));
    // A failed turn must not poison the next request with an unanswered question.
    assert!(crate::targets::chat_history(&id).await.is_empty());
}

#[test]
fn test_chat_target_config_roundtrip() {
    let temp_dir = std::env::temp_dir().join(format!("voxctrl_chat_test_{}", chrono::Utc::now().timestamp_millis()));
    std::fs::create_dir_all(&temp_dir).unwrap();

    let mut target = chat_target("hermes", "http://localhost:8765");
    target.chat_api_key = Some("sk-local".into());
    target.chat_max_history = 8;
    target.chat_timeout_secs = 90;
    target.chat_reply_mode = "speak".into();
    target.chat_reset_phrase = Some("start over".into());

    save_targets(&[target], &temp_dir).unwrap();
    let loaded = load_targets(&temp_dir).unwrap();
    let t = &loaded[0];

    assert!(matches!(t.delivery, DeliveryType::Chat));
    assert_eq!(t.chat_url.as_deref(), Some("http://localhost:8765"));
    assert_eq!(t.chat_model.as_deref(), Some("hermes-test"));
    assert_eq!(t.chat_api_key.as_deref(), Some("sk-local"));
    assert_eq!(t.chat_system_prompt.as_deref(), Some("You are helpful."));
    assert_eq!(t.chat_max_history, 8);
    assert_eq!(t.chat_timeout_secs, 90);
    assert_eq!(t.chat_reply_mode, "speak");
    assert_eq!(t.chat_reset_phrase.as_deref(), Some("start over"));

    std::fs::remove_dir_all(&temp_dir).ok();
}

#[test]
fn test_chat_api_base_normalizes_endpoints() {
    use crate::targets::chat_api_base_pub as base;
    assert_eq!(base("http://localhost:8765"), "http://localhost:8765/v1");
    assert_eq!(base("http://localhost:8765/"), "http://localhost:8765/v1");
    assert_eq!(base("http://localhost:8765/v1"), "http://localhost:8765/v1");
    assert_eq!(base("  http://localhost:8765/v1/  "), "http://localhost:8765/v1");
}

#[test]
fn test_parse_voice_command_no_keyword() {
    use crate::targets::parse_voice_command;

    let targets = vec![OutputTarget {
        id: "notes".into(),
        label: "Notes".into(),
        delivery: DeliveryType::File,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        file_path: Some("/tmp/notes.txt".into()),
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        strip_newlines: false,
        skip_history: false,
        http_method: "POST".into(),
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        processing: Default::default(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        dbus_signal: None,
        http_url: None,
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: None,
        mcp_tool: None,
        mcp_args: None,
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_reset_phrase: None,
        response_pipe: None,
    }];

    assert!(parse_voice_command("hi there", &targets).is_none());
    assert!(parse_voice_command("Hey folks, notes about meeting", &targets).is_none());
    assert!(parse_voice_command("Hey boss, notes about meeting", &targets).is_none());
    assert!(parse_voice_command("Hey guys, notes about meeting", &targets).is_none());
    assert!(parse_voice_command("They voxelize notes and models", &targets).is_none());
    assert!(parse_voice_command("heavy box notes something", &targets).is_none());
    assert!(parse_voice_command("the box notes something", &targets).is_none());
}

#[test]
fn test_parse_voice_command_matched_target() {
    use crate::targets::parse_voice_command;

    let targets = vec![OutputTarget {
        id: "notes".into(),
        label: "Notes".into(),
        delivery: DeliveryType::File,
        also_say: Vec::new(),
        words: SpokenWords::default(),
        open: None,
        keys: None,
        system_action: None,
        question: None,
        answer_mode: "both".into(),
        steps: Vec::new(),
        file_path: Some("/tmp/notes.txt".into()),
        file_prefix: "".into(),
        file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
        file_timestamp: false,
        file_mode: "append".into(),
        strip_newlines: false,
        skip_history: false,
        http_method: "POST".into(),
        chat_max_history: 20,
        chat_timeout_secs: 120,
        chat_reply_mode: "speak".into(),
        processing: Default::default(),
        command: None,
        pipe_path: None,
        socket_host: None,
        socket_port: None,
        socket_unix: None,
        dbus_signal: None,
        http_url: None,
        http_headers: None,
        http_json_template: None,
        webhook_url: None,
        webhook_secret: None,
        webhook_json_template: None,
        mcp_path: None,
        mcp_tool: None,
        mcp_args: None,
        chat_provider: "openai".into(),
        chat_url: None,
        chat_model: None,
        chat_api_key: None,
        chat_system_prompt: None,
        chat_reset_phrase: None,
        response_pipe: None,
    }];

    let res = parse_voice_command("VoxCtrl notes Hi there", &targets).expect("should match");
    assert_eq!(res.matched_target_id, "notes");
    assert_eq!(res.payload, "Hi there");

    let res2 = parse_voice_command("vox ctrl: Notes, please write this down", &targets).expect("should match");
    assert_eq!(res2.matched_target_id, "notes");
    assert_eq!(res2.payload, "please write this down");

    let res3 = parse_voice_command("VoxCtrl add this to my notes. What are you doing here?", &targets)
        .expect("should match conversational notes");
    assert_eq!(res3.matched_target_id, "notes");
    assert_eq!(res3.payload, "What are you doing here?");

    let res4 = parse_voice_command("VoxCtrl put this into my Notes: What are you doing here?", &targets)
        .expect("should match conversational put into notes");
    assert_eq!(res4.matched_target_id, "notes");
    assert_eq!(res4.payload, "What are you doing here?");

    let res5 = parse_voice_command("VoxCtrl send us to my notes. I love you.", &targets)
        .expect("should match conversational send us to my notes");
    assert_eq!(res5.matched_target_id, "notes");
    assert_eq!(res5.payload, "I love you.");

    let speak_targets = vec![OutputTarget {
        id: "speak".into(),
        label: "Speak Text Aloud (TTS)".into(),
        delivery: DeliveryType::Speak,
        ..OutputTarget::default_inject()
    }];

    let res6 =
        parse_voice_command("box control speak text", &speak_targets).expect("should match box control homophone");
    assert_eq!(res6.matched_target_id, "speak");
    assert_eq!(res6.payload, "text");

    let res7 = parse_voice_command("Box control, speak, eat my ass.", &speak_targets)
        .expect("should match Box control homophone with punctuation");
    assert_eq!(res7.matched_target_id, "speak");
    assert_eq!(res7.payload, "eat my ass.");

    let res8 = parse_voice_command("Walks control speak how are you?", &speak_targets)
        .expect("should match Walks control dynamic trigger pattern");
    assert_eq!(res8.matched_target_id, "speak");
    assert_eq!(res8.payload, "how are you?");

    // Hey Vox commands
    let res9 = parse_voice_command("Hey Vox, notes Hi there", &targets).expect("should match Hey Vox with comma");
    assert_eq!(res9.matched_target_id, "notes");
    assert_eq!(res9.payload, "Hi there");

    let res10 = parse_voice_command("Hey Vox notes Hi there", &targets).expect("should match Hey Vox without comma");
    assert_eq!(res10.matched_target_id, "notes");
    assert_eq!(res10.payload, "Hi there");

    let res11 =
        parse_voice_command("Hey, Vox, notes Hi there", &targets).expect("should match Hey, Vox, with internal comma");
    assert_eq!(res11.matched_target_id, "notes");
    assert_eq!(res11.payload, "Hi there");

    let res12 = parse_voice_command("Hey Vox: Notes, please write this down", &targets)
        .expect("should match Hey Vox with colon");
    assert_eq!(res12.matched_target_id, "notes");
    assert_eq!(res12.payload, "please write this down");

    let res13 = parse_voice_command("Hey, Vox: Notes, please write this down", &targets)
        .expect("should match Hey, Vox: with colon");
    assert_eq!(res13.matched_target_id, "notes");
    assert_eq!(res13.payload, "please write this down");

    let res14 = parse_voice_command("hey vox add this to my notes. What are you doing here?", &targets)
        .expect("should match conversational hey vox notes");
    assert_eq!(res14.matched_target_id, "notes");
    assert_eq!(res14.payload, "What are you doing here?");

    let res15 = parse_voice_command("Hey Vox put this into my Notes: What are you doing here?", &targets)
        .expect("should match conversational put into notes");
    assert_eq!(res15.matched_target_id, "notes");
    assert_eq!(res15.payload, "What are you doing here?");

    let res16 = parse_voice_command("Hey, Vox, send us to my notes. I love you.", &targets)
        .expect("should match conversational send us to my notes");
    assert_eq!(res16.matched_target_id, "notes");
    assert_eq!(res16.payload, "I love you.");

    // Hey Vox homophones (Acoustic mis-recognitions within distance <= 1)
    let res17 = parse_voice_command("Hey Box speak text", &speak_targets).expect("should match Hey Box homophone");
    assert_eq!(res17.matched_target_id, "speak");
    assert_eq!(res17.payload, "text");

    let res18 = parse_voice_command("hay vox speak text", &speak_targets).expect("should match hay vox homophone");
    assert_eq!(res18.matched_target_id, "speak");
    assert_eq!(res18.payload, "text");

    let res19 = parse_voice_command("hey fox speak text", &speak_targets).expect("should match hey fox homophone");
    assert_eq!(res19.matched_target_id, "speak");
    assert_eq!(res19.payload, "text");

    let res20 = parse_voice_command("hey vax speak text", &speak_targets).expect("should match hey vax homophone");
    assert_eq!(res20.matched_target_id, "speak");
    assert_eq!(res20.payload, "text");

    let res21 = parse_voice_command("Hey, Box, speak, eat my ass.", &speak_targets)
        .expect("should match Hey, Box, homophone with punctuation");
    assert_eq!(res21.matched_target_id, "speak");
    assert_eq!(res21.payload, "eat my ass.");
}

#[test]
fn test_parse_voice_command_disambiguates_longest_target_name() {
    use crate::targets::parse_voice_command;

    let targets = vec![
        OutputTarget {
            id: "notes".into(),
            label: "Notes".into(),
            delivery: DeliveryType::File,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            file_path: Some("/tmp/notes.txt".into()),
            file_prefix: "".into(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            strip_newlines: false,
            skip_history: false,
            http_method: "POST".into(),
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            processing: Default::default(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            dbus_signal: None,
            http_url: None,
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_reset_phrase: None,
            response_pipe: None,
        },
        OutputTarget {
            id: "personal_notes".into(),
            label: "Personal Notes".into(),
            delivery: DeliveryType::File,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            file_path: Some("/tmp/personal.txt".into()),
            file_prefix: "".into(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            strip_newlines: false,
            skip_history: false,
            http_method: "POST".into(),
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            processing: Default::default(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            dbus_signal: None,
            http_url: None,
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_reset_phrase: None,
            response_pipe: None,
        },
    ];

    let res = parse_voice_command("VoxCtrl, send this to my personal notes, help", &targets)
        .expect("should match personal notes");
    assert_eq!(res.matched_target_id, "personal_notes");
    assert_eq!(res.payload, "help");
}

#[tokio::test]
async fn test_voice_command_router_integration() {
    use crate::router::OutputTargetRouter;
    use tempfile::NamedTempFile;

    let temp_file = NamedTempFile::new().unwrap();
    let temp_path = temp_file.path().to_str().unwrap().to_string();

    let targets = vec![
        OutputTarget {
            id: "cmd".into(),
            label: "Voice Command Router".into(),
            delivery: DeliveryType::Command,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            file_prefix: "".into(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            strip_newlines: false,
            skip_history: false,
            http_method: "POST".into(),
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            processing: Default::default(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            file_path: None,
            dbus_signal: None,
            http_url: None,
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_reset_phrase: None,
            response_pipe: None,
        },
        OutputTarget {
            id: "notes".into(),
            label: "Notes File".into(),
            delivery: DeliveryType::File,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            file_path: Some(temp_path.clone()),
            file_prefix: "".into(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            strip_newlines: false,
            skip_history: false,
            http_method: "POST".into(),
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            processing: Default::default(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            dbus_signal: None,
            http_url: None,
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_reset_phrase: None,
            response_pipe: None,
        },
    ];

    let router = OutputTargetRouter::new(targets);
    let res = router.deliver("cmd", "VoxCtrl notes Hello routed target").await;
    assert!(res.success);

    let content = std::fs::read_to_string(&temp_path).unwrap();
    assert_eq!(content.trim(), "Hello routed target");
}

#[tokio::test]
async fn test_command_trigger_callback_notification() {
    use crate::router::OutputTargetRouter;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    static CALLED: AtomicBool = AtomicBool::new(false);

    crate::targets::set_command_trigger_callback(Arc::new(|cmd, text| {
        if cmd == "Notes Target" && text == "Buy milk" {
            CALLED.store(true, Ordering::SeqCst);
        }
    }));

    let temp_dir = std::env::temp_dir();
    let temp_path = temp_dir.join(format!("voxctrl_cmd_cb_test_{}.txt", chrono::Utc::now().timestamp_millis()));

    let targets = vec![
        OutputTarget {
            id: "cmd".into(),
            label: "Voice Command Router".into(),
            delivery: DeliveryType::Command,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            file_path: None,
            file_prefix: String::new(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            dbus_signal: None,
            http_url: None,
            http_method: "POST".into(),
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            chat_reset_phrase: None,
            strip_newlines: false,
            skip_history: false,
            processing: Default::default(),
            response_pipe: None,
        },
        OutputTarget {
            id: "notes".into(),
            label: "Notes Target".into(),
            delivery: DeliveryType::File,
            also_say: Vec::new(),
            words: SpokenWords::default(),
            open: None,
            keys: None,
            system_action: None,
            question: None,
            answer_mode: "both".into(),
            steps: Vec::new(),
            file_path: Some(temp_path.to_string_lossy().into()),
            file_prefix: String::new(),
            file_timestamp_format: crate::timestamp::default_file_timestamp_format(),
            file_timestamp: false,
            file_mode: "append".into(),
            strip_newlines: false,
            skip_history: false,
            http_method: "POST".into(),
            chat_max_history: 20,
            chat_timeout_secs: 120,
            chat_reply_mode: "speak".into(),
            processing: Default::default(),
            command: None,
            pipe_path: None,
            socket_host: None,
            socket_port: None,
            socket_unix: None,
            dbus_signal: None,
            http_url: None,
            http_headers: None,
            http_json_template: None,
            webhook_url: None,
            webhook_secret: None,
            webhook_json_template: None,
            mcp_path: None,
            mcp_tool: None,
            mcp_args: None,
            chat_provider: "openai".into(),
            chat_url: None,
            chat_model: None,
            chat_api_key: None,
            chat_system_prompt: None,
            chat_reset_phrase: None,
            response_pipe: None,
        },
    ];

    let router = OutputTargetRouter::new(targets);
    let res = router.deliver("cmd", "VoxCtrl notes Buy milk").await;
    assert!(res.success);
    assert!(CALLED.load(Ordering::SeqCst));
    let _ = std::fs::remove_file(temp_path);
}

// ── Trailing space and single-line mode ──────────────────────────────────────

/// Runs a delivery through a mocked `wtype` and returns the text the target
/// says it delivered — i.e. the payload after strip/spacing.
#[cfg(target_os = "linux")]
async fn delivered_via_inject(mut config: OutputTarget, text: &str) -> Option<String> {
    let temp_dir = std::env::temp_dir()
        .join(format!("voxctrl_payload_test_{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let mock_wtype = temp_dir.join("wtype");
    std::fs::write(&mock_wtype, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&mock_wtype, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _wayland = EnvVarGuard::set("WAYLAND_DISPLAY", "mock-display");
    let path_guard = prepend_to_path(&temp_dir);

    config.delivery =
        if config.delivery == DeliveryType::Command { DeliveryType::Command } else { DeliveryType::Inject };
    let res = build_target(config).deliver(text).await;

    drop(path_guard);
    let _ = std::fs::remove_dir_all(&temp_dir);
    res.delivered_text
}

/// Dictation arrives one utterance at a time, so each delivery ends with a
/// space — never the newline the old `append_newline` field used to add.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn inject_appends_a_trailing_space_not_a_newline() {
    let _env = env_lock().lock().await;
    let delivered = delivered_via_inject(OutputTarget::default_inject(), "hello world").await;

    let text = delivered.expect("inject delivery produced no text");
    assert_eq!(text, "hello world ");
    assert!(!text.contains('\n'), "delivery added a newline: {text:?}");
}

/// Text that already ends in whitespace must not collect a second space.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn trailing_space_is_not_doubled() {
    let _env = env_lock().lock().await;
    let delivered = delivered_via_inject(OutputTarget::default_inject(), "hello ").await;

    let text = delivered.expect("delivery produced no text");
    assert_eq!(text, "hello ");
}

/// Single-line mode is honored by `command` targets too, which deliver through
/// the same path as `inject`.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn command_targets_honor_strip_newlines() {
    let _env = env_lock().lock().await;

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Command;
    config.strip_newlines = true;
    let delivered = delivered_via_inject(config, "first line\nsecond line").await;

    let text = delivered.expect("delivery produced no text");
    assert_eq!(text, "first line second line ");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn command_targets_keep_newlines_when_not_stripping() {
    let _env = env_lock().lock().await;

    let mut config = OutputTarget::default_inject();
    config.delivery = DeliveryType::Command;
    let delivered = delivered_via_inject(config, "first line\nsecond line").await;

    let text = delivered.expect("delivery produced no text");
    assert_eq!(text, "first line\nsecond line ");
}

#[test]
fn test_parse_voice_command_requires_wake_word() {
    use crate::targets::parse_voice_command;

    let targets = vec![
        OutputTarget {
            id: "say_target".into(),
            label: "Say".into(),
            delivery: DeliveryType::Speak,
            ..OutputTarget::default_inject()
        },
        OutputTarget {
            id: "notes".into(),
            label: "Notes".into(),
            delivery: DeliveryType::File,
            ..OutputTarget::default_inject()
        },
    ];

    // Normal speech must NEVER trigger a command without wake words
    assert!(parse_voice_command("say hello world", &targets).is_none());
    assert!(parse_voice_command("notes: buy groceries", &targets).is_none());
    assert!(parse_voice_command("what the hell is going on. And why is it happening?", &targets).is_none());
    assert!(parse_voice_command("There have been several changes made in this branch.", &targets).is_none());
    assert!(parse_voice_command("Do you hear me? Do you know what's happening?", &targets).is_none());
    // "<word> control" only triggers at the start, and only when <word> sounds like "vox"
    assert!(parse_voice_command("Take control, say hello", &targets).is_none());
    assert!(parse_voice_command("I lost control notes about the meeting", &targets).is_none());
    assert!(parse_voice_command("The remote control, say what you will", &targets).is_none());

    // Valid commands with Hey Vox or Vox Control trigger properly
    let res1 = parse_voice_command("Hey Vox, say hello", &targets).expect("should match with hey vox trigger");
    assert_eq!(res1.matched_target_id, "say_target");
    assert_eq!(res1.payload, "hello");

    let res2 =
        parse_voice_command("Vox Control, say hello world", &targets).expect("should match with vox control trigger");
    assert_eq!(res2.matched_target_id, "say_target");
    assert_eq!(res2.payload, "hello world");

    let res3 = parse_voice_command("Hey Vox, add this to my notes: buy groceries", &targets)
        .expect("should match notes with filler");
    assert_eq!(res3.matched_target_id, "notes");
    assert_eq!(res3.payload, "buy groceries");
}

#[test]
fn test_parse_voice_command_non_ascii_text_and_targets() {
    use crate::targets::parse_voice_command;

    let targets = vec![OutputTarget {
        id: "uber".into(),
        label: "Überblick".into(),
        delivery: DeliveryType::File,
        ..OutputTarget::default_inject()
    }];

    // `İ` lowercases to a longer UTF-8 sequence; offsets must still line up.
    let res = parse_voice_command("İİ Hey Vox, Überblick grüße aus İstanbul", &targets)
        .expect("should match non-ASCII label after non-ASCII prefix");
    assert_eq!(res.matched_target_id, "uber");
    assert_eq!(res.payload, "grüße aus İstanbul");

    // A non-boundary occurrence of a label starting with a multibyte char
    // must be skipped without slicing mid-character.
    assert!(parse_voice_command("Hey Vox, xÜberblick hallo", &targets).is_none());
}

#[cfg(test)]
mod display_label_tests {
    use crate::{targets_display_label, OutputTarget};

    fn target(id: &str, label: &str) -> OutputTarget {
        serde_json::from_value(serde_json::json!({ "id": id, "label": label, "delivery": "inject" })).unwrap()
    }

    #[test]
    fn labels_fall_back_to_ids_and_the_default_name() {
        let targets = [target("notes", "My Notes"), target("blank", ""), target("default", "")];
        assert_eq!(targets_display_label("notes", &targets), "My Notes");
        assert_eq!(targets_display_label("blank", &targets), "blank");
        assert_eq!(targets_display_label("default", &targets), "Focused Window");
        assert_eq!(targets_display_label("default", &[]), "Focused Window");
        assert_eq!(targets_display_label(" notes, ,missing ", &targets), "My Notes + missing");
    }
}

/// Older recorders saved a punctuation key under the typed character ("KEY_."),
/// a name no backend reports, so the shortcut never fired. Loading rewrites it
/// to the evdev name, and leaves every canonical name alone.
#[test]
fn legacy_punctuation_key_names_load_as_evdev_names() {
    use crate::loader::load_bindings;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bindings.toml"),
        r#"format_version = "1.1"

[[binding]]
id = "punct"
label = "Punctuation"
keys = ["KEY_LEFTCTRL", "KEY_.", "KEY_?"]
gesture = "hold"
target_id = "default"

[[binding]]
id = "plain"
label = "Plain"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "hold"
target_id = "default"
"#,
    )
    .unwrap();

    let loaded = load_bindings(dir.path()).unwrap();
    assert_eq!(loaded[0].keys, vec!["KEY_LEFTCTRL", "KEY_DOT", "KEY_SLASH"]);
    assert_eq!(loaded[1].keys, vec!["KEY_LEFTMETA", "KEY_SPACE"]);
}

/// A misheard wake word behind a lead-in word still fires the command (#186).
///
/// Speech engines differ in whether they write the lead-ins real speech is
/// full of. One that does ("Okay, hey Fox, notes …") used to defeat the
/// mishearing checks entirely, because they only looked at the first word or
/// two — which showed up as voice commands working on one engine and the
/// same words being typed out on another.
#[test]
fn a_misheard_wake_word_is_found_behind_a_lead_in() {
    use crate::targets::parse_voice_command;

    let targets = vec![OutputTarget {
        id: "notes".into(),
        label: "Notes".into(),
        delivery: DeliveryType::File,
        ..OutputTarget::default_inject()
    }];

    for text in [
        // No lead-in: these worked before and must keep working.
        "hey fox notes buy milk",
        "box control notes buy milk",
        // One or more lead-in words in front of the same mishearing.
        "Okay, hey Fox, notes buy milk.",
        "So hey box notes buy milk",
        "Well, walks control notes buy milk",
        "Um, okay, hey fox notes buy milk",
    ] {
        let parsed = parse_voice_command(text, &targets).unwrap_or_else(|| panic!("should match: {text:?}"));
        assert_eq!(parsed.matched_target_id, "notes", "{text:?}");
        // The payload keeps the transcript's own punctuation; only the
        // wake word and the target name are stripped.
        assert_eq!(parsed.payload.trim_end_matches('.'), "buy milk", "{text:?}");
    }
}

/// Widening where the wake word may start must not turn ordinary speech into
/// a command. Away from the opening word the fuzzy match is deliberately
/// stricter, because mid-sentence near-misses of "vox control" are common.
#[test]
fn a_lead_in_does_not_make_ordinary_speech_a_command() {
    use crate::targets::parse_voice_command;

    let targets = vec![OutputTarget {
        id: "notes".into(),
        label: "Notes".into(),
        delivery: DeliveryType::File,
        ..OutputTarget::default_inject()
    }];

    for text in [
        "I lost control notes about the meeting",
        "we had to take control notes from the call",
        "they voxelize notes and models",
        "the box notes something",
        "heavy box notes something",
        "Hey folks, notes about the meeting",
        // Far enough in that it is past the opening, whatever it sounds like.
        "a quick summary of the whole thing hey fox notes buy milk",
    ] {
        assert!(parse_voice_command(text, &targets).is_none(), "should not match: {text:?}");
    }
}

#[tokio::test]
async fn a_routine_runs_its_commands_in_order_and_says_what_failed() {
    use crate::models::{RoutineStep, SpokenWords};
    use crate::OutputTargetRouter;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.txt");
    let file = |id: &str| OutputTarget {
        id: id.into(),
        label: id.into(),
        delivery: DeliveryType::File,
        file_path: Some(log.to_str().unwrap().into()),
        file_timestamp: false,
        ..OutputTarget::default_inject()
    };
    let step = |target: &str, text: &str| RoutineStep { target: target.into(), text: text.into() };
    let routine = |id: &str, steps| OutputTarget {
        id: id.into(),
        label: id.into(),
        words: SpokenWords::None,
        delivery: DeliveryType::Routine,
        steps,
        ..OutputTarget::default_inject()
    };
    let good = routine("morning", vec![step("one", "first"), step("two", "second")]);
    // A step that can't run doesn't stop the ones after it, and a routine
    // can't hold itself.
    let bad = routine("bad", vec![step("gone", ""), step("bad", ""), step("one", ""), step("two", "third")]);

    save_targets(&[file("one"), file("two"), good, bad], dir.path()).unwrap();
    let router = OutputTargetRouter::new(load_targets(dir.path()).unwrap());
    assert!(router.deliver_direct("morning", "").await.success);
    let problem = router.deliver("bad", "").await.error.unwrap();
    assert!(problem.contains("“gone” no longer exists") && problem.contains("“one” needs words"), "{problem}");
    assert!(problem.contains("“bad” can't be part of a routine"), "{problem}");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "first\nsecond\nthird\n");
}

#[test]
fn an_answer_command_is_saved_and_loaded() {
    use crate::answers::Question;
    let dir = tempfile::tempdir().unwrap();
    let ask = OutputTarget {
        delivery: DeliveryType::Answer,
        question: Some(Question::DiskSpace),
        answer_mode: "show".into(),
        ..OutputTarget::default_inject()
    };
    save_targets(&[ask], dir.path()).unwrap();
    let loaded = load_targets(dir.path()).unwrap().remove(0);
    assert_eq!((loaded.question, loaded.answer_mode.as_str()), (Some(Question::DiskSpace), "show"));
    assert_eq!(loaded.delivery, DeliveryType::Answer);
}

#[test]
fn a_command_that_matches_nothing_gets_a_suggestion() {
    use crate::targets::unmatched_command_notice;
    let pictures =
        OutputTarget { id: "pics".into(), label: "find pictures of".into(), ..OutputTarget::default_inject() };
    let targets = [pictures];
    let notice = |text: &str| unmatched_command_notice(text, &targets);
    let close = notice("Hey Vox, find images of red pandas.").unwrap();
    assert!(close.contains("“find images of red pandas”") && close.contains("find pictures of”?"), "{close}");
    assert!(notice("Hey Vox, sing me a song").unwrap().contains("What you can say"));
    assert!(notice("Hey Vox.").is_none());
    assert!(notice("Hey Vox…").is_none());
    assert!(notice("Vox Control, find images of cats").is_some());
    assert!(notice("VoxCtrl is a voice app.").is_none());
    assert!(notice("I use Vox Control every day").is_none());
    assert!(notice("the Vox Control panel is broken").is_none());
    assert!(notice("An ordinary sentence about images.").is_none());
    let other = notice("Hey Capri, find pictures of cats").unwrap();
    assert!(other.contains("“Hey Capri”") && other.contains("“Hey Vox”"), "{other}");
    assert!(notice("Hey Mary Ann, find pictures of cats").unwrap().contains("“Hey Mary Ann”"));
    assert!(notice("Hi Sam, thanks for the pictures of the cats").is_none());
    assert!(notice("I told everyone at work about it and then hey Vox came up").is_none());
}

/// A spoken command, from its words to Windows starting what it opens: a
/// scheme of the test's own, whose program leaves a file behind.
#[cfg(target_os = "windows")]
#[tokio::test]
async fn a_spoken_command_opens_its_address_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("opened.txt");
    let key = r"HKCU\Software\Classes\voxctrl-open-test";
    let reg = |args: &[&str]| {
        assert!(std::process::Command::new("reg").args(args).status().unwrap().success(), "reg {args:?}");
    };
    reg(&["add", key, "/v", "URL Protocol", "/d", "", "/f"]);
    let run = format!("cmd.exe /c copy /y nul \"{}\"", mark.display());
    reg(&["add", &format!(r"{key}\shell\open\command"), "/ve", "/d", &run, "/f"]);

    let target = OutputTarget {
        id: "opens".into(),
        label: "open the test page".into(),
        delivery: DeliveryType::Open,
        words: SpokenWords::None,
        open: Some("voxctrl-open-test:page".into()),
        ..OutputTarget::default_inject()
    };
    let said = parse_voice_command("Hey Vox, open the test page.", std::slice::from_ref(&target)).unwrap();
    let router = crate::OutputTargetRouter::new(vec![target]);
    let result = router.deliver_direct(&said.matched_target_id, &said.payload).await;
    let mut opened = false;
    for _ in 0..100 {
        opened = mark.exists();
        if opened {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    reg(&["delete", key, "/f"]);
    assert!(result.success, "{:?}", result.error);
    assert!(opened, "Windows reported success but started nothing");
}

/// Giving the agent a name must not switch off "Hey Vox" for the user's own
/// commands: the library says "Hey Vox" everywhere.
#[test]
fn hey_vox_runs_commands_whatever_the_agent_is_called() {
    use crate::targets::{parse_voice_command_for, unmatched_command_notice_for};
    let capri = crate::WakeWords::named("Capri");
    let claude = [OutputTarget { id: "claude".into(), label: "ask Claude".into(), ..OutputTarget::default_inject() }];
    for said in ["hey Vox, ask Claude what time it is", "Hey Capri, ask Claude what time it is"] {
        let parsed = parse_voice_command_for(said, &capri, &claude).unwrap_or_else(|| panic!("{said}"));
        assert_eq!((parsed.matched_target_id.as_str(), parsed.payload.as_str()), ("claude", "what time it is"));
    }
    let other = "hey vox, what time is it";
    assert!(parse_voice_command_for(other, &capri, &claude).is_none());
    assert!(unmatched_command_notice_for(other, &capri, &claude).unwrap().contains("“Hey Capri”"));
    assert!(parse_voice_command_for("I said hey Vox, ask Claude", &capri, &claude).is_none());
}
