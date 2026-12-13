//! Moving a project's Feature Ideas, Tasks and Review pages over to items (`taskproxy_items::import_pages`): a preview
//! of the items the chosen pages hold, with AI (the `tasks` integration, when it's on) suggesting which problem each
//! solution answers, then the items the person checked saved. The pages are kept.

use super::{FieldArg, Scope, brief, now, plain, with_store};
use crate::prelude::*;
use serde_json::json;
use std::collections::BTreeMap;
use taskproxy_items::{Item, Kind, import_pages, key_between};

/// The pages chosen for each part of the import, by route (`/` and the page's id).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportPages {
    pub feature_ideas: Option<String>,
    pub tasks: Option<String>,
    pub review: Option<String>,
}

/// A page's text by its route, from the project's `.taskproxy/pages/`: "" for none chosen.
fn page_text(root: &Path, route: Option<&str>) -> Result<String, String> {
    let Some(route) = route.map(str::trim).filter(|r| !r.is_empty()) else { return Ok(String::new()) };
    let id = route.trim_start_matches('/');
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("{route} isn't one of the project's pages."));
    }
    let file = root.join(".taskproxy/pages").join(format!("{id}.md"));
    // (`.taskproxy`, its pages folder or the page itself may be a link a repository brought, leading out of the project)
    crate::common::ensure_inside_root(root, &file).map_err(|_| format!("The page {route} leads outside the project, so it isn't read."))?;
    std::fs::read_to_string(file).map_err(|err| format!("The page {route} can't be read: {err}"))
}

/// The first `most` characters of `text`, on one line.
fn short(text: &str, most: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most { line } else { line.chars().take(most).collect::<String>() + "…" }
}

/// What AI is sent: the problems (imported and already kept) and the solutions, each by id, name and the start of
/// its summary.
pub(crate) fn ai_context(problems: &[(String, String, String)], solutions: &[(String, String, String)]) -> String {
    let list = |items: &[(String, String, String)]| items.iter().map(|(id, name, summary)| format!("- {id}: {name}. {}", short(summary, 240))).collect::<Vec<_>>().join("\n");
    format!("Problems:\n{}\n\nSolutions:\n{}", list(problems), list(solutions))
}

/// Reads AI's answer: a JSON object of solution id to problem id (or null), kept only where both are listed.
pub(crate) fn read_suggestions(answer: &str, problems: &[String], solutions: &[String]) -> BTreeMap<String, String> {
    let (Some(start), Some(end)) = (answer.find('{'), answer.rfind('}')) else { return BTreeMap::new() };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&answer[start..=end.max(start)]) else { return BTreeMap::new() };
    map.into_iter()
        .filter_map(|(solution, problem)| Some((solution, problem.as_str()?.to_string())))
        .filter(|(solution, problem)| solutions.contains(solution) && problems.contains(problem))
        .collect()
}

/// The items the chosen pages hold, not saved: `{items, problems: [{id, name, ownTag, kept}], suggestions: {solution
/// id: problem id}, ai: "used" | "off" | why it failed}`. Problems already kept in the project are offered too.
pub async fn tasks_import_preview(app: &AppCtx, pages: ImportPages) -> Result<Value, String> {
    let root = super::open_root(app)?;
    let texts = [pages.feature_ideas.as_deref(), pages.tasks.as_deref(), pages.review.as_deref()].map(|route| page_text(&root, route));
    let [feature_ideas, tasks, review] = texts;
    let items = import_pages(&feature_ideas?, &tasks?, &review?, &now());
    let kept: Vec<(String, String, String)> = with_store(app, Scope::Project, |store| {
        Ok(store.of_kind(Kind::Problem).into_iter().map(|p| (p.id.clone(), p.name.clone(), p.field("Summary").unwrap_or_default().to_string())).collect())
    })?;
    let summary = |i: &Item| i.field("Summary").unwrap_or_default().to_string();
    let mut problems: Vec<(String, String, String)> = items.iter().filter(|i| i.kind == Kind::Problem).map(|i| (i.id.clone(), i.name.clone(), summary(i))).collect();
    let imported = problems.len();
    problems.extend(kept.iter().cloned());
    let solutions: Vec<(String, String, String)> = items.iter().filter(|i| i.kind == Kind::Solution).map(|i| (i.id.clone(), i.name.clone(), summary(i))).collect();
    let (suggestions, ai) = if solutions.is_empty() || problems.is_empty() {
        (BTreeMap::new(), String::from("nothing to link"))
    } else if !crate::shell_view::ai_is_on(app, "tasks") {
        (BTreeMap::new(), String::from("off"))
    } else {
        let request = "Choose the problem each solution answers.";
        match crate::services::ai::integration_write(app, "tasks", request, &ai_context(&problems, &solutions)).await {
            Ok(answer) => {
                let ids = |list: &[(String, String, String)]| list.iter().map(|(id, _, _)| id.clone()).collect::<Vec<_>>();
                (read_suggestions(&answer, &ids(&problems), &ids(&solutions)), String::from("used"))
            }
            Err(err) => (BTreeMap::new(), err),
        }
    };
    let offered: Vec<Value> = problems
        .iter()
        .enumerate()
        .map(|(at, (id, name, _))| json!({ "id": id, "name": name, "ownTag": taskproxy_items::own_tag(Kind::Problem, name), "kept": at >= imported }))
        .collect();
    Ok(json!({ "items": items.iter().map(plain).collect::<Vec<_>>(), "problems": offered, "suggestions": suggestions, "ai": ai }))
}

/// An item of the preview the person checked, as the window sends it back (its tags with the problem chosen).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportItem {
    pub kind: String,
    pub name: String,
    pub tags: Vec<String>,
    pub fields: Vec<FieldArg>,
}

/// Saves the items checked in the preview, each new and last in order, in the order given. The items saved.
pub async fn tasks_import(app: &AppCtx, items: Vec<ImportItem>, from_browser: bool) -> Result<Value, String> {
    let saved = with_store(app, Scope::Project, |store| {
        // Every item is made first, so a solution may link to a problem imported with it, and nothing is saved when
        // one would be left without a problem or feature.
        let mut made: Vec<Item> = Vec::new();
        for import in &items {
            let kind = Kind::from_name(&import.kind).filter(|k| *k != Kind::Story).ok_or_else(|| format!("There's no kind of item '{}' to import.", import.kind))?;
            if import.name.trim().is_empty() {
                continue;
            }
            let mut item = store.new_item(kind, &import.name, &import.tags, &now());
            while made.iter().any(|m| m.id == item.id) {
                item = store.new_item(kind, &import.name, &import.tags, &now());
            }
            if let Some(last) = made.last() {
                item.order = key_between(Some(&last.order), None);
            }
            for field in &import.fields {
                item.set_field(&field.name, &field.value);
            }
            // (Only a person at the computer sets one Done, imported or not)
            super::check_done(from_browser, None, &item)?;
            made.push(item);
        }
        super::require_links(store, &made, &[])?;
        let mut saved = Vec::new();
        for item in made {
            store.save_based_on(item.clone(), None).map_err(|err| err.to_string())?;
            saved.push(brief(&item));
        }
        Ok(saved)
    })?;
    let ids: Vec<String> = saved.iter().filter_map(|i| i["id"].as_str().map(String::from)).collect();
    super::after(app, Scope::Project, &ids, &[], None).await;
    Ok(json!({ "saved": saved }))
}
