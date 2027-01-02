//! Requests a plugin makes as the user, signed in with Task Proxy's own sign-in (the spec's `accountRequest`). A plugin
//! names a service it asked for and one of the addresses listed here, and gets the answer: it never sees the sign-in, and
//! reaches nothing else of the user's account.

use super::runtime::HttpResponse;
use crate::prelude::*;
use crate::services::myfi::{self, MyFiApi};
use std::collections::BTreeMap;

const SERVICES: [Service; 1] = [Service {
    id: "task-story",
    root: "taskstory/",
    requests: &[
        ("GET", "sync"),
        ("GET", "sync/spaces"),
        ("GET", "sync/story"),
        ("POST", "sync/create"),
        ("POST", "sync/link"),
        ("POST", "sync/publish"),
        ("POST", "sync/save"),
        ("DELETE", "sync/item"),
    ],
}];

/// A service a plugin may ask, where its addresses start, and the requests it may make.
struct Service {
    id: &'static str,
    root: &'static str,
    requests: &'static [(&'static str, &'static str)],
}

pub(crate) const SIGN_IN_FIRST: &str = "Sign in to Stoic Dreams in Task Proxy's Settings, on the Account tab.";

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountRequest {
    pub service: String,
    pub method: String,
    pub path: String,
    /// A `GET`'s values.
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    /// The others' body, JSON.
    #[serde(default)]
    pub body: Option<Value>,
}

pub(crate) fn is_service(service: &str) -> bool {
    SERVICES.iter().any(|known| known.id == service)
}

/// The address a request goes to, or why it's refused: only those listed are reached.
pub(crate) fn check(request: &AccountRequest) -> Result<String, String> {
    let service = SERVICES.iter().find(|known| known.id == request.service).ok_or_else(|| format!("There's no service named '{}'.", request.service))?;
    if !service.requests.iter().any(|(method, path)| *method == request.method && *path == request.path) {
        return Err(format!("A plugin can't ask {} for {} {}.", request.service, request.method, request.path));
    }
    let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&request.query).finish();
    Ok(format!("{}{}{}{query}", service.root, request.path, if query.is_empty() { "" } else { "?" }))
}

async fn send_with(api: &MyFiApi, request: &AccountRequest) -> Result<HttpResponse, String> {
    let path = check(request)?;
    let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|err| err.to_string())?;
    let (status, body) = api.send(method, &path, request.body.clone()).await?;
    if status == 401 {
        return Err(String::from(SIGN_IN_FIRST));
    }
    if body.len() > super::runtime::HTTP_MAX_BYTES {
        return Err(String::from("The answer is larger than 10 MB."));
    }
    Ok(HttpResponse { status, body, location: None })
}

/// Sends a request signed in as the user.
pub(crate) async fn send(request: &AccountRequest) -> Result<HttpResponse, String> {
    if myfi::played().is_some() {
        return Err(String::from("A recording reaches no account."));
    }
    let api = myfi::signed_in_api().await.ok_or_else(|| String::from(SIGN_IN_FIRST))?;
    let answer = send_with(&api, request).await;
    myfi::keep_cookies(&api).await;
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::myfi::tests::{body_of, fake_api};
    use serde_json::json;

    fn request(method: &str, path: &str) -> AccountRequest {
        AccountRequest { service: String::from("task-story"), method: method.into(), path: path.into(), ..Default::default() }
    }

    /// Only the addresses listed are reached, each with its own method, and what's in the values stays in them.
    #[test]
    fn only_the_services_listed_addresses_are_reached() {
        let mut list = request("GET", "sync");
        list.query = BTreeMap::from([("spaceId".into(), "a&b=c/../d".into()), ("version".into(), String::new())]);
        assert_eq!(check(&list).unwrap(), "taskstory/sync?spaceId=a%26b%3Dc%2F..%2Fd&version=");
        assert_eq!(check(&request("DELETE", "sync/item")).unwrap(), "taskstory/sync/item");
        for (method, path) in [("DELETE", "sync"), ("GET", "sync/../../app/account"), ("GET", "sync?x=1"), ("POST", "/app/account"), ("get", "sync"), ("GET", "session")] {
            assert!(check(&request(method, path)).is_err(), "{method} {path}");
        }
        assert!(check(&AccountRequest { service: String::from("other"), ..request("GET", "sync") }).is_err());
    }

    /// The plugin gets the status and the text, and nothing of the sign-in sent with its request or renewed by the answer.
    #[tokio::test]
    async fn a_request_goes_signed_in_and_the_sign_in_never_comes_back() {
        let (base, received) = fake_api(vec![(412, r#"Changed since"#, "session=renewed-secret; Path=/; HttpOnly"), (401, "", "other=1")]);
        let api = MyFiApi::signed_in(&base, &[String::from("session=saved-secret")]).unwrap();
        let save = AccountRequest { body: Some(json!({ "itemId": "1" })), ..request("POST", "sync/save") };
        let answer = send_with(&api, &save).await.unwrap();
        assert_eq!((answer.status, answer.body.as_str()), (412, "Changed since"));
        assert!(!serde_json::to_string(&answer).unwrap().contains("secret"));
        let sent = received.recv().unwrap();
        assert!(sent.line.starts_with("POST /taskstory/sync/save "), "{}", sent.line);
        assert!(sent.headers["cookie"].contains("saved-secret"));
        assert_eq!(body_of(&sent), json!({ "itemId": "1" }));
        assert_eq!(send_with(&api, &save).await.unwrap_err(), SIGN_IN_FIRST);
    }
}
