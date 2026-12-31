//! How much of a plan is used: the limits of the Claude or ChatGPT plan a chat's model runs on, as Claude Code
//! (`get_usage`) and Codex (its app server's `account/rateLimits/read`) say them, each a share used and when it starts
//! again. No model is asked, so asking uses none of the plan. Any other provider, and either signed in with an API key,
//! has no plan to show.

use super::*;
use serde_json::json;
use tokio::io::AsyncBufReadExt;

/// How long an answer is shown again before it's asked for anew: a chat open on two screens asks once.
const FRESH: Duration = Duration::from_secs(2);
/// How long either is given to answer.
const WAIT: Duration = Duration::from_secs(30);

/// One of a plan's limits: over what time, how much of it is used, and when it starts again (ms).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limit {
    pub name: String,
    pub used: f64,
    pub resets: Option<i64>,
}

/// A plan as its provider names it, and its limits.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanUsage {
    pub plan: String,
    pub limits: Vec<Limit>,
    /// When it was read (ms), for limits said earlier that its provider couldn't say again just now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<i64>,
}

/// The latest answers, by the program asked (one sign-in, however many providers run it): each held while it's asked
/// for, so it's asked for once.
#[derive(Default)]
pub struct PlanAnswers(Mutex<HashMap<String, Arc<Kept>>>);
type Kept = tokio::sync::Mutex<Answers>;

#[derive(Default)]
struct Answers {
    latest: Option<(std::time::Instant, Result<Value, String>)>,
    /// Claude Code's last answer with limits in it, and when it came (ms).
    said: Option<(i64, Value)>,
}

/// Where an answer given again says when it was read.
const AS_OF: &str = "taskProxyAsOf";

/// Claude Code's `answer`, or, when it has a plan but couldn't get its limits (which it answers now and then, with
/// `rate_limits` null), the last ones it `said` for that plan that haven't started again since.
fn claude_said(answer: Value, said: &mut Option<(i64, Value)>, now: i64) -> Result<Value, String> {
    if answer["rate_limits_available"] == false {
        *said = None;
        return Ok(answer);
    }
    if !answer["rate_limits"].is_null() {
        *said = Some((now, answer.clone()));
        return Ok(answer);
    }
    let again = said.as_ref().filter(|(_, last)| last["subscription_type"] == answer["subscription_type"]).and_then(|(at, last)| {
        let mut last = last.clone();
        last["rate_limits"].as_object_mut()?.retain(|_, limit| limit["utilization"].is_number() && resets_at(limit).is_none_or(|resets| resets > now));
        last[AS_OF] = json!(at);
        of_claude(&last, None).is_some_and(|u| !u.limits.is_empty()).then_some(last)
    });
    again.ok_or_else(|| String::from("Claude Code couldn't get the plan's limits just now. Try again in a minute."))
}

/// When one of Claude's limits starts again (ms).
fn resets_at(limit: &Value) -> Option<i64> {
    limit["resets_at"].as_str().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).map(|at| at.timestamp_millis())
}

/// What a command provider's command runs, by its program: one whose plan can be read, one with a plan it says nothing
/// of, or none.
#[derive(Clone, Copy, PartialEq)]
enum Plans {
    Claude,
    Codex,
    Unsaid,
}

/// The first word of a command, and that program's name.
fn program(command: &str) -> (&str, String) {
    let word = command.split_whitespace().next().unwrap_or_default();
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
    (word, name.trim_end_matches(".exe").trim_end_matches(".cmd").to_string())
}

fn plans_of(provider: &StoredProvider) -> Option<Plans> {
    if provider.kind != ProviderKind::Command {
        return None;
    }
    if claude_code::is_claude_code(&provider.command) {
        return Some(Plans::Claude);
    }
    match program(&provider.command).1.as_str() {
        "codex" if provider.command.split_whitespace().nth(1) == Some("exec") => Some(Plans::Codex),
        // (GitHub Copilot, Cursor and Qwen Code, as Settings sets them up)
        "copilot" | "agent" | "qwen" => Some(Plans::Unsaid),
        _ => None,
    }
}

