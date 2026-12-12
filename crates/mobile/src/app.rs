use crate::{LAUNCHER, Navigation};
use std::sync::{Arc, Mutex};
use tauri::webview::{NewWindowResponse, PageLoadEvent, PermissionResponse};
use tauri::{WebviewUrl, WebviewWindowBuilder};

#[cfg_attr(
    any(target_os = "android", target_os = "ios"),
    tauri::mobile_entry_point
)]
pub fn run() {
    tauri::Builder::default()
        // Even the bundled launcher only navigates. Do not supply Tauri's IPC transport or
        // invoke key to the page. No commands, plugins or remote capabilities.
        .invoke_system("")
        .setup(|app| {
            let navigation = Arc::new(Mutex::new(Navigation::default()));
            let loaded = navigation.clone();
            let blocked = format!("{LAUNCHER}blocked.html").parse::<url::Url>()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .use_https_scheme(true)
                .devtools(false)
                .on_permission_request(|_, _| PermissionResponse::Deny)
                // Tauri does not implement this hook on Android or iOS. Android applies
                // separate child-window settings in MainActivity.
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_navigation(move |url| {
                    navigation
                        .lock()
                        .is_ok_and(|mut policy| policy.navigate(url))
                })
                // Android does not call shouldOverrideUrlLoading for POST. A reported load
                // outside the selection is replaced, not trusted as a new destination.
                .on_page_load(move |window, page| {
                    if page.event() == PageLoadEvent::Started
                        && page.url() != &blocked
                        && !loaded
                            .lock()
                            .is_ok_and(|policy| policy.accepts_load(page.url()))
                    {
                        let _ = window.navigate(blocked.clone());
                    }
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("cannot start the mobile client");
}
