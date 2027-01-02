//! Isolated runtime check modes.
//!
//! `--find-check`, `--cosmetic-check` and `--idle-check` drive the real app
//! against local fixtures and report through files in `app_dir()`. They share
//! the normal window, engine and event path; this module owns only the extra
//! state, scripts and timers those modes need.

use std::ffi::c_void;

use super::pages::{js_string, FIND_SCRIPT};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    None,
    Find,
    Cosmetic,
    Idle,
    /// Real window with the single-instance guard skipped, for proof scripts
    /// that drive the page right-click menu (image save) and the captures.
    Menu,
    /// Real startup that simulates a first run with no WebView2, so the
    /// download, silent install, status card and normal launch are proven
    /// without removing the runtime other apps use.
    Setup,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdleStage {
    WaitFirst,
    WaitSecond,
    Warmup,
    WaitSuspend,
    Quiet,
    Resume,
}

struct IdleCheck {
    second: String,
    first_id: usize,
    second_id: usize,
    first_url: String,
    stage: IdleStage,
    since: u64,
    suspended: bool,
}

/// Check state owned by the window: the selected mode, whether its page script
/// has been injected for the current navigation, and the idle-check stage
/// machine when `--idle-check` is active.
pub(super) struct Runtime {
    mode: Check,
    ready: bool,
    idle: Option<IdleCheck>,
}

impl Runtime {
    pub(super) fn new(mode: Check, targets: &[String], initial: &str) -> Self {
        let idle = (mode == Check::Idle).then(|| IdleCheck {
            second: targets.get(1).cloned().unwrap_or_default(),
            first_id: 0,
            second_id: 0,
            first_url: initial.to_string(),
            stage: IdleStage::WaitFirst,
            since: 0,
            suspended: false,
        });
        Self {
            mode,
            ready: false,
            idle,
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        self.mode == Check::Idle
    }

    /// True in the isolated menu check window: proof scripts and preview
    /// captures drive the page menu there, and "Set as desktop wallpaper"
    /// must prepare the BMP without changing the desktop of the real session.
    pub(super) fn is_menu(&self) -> bool {
        self.mode == Check::Menu
    }

    /// Extra engine arguments a check needs, on top of the normal quiet profile.
    pub(super) fn engine_arguments(&self) -> String {
        if self.mode == Check::Cosmetic {
            format!(
                "{} --host-resolver-rules=\"MAP {} 127.0.0.1\"",
                webview2::ENGINE_ARGUMENTS,
                COSMETIC_CHECK_HOST
            )
        } else if std::env::var_os("ALICE_FAKE_MEDIA").is_some() {
            // Live media proof: synthesize a microphone so the capture hold
            // path can be tested on machines with no input device.
            format!(
                "{} --use-fake-device-for-media-stream",
                webview2::ENGINE_ARGUMENTS
            )
        } else {
            webview2::ENGINE_ARGUMENTS.to_string()
        }
    }
}

/// Runtime check timings (`--idle-check`): hidden warm-up, suspended quiet
/// window, post-resume observation, and the suspend-confirmation timeout.
pub(super) const TIMER_CHECK: usize = 2;
pub(super) const CHECK_TICK_MS: u32 = 100;
const IDLE_WARMUP_MS: u64 = 1_800;
const IDLE_QUIET_MS: u64 = 2_000;
const IDLE_RESUME_MS: u64 = 1_500;
const IDLE_TIMEOUT_MS: u64 = 8_000;
/// The cosmetic runtime check maps this host to loopback so the bundled site
/// rule for it applies to a local fixture page.
const COSMETIC_CHECK_HOST: &str = "24ur.com";

/// Read the check flags and the positional targets from the command line.
pub(super) fn parse_flags(args: &[String]) -> (Check, Vec<String>) {
    let mut check = Check::None;
    let mut targets: Vec<String> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--find-check" => check = Check::Find,
            "--cosmetic-check" => check = Check::Cosmetic,
            "--idle-check" => check = Check::Idle,
            "--menu-check" => check = Check::Menu,
            "--webview2-setup-check" => check = Check::Setup,
            _ if arg.starts_with('-') => {}
            _ => targets.push(arg.clone()),
        }
    }
    (check, targets)
}

