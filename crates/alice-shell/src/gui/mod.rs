//! Native browser window for Linux and macOS.
//!
//! Each backend owns the window and web views and carries out the effects
//! returned by [`crate::gui_core::Core`]. Linux uses GTK 3 and WebKitGTK
//! (loaded at run time, so the binary has no link-time dependency on them);
//! macOS uses AppKit and WKWebView through the system Objective-C runtime.

#[cfg(target_os = "linux")]
mod gtk;
#[cfg(target_os = "macos")]
mod mac;

/// YouTube ad removal script, injected at document start on every page (it
/// checks the host itself, so it only acts on YouTube).
pub const YOUTUBE_ADS: &str = include_str!("../../../alice-app/assets/youtube-ads.js");

/// Start the browser window. An optional target is an address or search text
/// from the command line. Returns a message for the user on failure.
pub fn launch(target: Option<&str>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        gtk::run(target)
    }
    #[cfg(target_os = "macos")]
    {
        mac::run(target)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = target;
        Err("the Alice window is available on Linux and macOS only".to_string())
    }
}
