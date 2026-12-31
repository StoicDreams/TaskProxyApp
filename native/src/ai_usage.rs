//! The AI tab's Usage: every plan the AI providers set up run on (`ai_plan_usages`), each with how much of its limits
//! is used and when they start again. Also how a limit is said beside a chat's Send (`ai_chat`).

use crate::widgets::Action;
use fabric_ui::Ui;
use serde_json::Value;

pub const REFRESH: &str = "Refresh";
/// How much of a limit is used before it's coloured as nearly used, and as almost gone.
pub const NEARLY_USED: f64 = 80.0;
const ALMOST_GONE: f64 = 95.0;

/// How often it's read again while it shows.
const EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// What Usage shows.
#[derive(Default)]
pub struct Usage {
    asked: Option<std::time::Instant>,
    asking: bool,
    /// The latest answer, and when it came.
    read: Option<(Result<Value, String>, chrono::DateTime<chrono::FixedOffset>)>,
}

impl Usage {
    pub fn take(&mut self, result: Result<Value, String>) {
        self.asking = false;
        self.read = Some((result, crate::clock::now()));
    }

    /// Draws every plan; true when they're to be read (again).
    pub fn ui(&mut self, ui: &mut Ui) -> bool {
        let when = self.read.as_ref().map(|(_, at)| format!("Read at {}", at.format("%H:%M"))).unwrap_or_else(|| String::from("Reading each plan…"));
        let (_, pressed) = crate::widgets::action_row(ui, |ui| ui.weak(&when), &[Action::icon(REFRESH, "refresh", "secondary").enabled(!self.asking)]);
        let left = self.asked.map(|at| EVERY.saturating_sub(at.elapsed())).unwrap_or_default();
        let ask = !self.asking && (pressed[0].clicked() || left.is_zero());
        if ask {
            (self.asking, self.asked) = (true, Some(std::time::Instant::now()));
        }
        ui.ctx().request_repaint_after(if left.is_zero() { EVERY } else { left }.as_secs_f64());
        ui.add_space(crate::layout::ROW_GAP);
        let height = ui.available_height();
        ui.scroll_area("ai-usage", height, |ui| match &self.read {
            None => {}
            Some((Err(err), _)) => {
                crate::widgets::alert(ui, &format!("The plans can't be read: {err}"), "danger", false);
            }
            Some((Ok(read), _)) => {
                let plans = read["plans"].as_array().map(Vec::as_slice).unwrap_or_default();
                if plans.is_empty() {
                    crate::layout::empty_state(ui, "No AI plans connected", "Usage shows how much of each plan your AI providers run on is used, such as a Claude plan through Claude Code or a ChatGPT plan through Codex. Add one in Settings' AI tab. Providers with an API key or on your own computer have no plan to show.", None);
                }
                for (n, plan) in plans.iter().enumerate() {
                    ui.push_id(("plan", n), |ui| plan_ui(ui, plan));
                    ui.add_space(crate::layout::ROW_GAP);
                }
            }
        });
        ask
    }
}

/// One plan: its name, the providers on it, and each limit with a bar.
fn plan_ui(ui: &mut Ui, plan: &Value) {
    let names = plan["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    let accent = crate::widgets::color(ui, "info");
    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, accent, |ui| {
        match plan["usage"]["plan"].as_str() {
            Some(title) => {
                crate::widgets::strong(ui, title);
                ui.weak(&format!("Used by {names}"));
            }
            None => {
                crate::widgets::strong(ui, &names);
            }
        }
        if let Some(err) = plan["error"].as_str() {
            crate::widgets::alert(ui, &format!("How much is used can't be read: {err}"), "warning", false);
        } else if plan["unsaid"] == true {
            ui.wrapped_label("Its command doesn't tell Task Proxy how much of the plan is used. Its own website does.");
        } else if plan["usage"].is_null() {
            ui.wrapped_label("It has no plan limits to show, such as when it's signed in with an API key.");
        }
        if let Some(at) = plan["usage"]["asOf"].as_i64().and_then(chrono::DateTime::from_timestamp_millis) {
            ui.wrapped_label(&format!("As read at {}: it couldn't be read again just now.", crate::clock::local(&at).format("%Y-%m-%d %H:%M")));
        }
        for (n, limit) in limits(&plan["usage"]).into_iter().enumerate() {
            ui.push_id(("limit", n), |ui| {
                ui.add_space(crate::layout::ROW_GAP);
                ui.wrapped_label(&limit.full);
                let theme = if limit.used >= ALMOST_GONE { "danger" } else if limit.used >= NEARLY_USED { "warning" } else { "success" };
                crate::widgets::progress_bar(ui, (limit.used / 100.0) as f32, &limit.name, theme);
            });
        }
    });
}