/// Adjust loaded preferences for the environment a check needs.
pub(super) fn apply_preferences(check: Check, prefs: &mut Preferences) {
    if check == Check::Cosmetic {
        // The cosmetic proof serves a plain HTTP fixture on a mapped host.
        prefs.settings.https_upgrade = false;
    }
}

/// The first positional target, with check-specific normalization: the find
/// check accepts a bare file path and turns it into a `file:///` URL.
pub(super) fn target(check: Check, targets: &[String]) -> String {
    let mut target = targets.first().cloned().unwrap_or_default();
    if check == Check::Find && !target.contains("://") && !target.is_empty() {
        target = file_url(&target);
    }
    target
}

/// A Windows path as a file URL, used by the isolated runtime checks.
fn file_url(path: &str) -> String {
    let path = path.trim().trim_matches('"');
    if path.starts_with("file:///") {
        return path.to_string();
    }
    format!("file:///{}", path.replace('\\', "/"))
}

/// The page script a check injects after the first navigation completes.
fn script(check: Check) -> Option<&'static str> {
    match check {
        Check::Find => Some(FIND_CHECK_SCRIPT),
        Check::Cosmetic => Some(COSMETIC_CHECK_SCRIPT),
        _ => None,
    }
}

/// Map a check's result title to its output file and JSON payload.
pub(super) fn title_result<'a>(app: &App, title: &'a str) -> Option<(&'static str, &'a str)> {
    match app.check.mode {
        Check::Find => title
            .strip_prefix("ALICE_FIND_RESULT ")
            .map(|payload| ("find-check.json", payload)),
        Check::Cosmetic => title
            .strip_prefix("ALICE_COSMETIC_RESULT ")
            .map(|payload| ("cosmetic-check.json", payload)),
        _ => None,
    }
}

/// Inject the check's page script (plus the find bar for `--find-check`) once
/// the first navigation has committed.
pub(super) unsafe fn inject(app: &mut App, core: *mut c_void) {
    if app.check.ready || core.is_null() {
        return;
    }
    let Some(script) = script(app.check.mode) else {
        return;
    };
    app.check.ready = true;
    if app.check.mode == Check::Find {
        unsafe { webview2::core_execute_script(core, FIND_SCRIPT) };
    }
    unsafe { webview2::core_execute_script(core, script) };
}

/// `--idle-check`: open a second tab, let the real idle governor suspend the
/// hidden first tab, then activate it again and write what happened to
/// `idle-check.json`.
pub(super) unsafe fn on_navigation(app: &mut App, tag: usize) {
    let Some(stage) = app.check.idle.as_ref().map(|state| state.stage) else {
        return;
    };
    let now = GetTickCount64();
    match stage {
        IdleStage::WaitFirst => {
            let Some(state) = app.check.idle.as_mut() else {
                return;
            };
            state.first_id = tag;
            state.stage = IdleStage::WaitSecond;
            state.since = now;
            let second = state.second.clone();
            let id = unsafe { new_tab(app, second, true) };
            if let Some(state) = app.check.idle.as_mut() {
                state.second_id = id;
            }
        }
        IdleStage::WaitSecond if app.check.idle.as_ref().map(|s| s.second_id) == Some(tag) => {
            if let Some(state) = app.check.idle.as_mut() {
                state.stage = IdleStage::Warmup;
                state.since = now;
            }
        }
        _ => {}
    }
}

pub(super) unsafe fn on_tick(app: &mut App) {
    let Some(state) = app.check.idle.as_ref() else {
        return;
    };
    let (stage, since, first_id) = (state.stage, state.since, state.first_id);
    let now = GetTickCount64();
    let elapsed = now.saturating_sub(since);
    match stage {
        IdleStage::Warmup if elapsed >= IDLE_WARMUP_MS => {
            // Simulate an expired grace period instead of waiting 8 s.
            if let Some(index) = tab_index(app, first_id) {
                app.tabs[index].last_active = now.saturating_sub(SLEEP_FOREGROUND_MS + 1);
            }
            if let Some(state) = app.check.idle.as_mut() {
                state.stage = IdleStage::WaitSuspend;
                state.since = now;
            }
            unsafe { idle_tick(app) };
        }
        IdleStage::WaitSuspend => {
            let suspended = tab_index(app, first_id)
                .map(|index| app.tabs[index].suspended)
                .unwrap_or(false);
            if suspended {
                if let Some(state) = app.check.idle.as_mut() {
                    state.suspended = true;
                    state.stage = IdleStage::Quiet;
                    state.since = now;
                }
            } else if elapsed >= IDLE_TIMEOUT_MS {
                unsafe { finish_idle_check(app, Some("tab did not suspend")) };
            }
        }
        IdleStage::Quiet if elapsed >= IDLE_QUIET_MS => {
            if let Some(state) = app.check.idle.as_mut() {
                state.stage = IdleStage::Resume;
                state.since = now;
            }
            unsafe { activate_tab(app, first_id) };
        }
        IdleStage::Resume if elapsed >= IDLE_RESUME_MS => {
            unsafe { finish_idle_check(app, None) };
        }
        _ => {}
    }
}

