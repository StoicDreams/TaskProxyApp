//! WebGL for websites that draw from a worker (an OffscreenCanvas, as games do), which WebKitGTK leaves off: such a site
//! was told there is no WebGL2, though this computer has it (2026-12-23). The end-to-end tests (e2e/) run this file too.

/// WebKit's settings for it, both needed: WebGL in a worker works only when WebKit's graphics process does the drawing.
const NEEDED: [&str; 2] = ["AllowWebGLInWorkers", "UseGPUProcessForWebGL"];

/// Which of WebKit's `settings` to turn on: both, or none where WebGL in a worker couldn't work. Without the graphics
/// process (`graphics_process`) no WebGL would, and with WebKit's DMA-BUF drawing turned off (`no_dmabuf`) the worker
/// waits for ever, where a site told there is no WebGL can say so.
fn to_turn_on(settings: &[String], graphics_process: bool, no_dmabuf: bool) -> &'static [&'static str] {
    if graphics_process && !no_dmabuf && NEEDED.iter().all(|needed| settings.iter().any(|s| s == needed)) { &NEEDED } else { &[] }
}

/// Lets a web view's site use WebGL in its workers, where this computer's WebKit can. Called before the view is given
/// its address: the site loading as it's called wouldn't get it.
#[cfg(feature = "web-view")]
pub fn allow_in_workers(view: &webkit2gtk::WebView) {
    use webkit2gtk::{WebViewExt, glib::translate::ToGlibPtr};
    use webkit2gtk_sys as webkit;
    let Some(settings) = WebViewExt::settings(view) else { return };
    let settings: *mut webkit::WebKitSettings = settings.to_glib_none().0;
    // SAFETY: on GTK's thread, with settings the view keeps; the list is this function's own until it's given back, and
    // its settings live as long as it does. A setting's name is a string of its own, read before then.
    unsafe {
        let all = webkit::webkit_settings_get_all_features();
        if all.is_null() {
            return;
        }
        let features: Vec<(String, *mut webkit::WebKitFeature)> = (0..webkit::webkit_feature_list_get_length(all))
            .map(|i| webkit::webkit_feature_list_get(all, i))
            .map(|feature| (std::ffi::CStr::from_ptr(webkit::webkit_feature_get_identifier(feature)).to_string_lossy().into_owned(), feature))
            .collect();
        let names: Vec<String> = features.iter().map(|(name, _)| name.clone()).collect();
        let on = to_turn_on(&names, crate::webkit_check::has_graphics_process(), std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some_and(|v| v != "0"));
        for (_, feature) in features.iter().filter(|(name, _)| on.contains(&name.as_str())) {
            webkit::webkit_settings_set_feature_enabled(settings, *feature, 1);
        }
        webkit::webkit_feature_list_unref(all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webgl_in_workers_is_turned_on_only_where_webkit_can_do_it() {
        let has = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let both = has(&["WebGL", "UseGPUProcessForWebGL", "AllowWebGLInWorkers"]);
        assert_eq!(to_turn_on(&both, true, false), NEEDED);
        assert!(to_turn_on(&both, false, false).is_empty(), "no graphics process: ordinary WebGL is left working");
        assert!(to_turn_on(&both, true, true).is_empty(), "DMA-BUF turned off: the worker would never be answered");
        for one in ["UseGPUProcessForWebGL", "AllowWebGLInWorkers"] {
            assert!(to_turn_on(&has(&["WebGL", one]), true, false).is_empty(), "an older WebKit with {one} alone");
        }
    }
}
