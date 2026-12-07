//! Opening web pages in the computer's own browser, for sign-in, plugins, and the window's links.

use crate::os::{Os, Spec};
use crate::prelude::*;

/// Opens a web or mail address in the computer's own browser, through `os` (`Os::open_in_browser`). Says when it
/// couldn't, or when it isn't an address Task Proxy opens.
pub(crate) async fn open_in_browser(os: Arc<dyn Os>, url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| format!("'{}' isn't a web address.", url))?;
    if !matches!(parsed.scheme(), "https" | "http" | "mailto") {
        return Err(format!(
            "Task Proxy doesn't open '{}' addresses.",
            parsed.scheme()
        ));
    }
    let url = parsed.to_string();
    tokio::task::spawn_blocking(move || os.open_in_browser(&url))
        .await
        .map_err(|err| err.to_string())?
}

/// Opens an address in this computer's browser (`Os::open_in_browser` on this computer). On Linux this runs
/// `xdg-open` with the computer's own environment (`host_env`), since an AppImage's would make it fail without a word.
pub(crate) fn open_here(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let opened = (|| {
            let os = crate::os::ThisComputer::default();
            let mut started = os
                .start_blocking(&Spec::new("xdg-open").arg(url))
                .map_err(|err| format!("xdg-open couldn't start: {}", err))?;
            // xdg-open hands the address to the browser and ends. One still running has started the browser itself.
            for _ in 0..50 {
                match started.process.try_wait() {
                    Ok(Some(exit)) if exit.success() => return Ok(()),
                    Ok(Some(exit)) => {
                        return Err(format!("xdg-open couldn't open it ({}).", exit));
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                    Err(err) => return Err(err.to_string()),
                }
            }
            // Reaped in the background, so it never lingers as a zombie.
            std::thread::spawn(move || started.process.wait());
            Ok(())
        })();
        if opened.is_ok() {
            return opened;
        }
    }
    open::that_detached(url).map_err(|err| format!("Your browser couldn't be opened: {}", err))
}

/// Opens a web address in the computer's own browser, for the window's links.
pub async fn open_url(app: &AppCtx, url: String) -> Result<(), String> {
    open_in_browser(crate::os::of(app), &url).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_web_and_mail_addresses_are_opened() {
        let played = crate::os::Played::new();
        let os: Arc<dyn Os> = Arc::new(played.clone());
        for (url, why) in [
            ("file:///etc/passwd", "doesn't open"),
            ("javascript:alert(1)", "doesn't open"),
            ("not an address", "isn't a web address"),
        ] {
            assert!(open_in_browser(os.clone(), url).await.unwrap_err().contains(why), "{url}");
        }
        open_in_browser(os.clone(), "https://www.taskproxy.com/a b").await.unwrap();
        open_in_browser(os, "mailto:support@stoicdreams.com").await.unwrap();
        assert_eq!(
            played.opened(),
            ["https://www.taskproxy.com/a%20b", "mailto:support@stoicdreams.com"]
        );
    }
}