/// What the program of a provider that runs on `plans` says of its plan now.
async fn answer_of(app: &AppCtx, provider: &StoredProvider, plans: Plans) -> Result<Value, String> {
    let provider = StoredProvider { reach: Reach(Some(app.clone())), ..provider.clone() };
    let kept = {
        let mut all = app.state::<PlanAnswers>().0.lock().map_err(|e| e.to_string())?;
        all.entry(program(&provider.command).0.to_string()).or_default().clone()
    };
    let mut kept = kept.lock().await;
    if let Some((_, answer)) = kept.latest.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
        return answer.clone();
    }
    let asked = async { if plans == Plans::Claude { claude_code::usage(&provider).await } else { codex(&provider).await } };
    let answer = tokio::time::timeout(WAIT, asked).await.unwrap_or_else(|_| Err(format!("{} didn't say how much of the plan is used.", provider.name)));
    let answer = if plans == Plans::Claude { answer.and_then(|a| claude_said(a, &mut kept.said, crate::clock::now().timestamp_millis())) } else { answer };
    kept.latest = Some((std::time::Instant::now(), answer.clone()));
    answer
}

/// The limits of the plan `model` of a provider runs on, or null when it runs on none that says.
pub(crate) async fn ai_plan_usage(app: &AppCtx, provider_id: &str, model: &str) -> Result<Value, String> {
    let provider = provider(app, provider_id).await?;
    let Some(plans) = plans_of(&provider).filter(|p| *p != Plans::Unsaid) else { return Ok(Value::Null) };
    let answer = answer_of(app, &provider, plans).await?;
    let usage = if plans == Plans::Claude { of_claude(&answer, Some(model)) } else { of_codex(&answer, model) };
    serde_json::to_value(usage.filter(|u| !u.limits.is_empty())).map_err(|e| e.to_string())
}

/// Every plan the AI providers set up run on, each once with the providers on it (`names`) and all its limits
/// (`usage`, null when it's signed in with no plan), why they couldn't be read (`error`), or that it doesn't say
/// (`unsaid`).
pub(crate) async fn ai_plan_usages(app: &AppCtx) -> Result<Value, String> {
    let mut on: Vec<(Plans, StoredProvider, Vec<String>)> = Vec::new();
    for provider in load_store(app).await?.providers {
        let Some(plans) = plans_of(&provider) else { continue };
        match on.iter_mut().find(|(_, p, _)| program(&p.command).0 == program(&provider.command).0) {
            Some((_, _, names)) => names.push(provider.name.clone()),
            None => {
                let names = vec![provider.name.clone()];
                on.push((plans, provider, names));
            }
        }
    }
    let read = on.iter().map(|(plans, provider, names)| async move {
        if *plans == Plans::Unsaid {
            return json!({ "names": names, "unsaid": true });
        }
        match answer_of(app, provider, *plans).await {
            Ok(answer) => {
                let usage = if *plans == Plans::Claude { of_claude(&answer, None) } else { all_of_codex(&answer) };
                json!({ "names": names, "usage": usage.filter(|u| !u.limits.is_empty()) })
            }
            Err(err) => json!({ "names": names, "error": err }),
        }
    });
    Ok(json!({ "plans": futures_util::future::join_all(read).await }))
}

/// Ends the process it started, and what that started, once it's answered or given up on.
struct Ended(Box<dyn crate::os::Process>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.end_tree();
    }
}

/// What Codex's app server answers of the account's limits.
async fn codex(provider: &StoredProvider) -> Result<Value, String> {
    let os = provider.reach.os();
    let program = provider.command.split_whitespace().next().unwrap_or("codex").to_string();
    let looking = os.clone();
    let spec = task::spawn_blocking(move || crate::services::script_shell::command(looking.as_ref(), &format!("{program} app-server"))).await.map_err(|err| err.to_string())??;
    let started = os.start(&spec.piped_in().piped_out().tree()).map_err(|err| format!("{} could not start: {err}", provider.name))?;
    let _ended = Ended(started.process);
    let ended = || format!("{} ended without saying how much of the plan is used.", provider.name);
    let mut stdin = started.stdin.ok_or_else(ended)?;
    let mut lines = tokio::io::BufReader::new(started.stdout.ok_or_else(ended)?).lines();
    let client = json!({ "name": "task-proxy", "title": "Task Proxy", "version": env!("CARGO_PKG_VERSION") });
    for message in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": client } }),
        json!({ "jsonrpc": "2.0", "method": "initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "account/rateLimits/read" }),
    ] {
        stdin.write_all(format!("{message}\n").as_bytes()).await.map_err(|_| ended())?;
    }
    stdin.flush().await.map_err(|_| ended())?;
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        if message["id"] == 2 {
            return match message.pointer("/error/message").and_then(Value::as_str) {
                Some(err) => Err(err.to_string()),
                None => Ok(message["result"].clone()),
            };
        }
    }
    Err(ended())
}

