//! When Claude Code's sign-in ends, as it says itself (`claude auth status --json`), so the app can warn before it
//! does: using Claude Code doesn't extend it, and only a person can sign in again.

use super::*;
use serde_json::json;

/// How long it may take to say.
const WAIT: Duration = Duration::from_secs(20);

/// Whether the Claude Code an AI provider runs is signed in, and when that ends (`ends`, in milliseconds, null when it
/// doesn't say, as with an API key); null with no provider that runs it, or when it can't say, as an older one can't.
pub(crate) async fn ai_claude_login(app: &AppCtx) -> Result<Value, String> {
    let Some(provider) = load_store(app).await?.providers.into_iter().find(|p| p.kind == ProviderKind::Command && claude_code::is_claude_code(&p.command)) else {
        return Ok(Value::Null);
    };
    let os = Reach(Some(app.clone())).os();
    let line = status_command(&provider.command);
    let ran = task::spawn_blocking(move || {
        let spec = crate::services::script_shell::command(os.as_ref(), &line)?;
        os.run(&spec.tree(), Some(WAIT)).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())??;
    // (Signed out, it says so and fails)
    Ok(said(&String::from_utf8_lossy(&ran.stdout)))
}

/// The command that says whether the program of a provider's `command` is signed in.
fn status_command(command: &str) -> String {
    format!("{} auth status --json", command.split_whitespace().next().unwrap_or("claude"))
}

/// What `claude auth status --json` printed, as `ai_claude_login` answers. Nothing else it says, such as whose account
/// it is, is kept.
fn said(printed: &str) -> Value {
    let Ok(status) = serde_json::from_str::<Value>(printed.trim()) else { return Value::Null };
    let Some(signed_in) = status["loggedIn"].as_bool() else { return Value::Null };
    json!({ "signedIn": signed_in, "ends": millis(&status["loginExpiresAt"]) })
}

/// A time given as text or as a number of seconds or milliseconds, in milliseconds.
fn millis(at: &Value) -> Option<i64> {
    match at {
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text).ok().map(|t| t.timestamp_millis()),
        _ => at.as_f64().filter(|n| *n > 0.0).map(|n| if n < 1e11 { (n * 1000.0) as i64 } else { n as i64 }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_ins_end_is_read_however_its_time_is_written_and_nothing_else_is_kept() {
        let ends = 1_798_761_600_000_i64;
        for at in [json!("2027-01-01T00:00:00Z"), json!(ends), json!(ends / 1000)] {
            let printed = json!({ "loggedIn": true, "email": "sam@example.com", "loginExpiresAt": at }).to_string();
            assert_eq!(said(&printed), json!({ "signedIn": true, "ends": ends }));
        }
        assert_eq!(said(r#"{"loggedIn":false,"loginExpiresAt":null}"#), json!({ "signedIn": false, "ends": null }));
        assert_eq!(said("error: unknown command 'auth'"), Value::Null);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn claude_code_is_asked_only_when_a_provider_runs_it() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.pwsh(|mut call| {
            call.print(r#"{"loggedIn":false,"loginExpiresAt":null}"#);
            1
        });
        assert_eq!(ai_claude_login(&app).await.unwrap(), Value::Null);
        assert!(played.calls_of("pwsh").iter().all(|c| c.args == ["-v"]));
        let provider = ProviderUpdate { name: "Claude Code".into(), kind: ProviderKind::Command, command: claude_command(true), models: Some(vec![AiModel { id: "opus".into(), name: String::new() }]), ..Default::default() };
        ai_save_settings(app.clone(), SettingsUpdate { providers: vec![provider] }).await.unwrap();
        assert_eq!(ai_claude_login(&app).await.unwrap(), json!({ "signedIn": false, "ends": null }));
        assert_eq!(played.calls_of("pwsh").last().unwrap().arg_after("-Command"), Some("claude auth status --json"));
    }
}