unsafe fn finish_idle_check(app: &mut App, error: Option<&str>) {
    let Some(state) = app.check.idle.take() else {
        return;
    };
    let tab = tab_index(app, state.first_id).map(|index| &app.tabs[index]);
    let resumed = state.suspended && tab.map(|tab| !tab.suspended).unwrap_or(false);
    let url_kept = tab.map(|tab| tab.url == state.first_url).unwrap_or(false);
    let title = tab.map(|tab| tab.title.clone()).unwrap_or_default();
    let error = match error {
        Some(message) => js_string(message),
        None => "null".to_string(),
    };
    let body = format!(
        "{{\"suspended\":{},\"resumed\":{},\"urlKept\":{},\"title\":{},\"error\":{}}}\n",
        state.suspended,
        resumed,
        url_kept,
        js_string(&title),
        error,
    );
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(app_dir().join("idle-check.json"), body);
    log(&format!(
        "idle check · suspended={} resumed={}",
        state.suspended, resumed
    ));
    unsafe { PostMessageW(app.hwnd, WM_CLOSE, 0, 0) };
}

/// Drives the find bar through its real listeners and reports the observed
/// state through the document title, which the native title handler reads.
/// `--find-check` writes that JSON to the profile directory and exits.
const FIND_CHECK_SCRIPT: &str = r#"
(() => {
  const result = { error: null };
  let tries = 0;
  function report() {
    document.title = 'ALICE_FIND_RESULT ' + JSON.stringify(result);
  }
  function run() {
    const find = window.__aliceFind;
    if (!find) {
      if (tries++ < 120) return setTimeout(run, 25);
      result.error = 'find bar did not initialise';
      return report();
    }
    try {
      result.injectedOpen = find.state().open;
      find.close();
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, bubbles: true, cancelable: true }));
      result.shortcutOpen = find.state().open;
      find.type('quiet');
      const typed = find.state();
      result.count = typed.count;
      result.activeStart = typed.active;
      find.next();
      find.next();
      result.activeNext = find.state().active;
      find.previous();
      result.activePrev = find.state().active;
      const beforeClose = find.state();
      result.query = beforeClose.query;
      result.highlightsBefore = beforeClose.highlights;
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      const after = find.state();
      result.escClosed = !after.open;
      result.highlightsAfter = after.highlights;
      result.countAfter = after.count;
    } catch (error) {
      result.error = String(error);
    }
    report();
  }
  run();
})();
"#;

/// Polls the live page until the injected stylesheet hides the two fixture
/// elements, then reports through the document title.
/// `--cosmetic-check` writes that JSON to the profile directory and exits.
const COSMETIC_CHECK_SCRIPT: &str = r#"
(() => {
  const result = { error: null, genericHidden: null, siteHidden: null, otherSiteVisible: null, contentVisible: null };
  let tries = 0;
  function display(id) {
    const el = document.getElementById(id);
    return el ? getComputedStyle(el).display : null;
  }
  function report() {
    document.title = 'ALICE_COSMETIC_RESULT ' + JSON.stringify(result);
  }
  function run() {
    try {
      const generic = display('generic-ad');
      const site = display('site-cookie');
      const other = display('cookie-consent-wrapper');
      const keep = display('keep-me');
      if ((generic !== 'none' || site !== 'none') && tries++ < 40) {
        return setTimeout(run, 50);
      }
      result.genericHidden = generic === 'none';
      result.siteHidden = site === 'none';
      result.otherSiteVisible = other !== null && other !== 'none';
      result.contentVisible = keep !== null && keep !== 'none';
    } catch (error) {
      result.error = String(error);
    }
    report();
  }
  run();
})();
"#;
