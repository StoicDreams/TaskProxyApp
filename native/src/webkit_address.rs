//! Telling when a website's address changes in WebKitGTK, which sites that change their pages themselves do with nothing
//! loaded: the address over such a site stayed at the page it opened on (2026-12-23). The end-to-end tests (e2e/) run
//! this file too.

use webkit2gtk::WebViewExt;

/// Tells `told` each address the view's page goes to.
pub fn on_change(view: &webkit2gtk::WebView, told: impl Fn(String) + 'static) {
    view.connect_uri_notify(move |view| {
        if let Some(uri) = view.uri() {
            told(uri.to_string());
        }
    });
}