/// One of a plan's limits, in words: in brief (`Week: 97% used`), as said beside Send where there's room (when it starts
/// again too once it's nearly used), and in full.
#[derive(Debug, PartialEq)]
pub struct Said {
    pub name: String,
    pub used: f64,
    pub brief: String,
    pub short: String,
    pub full: String,
}

/// Each limit of a plan's `usage`.
pub fn limits(usage: &Value) -> Vec<Said> {
    let limits = usage["limits"].as_array().map(Vec::as_slice).unwrap_or_default();
    limits
        .iter()
        .filter_map(|limit| {
            let (name, used) = (limit["name"].as_str()?.to_string(), limit["used"].as_f64()?);
            let said = format!("{name}: {used:.0}% used");
            let resets = limit["resets"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|at| resets(crate::clock::local(&at), crate::clock::now()));
            let full = resets.map_or_else(|| said.clone(), |resets| format!("{said}, {resets}"));
            Some(Said { short: if used >= NEARLY_USED { full.clone() } else { said.clone() }, brief: said, name, used, full })
        })
        .collect()
}

/// When a limit starts again, as people read it now: today's time, a day this week, or a date.
fn resets(at: chrono::DateTime<chrono::FixedOffset>, now: chrono::DateTime<chrono::FixedOffset>) -> String {
    let days = (at.date_naive() - now.date_naive()).num_days();
    format!("resets {}", at.format(if days == 0 { "%H:%M" } else if (1..7).contains(&days) { "%a %H:%M" } else { "%Y-%m-%d %H:%M" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use serde_json::json;

    #[test]
    fn when_a_limit_starts_again_is_said_as_people_read_it() {
        let at = |t: &str| chrono::DateTime::parse_from_rfc3339(t).unwrap();
        let now = at("2026-12-30T16:00:00-06:00");
        assert_eq!(resets(at("2026-12-30T19:39:00-06:00"), now), "resets 19:39");
        assert_eq!(resets(at("2026-12-31T17:00:00-06:00"), now), "resets Thu 17:00");
        assert_eq!(resets(at("2027-01-06T17:00:00-06:00"), now), "resets 2027-01-06 17:00");
    }

    /// Each plan shows with its providers and its limits' bars, or what there is to say in their place; nothing read is
    /// asked for once, and again by Refresh.
    #[test]
    fn every_plan_shows_its_limits_or_why_it_has_none() {
        let usage = std::rc::Rc::new(std::cell::RefCell::new(Usage::default()));
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let (drawn, count) = (usage.clone(), asked.clone());
        let mut h = Harness::new(move |ui| {
            if drawn.borrow_mut().ui(ui) {
                count.set(count.get() + 1);
            }
        });
        h.set_size(vec2(500.0, 900.0)).steps(3);
        assert_eq!(asked.get(), 1);
        usage.borrow_mut().take(Ok(json!({ "plans": [
            { "names": ["Claude Code", "Work"], "usage": { "plan": "Claude Max", "asOf": 1798680000000i64, "limits": [{ "name": "5 hours", "used": 2.0, "resets": null }, { "name": "Week", "used": 97.0, "resets": null }] } },
            { "names": ["GPT"], "error": "not signed in" },
            { "names": ["Copilot"], "unsaid": true },
            { "names": ["Keyed"], "usage": null }
        ] })));
        h.steps(2);
        let text = h.tree().dump();
        for said in ["Claude Max", "Used by Claude Code, Work", "5 hours: 2% used", "Week: 97% used", "not signed in", "doesn't tell Task Proxy", "no plan limits to show", "couldn't be read again just now"] {
            assert!(text.contains(said), "{said}: {text}");
        }
        assert_eq!(h.get(Role::ProgressIndicator, "Week").value.as_deref(), Some("97%"));
        h.click(Role::Button, REFRESH).step();
        assert_eq!(asked.get(), 2);
        usage.borrow_mut().take(Ok(json!({ "plans": [] })));
        h.steps(2);
        assert!(h.tree().dump().contains("No AI plans connected"));
    }
}