/// A limit's time in words: `5 hours`, `Week`.
fn over(minutes: u64) -> String {
    let of = |n: u64, one: &str| if n == 1 { one.to_string() } else { format!("{n} {}s", one.to_lowercase()) };
    match minutes {
        0 => String::from("Limit"),
        m if m % 10_080 == 0 => of(m / 10_080, "Week"),
        m if m % 1440 == 0 => of(m / 1440, "Day"),
        m if m % 60 == 0 => of(m / 60, "Hour"),
        m => of(m, "Minute"),
    }
}

/// `text` with its first letter a capital, and the rest as words (`self_serve` is `Self serve`).
fn titled(text: &str) -> String {
    let words = text.replace('_', " ");
    let mut letters = words.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Codex's limits in one of its answer's snapshots.
fn codex_limits(snapshot: &Value) -> Vec<Limit> {
    ["primary", "secondary"]
        .iter()
        .map(|k| &snapshot[k])
        .filter_map(|l| Some(Limit { name: over(l["windowDurationMins"].as_u64().unwrap_or(0)), used: l["usedPercent"].as_f64()?, resets: l["resetsAt"].as_i64().and_then(|s| s.checked_mul(1000)) }))
        .collect()
}

/// The ChatGPT plan's name.
fn codex_plan(answer: &Value) -> String {
    answer["rateLimits"]["planType"].as_str().filter(|p| *p != "unknown").map(|p| format!("ChatGPT {}", titled(p))).unwrap_or_else(|| String::from("ChatGPT"))
}

/// Every limit of the plan: its own, then those Codex keeps for some models, named for them.
fn all_of_codex(answer: &Value) -> Option<PlanUsage> {
    let main = &answer["rateLimits"];
    let mut limits = codex_limits(main);
    for (id, own) in answer["rateLimitsByLimitId"].as_object().into_iter().flatten().filter(|(id, _)| main["limitId"].as_str() != Some(id.as_str())) {
        let of = own["limitName"].as_str().or_else(|| own["normalModelSlug"].as_str()).unwrap_or(id);
        limits.extend(codex_limits(own).into_iter().map(|l| Limit { name: format!("{}, {of}", l.name), ..l }));
    }
    Some(PlanUsage { plan: codex_plan(answer), limits, as_of: None })
}

/// The plan's limits `model` counts toward: its own when Codex names some for it, else the plan's.
fn of_codex(answer: &Value, model: &str) -> Option<PlanUsage> {
    let own = answer["rateLimitsByLimitId"].as_object().into_iter().flatten().map(|(_, l)| l).find(|l| ["normalModelSlug", "limitId", "limitName"].iter().any(|k| l[k].as_str().is_some_and(|m| m.eq_ignore_ascii_case(model))));
    Some(PlanUsage { plan: codex_plan(answer), limits: codex_limits(own.unwrap_or(&answer["rateLimits"])), as_of: None })
}

/// The plan's limits `model` counts toward: the 5 hours', the week's, and the week's of its own kind of model (with no
/// `model`, of each kind).
fn of_claude(answer: &Value, model: Option<&str>) -> Option<PlanUsage> {
    if answer["rate_limits_available"] == false {
        return None;
    }
    let model = model.map(str::to_lowercase);
    let own = ["opus", "sonnet"].into_iter().filter(|kind| model.as_ref().is_none_or(|m| m.contains(kind)));
    let mut kinds = vec![(String::from("five_hour"), String::from("5 hours")), (String::from("seven_day"), String::from("Week"))];
    kinds.extend(own.map(|kind| (format!("seven_day_{kind}"), format!("Week, {}", titled(kind)))));
    let limits = kinds
        .into_iter()
        .filter_map(|(key, name)| {
            let limit = &answer["rate_limits"][key.as_str()];
            Some(Limit { name, used: limit["utilization"].as_f64()?, resets: resets_at(limit) })
        })
        .collect();
    let plan = answer["subscription_type"].as_str().map(|p| format!("Claude {}", titled(p))).unwrap_or_else(|| String::from("Claude"));
    Some(PlanUsage { plan, limits, as_of: answer[AS_OF].as_i64() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn saved(app: &AppCtx, kind: ProviderKind, command: &str) -> String {
        let provider = ProviderUpdate { name: "Mine".into(), kind, command: command.into(), base_url: if kind == ProviderKind::Command { String::new() } else { "https://example.com/v1".into() }, models: Some(vec![AiModel { id: "opus".into(), name: String::new() }]), ..Default::default() };
        ai_save_settings(app.clone(), SettingsUpdate { providers: vec![provider] }).await.unwrap().providers[0].id.clone()
    }

    /// Codex is asked by its app server, once for two askers at a time, and the limits come back in words.
    #[tokio::test(flavor = "multi_thread")]
    async fn codex_says_how_much_of_the_chatgpt_plan_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let runs = Arc::new(AtomicUsize::new(0));
        let ran = runs.clone();
        crate::os::play(&app).pwsh(move |mut call| {
            assert_eq!(call.arg_after("-Command"), Some("codex app-server"));
            ran.fetch_add(1, Ordering::SeqCst);
            while let Some(line) = call.read_line() {
                let message: Value = serde_json::from_str(&line).unwrap();
                if message["method"] == "account/rateLimits/read" {
                    call.print("a word that isn't an answer\n");
                    let limits = json!({ "limitId": "codex", "primary": { "usedPercent": 16, "windowDurationMins": 300, "resetsAt": 1798681190 }, "secondary": { "usedPercent": 3, "windowDurationMins": 10080, "resetsAt": null }, "planType": "plus" });
                    call.print(&format!("{}\n", json!({ "id": 2, "result": { "rateLimits": limits } })));
                }
            }
            0
        });
        let id = saved(&app, ProviderKind::Command, "codex exec --sandbox read-only -m {model} -").await;
        let (one, two) = tokio::join!(ai_plan_usage(&app, &id, "opus"), ai_plan_usage(&app, &id, "opus"));
        assert_eq!(one.unwrap(), json!({ "plan": "ChatGPT Plus", "limits": [{ "name": "5 hours", "used": 16.0, "resets": 1798681190000i64 }, { "name": "Week", "used": 3.0, "resets": null }] }));
        assert!(two.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    /// Claude Code is asked in its own session, with no message sent to a model.
    #[tokio::test(flavor = "multi_thread")]
    async fn claude_code_says_how_much_of_the_claude_plan_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        crate::os::play(&app).pwsh(|mut call| {
            while let Some(line) = call.read_line() {
                let message: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(message["type"], "control_request", "no model is asked");
                let answer = if message["request"]["subtype"] == "get_usage" {
                    let limit = |used: u32| json!({ "utilization": used, "resets_at": "2026-12-31T01:20:00+00:00" });
                    json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": { "five_hour": limit(2), "seven_day": limit(97), "seven_day_opus": limit(40), "seven_day_sonnet": limit(5) } })
                } else {
                    json!({ "models": [] })
                };
                call.print(&format!("{}\n", json!({ "type": "control_response", "response": { "subtype": "success", "request_id": message["request_id"], "response": answer } })));
            }
            0
        });
        let id = saved(&app, ProviderKind::Command, &claude_command(true)).await;
        let usage = ai_plan_usage(&app, &id, "opus").await.unwrap();
        let said: Vec<(&str, f64)> = usage["limits"].as_array().unwrap().iter().map(|l| (l["name"].as_str().unwrap(), l["used"].as_f64().unwrap())).collect();
        assert_eq!((usage["plan"].as_str(), said), (Some("Claude Max"), vec![("5 hours", 2.0), ("Week", 97.0), ("Week, Opus", 40.0)]));
        assert_eq!(usage["limits"][0]["resets"], 1798680000000i64);
    }

    /// Claude Code with a plan whose limits it couldn't get isn't one with no plan: that's an error, or what it last
    /// said, with when, but for a limit that has started again since.
    #[tokio::test(flavor = "multi_thread")]
    async fn limits_claude_code_cant_get_now_are_not_no_plan() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        crate::os::play(&app).pwsh(|mut call| {
            while let Some(line) = call.read_line() {
                let message: Value = serde_json::from_str(&line).unwrap();
                let answer = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": null });
                call.print(&format!("{}\n", json!({ "type": "control_response", "response": { "subtype": "success", "request_id": message["request_id"], "response": answer } })));
            }
            0
        });
        let id = saved(&app, ProviderKind::Command, &claude_command(true)).await;
        assert!(ai_plan_usage(&app, &id, "opus").await.unwrap_err().contains("couldn't get the plan's limits"));
        let plans = ai_plan_usages(&app).await.unwrap();
        assert!(plans["plans"][0]["error"].is_string() && plans["plans"][0]["usage"].is_null(), "{plans}");

        let now = resets_at(&json!({ "resets_at": "2026-12-31T01:00:00Z" })).unwrap();
        let limit = |used: u32, at: &str| json!({ "utilization": used, "resets_at": at });
        let good = json!({ "subscription_type": "max", "rate_limits": { "five_hour": limit(3, "2026-12-31T00:30:00Z"), "seven_day": limit(98, "2026-12-31T23:00:00Z") } });
        let gone = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": null });
        let mut said = None;
        assert_eq!(claude_said(good.clone(), &mut said, now - 9).unwrap(), good);
        let again = of_claude(&claude_said(gone.clone(), &mut said, now).unwrap(), None).unwrap();
        assert_eq!((again.limits.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), again.as_of), (vec!["Week"], Some(now - 9)));
        assert!(claude_said(gone.clone(), &mut said, now + 86_400_000).is_err(), "both have started again");
        let mut other = gone.clone();
        other["subscription_type"] = json!("pro");
        assert!(claude_said(other, &mut said, now).is_err(), "another plan's");
        assert!(claude_said(json!({ "rate_limits_available": false }), &mut said, now).is_ok());
        assert!(claude_said(gone, &mut said, now).is_err(), "signed in with no plan since");
    }

    /// A provider with no plan has none to show, and none of its commands is run.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_provider_without_a_plan_has_nothing_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        for (kind, command) in [(ProviderKind::Command, "llm -m {model}"), (ProviderKind::OpenAi, "")] {
            let id = saved(&app, kind, command).await;
            assert_eq!(ai_plan_usage(&app, &id, "opus").await.unwrap(), Value::Null);
        }
        assert!(played.calls().is_empty());
        assert_eq!(of_claude(&json!({ "rate_limits_available": false }), None), None, "signed in with an API key");
    }

    /// Every plan is listed once with the providers on it, one failing beside those that answer; providers with no plan
    /// aren't.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_plan_is_listed_once_with_its_providers() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        crate::os::play(&app).pwsh(|mut call| {
            let codex = call.arg_after("-Command").is_some_and(|c| c.contains("app-server"));
            while let Some(line) = call.read_line() {
                let message: Value = serde_json::from_str(&line).unwrap();
                if codex && message["id"] == 2 {
                    call.print("{\"id\":2,\"error\":{\"message\":\"not signed in\"}}\n");
                } else if !codex {
                    let answer = json!({ "subscription_type": "max", "rate_limits": { "seven_day_opus": { "utilization": 1 }, "seven_day_sonnet": { "utilization": 2 } } });
                    call.print(&format!("{}\n", json!({ "type": "control_response", "response": { "subtype": "success", "request_id": message["request_id"], "response": answer } })));
                }
            }
            0
        });
        let command = |name: &str, command: &str| ProviderUpdate { name: name.into(), kind: ProviderKind::Command, command: command.into(), models: Some(vec![AiModel { id: "m".into(), name: String::new() }]), ..Default::default() };
        let providers = vec![command("Claude", &claude_command(true)), command("GPT", "codex exec -m {model} -"), command("Claude, reads nothing", &claude_command(false)), command("Copilot", "copilot -s --model {model}"), command("Other", "llm")];
        ai_save_settings(app.clone(), SettingsUpdate { providers }).await.unwrap();
        let found = ai_plan_usages(&app).await.unwrap();
        let plans = found["plans"].as_array().unwrap();
        assert_eq!(plans.len(), 3, "{found}");
        assert_eq!((&plans[0]["names"], &plans[0]["usage"]["plan"], plans[0]["usage"]["limits"].as_array().map(Vec::len)), (&json!(["Claude", "Claude, reads nothing"]), &json!("Claude Max"), Some(2)));
        assert_eq!(plans[1], json!({ "names": ["GPT"], "error": "not signed in" }));
        assert_eq!(plans[2], json!({ "names": ["Copilot"], "unsaid": true }));
    }

    #[test]
    fn a_models_own_limits_come_before_the_plans_and_times_are_said_in_words() {
        let limits = |used: u32| json!({ "primary": { "usedPercent": used, "windowDurationMins": 1440 }, "planType": "pro" });
        let mut own = limits(70);
        own["normalModelSlug"] = json!("gpt-6.2-astra");
        let answer = json!({ "rateLimits": limits(10), "rateLimitsByLimitId": { "astra": own } });
        assert_eq!(of_codex(&answer, "gpt-6.2-astra").unwrap().limits[0].used, 70.0);
        assert_eq!(of_codex(&answer, "gpt-6.2-sol").unwrap().limits[0].used, 10.0);
        assert_eq!([300, 60, 1440, 10_080, 20_160, 90].map(over), ["5 hours", "Hour", "Day", "Week", "2 weeks", "90 minutes"].map(String::from));
        let all: Vec<String> = all_of_codex(&answer).unwrap().limits.into_iter().map(|l| l.name).collect();
        assert_eq!(all, ["Day", "Day, gpt-6.2-astra"]);
        assert_eq!((program("codex exec -m x").1.as_str(), program(r"C:\\bin\\Codex.exe exec").1.as_str(), program("mycodex exec").1.as_str()), ("codex", "codex", "mycodex"));
    }
}
