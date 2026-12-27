//! Linux backend: GTK 3 window and WebKitGTK web views, loaded at run time.
//!
//! The binary does not link against GTK or WebKitGTK. At start-up the needed
//! libraries and symbols are resolved with `dlopen`/`dlsym`, so a missing
//! package gives a clear message instead of a loader error.

#![allow(non_snake_case)]

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr, CString};
use std::fs;
use std::ptr;

use alice_core::Url;

use crate::gui_core::{self, Core, Effect, NavPolicy};

type Obj = *mut c_void;
type View = *mut c_void;

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW_GLOBAL: c_int = 0x102;

fn open_library(names: &[&str]) -> Option<*mut c_void> {
    for name in names {
        let c = CString::new(*name).ok()?;
        let handle = unsafe { dlopen(c.as_ptr(), RTLD_NOW_GLOBAL) };
        if !handle.is_null() {
            return Some(handle);
        }
    }
    None
}

unsafe fn symbol(handles: &[*mut c_void], name: &str) -> Option<*const c_void> {
    let c = CString::new(name).ok()?;
    for handle in handles {
        let found = unsafe { dlsym(*handle, c.as_ptr()) };
        if !found.is_null() {
            return Some(found as *const c_void);
        }
    }
    None
}

macro_rules! bind {
    ($handles:expr, $($field:ident : $ty:ty),* $(,)?) => {
        struct Api { $($field: $ty),* }
        fn bind_api(handles: &[*mut c_void]) -> Result<Api, String> {
            Ok(Api {
                $($field: {
                    let found = unsafe { symbol(handles, stringify!($field)) }
                        .ok_or_else(|| format!("this WebKitGTK version is missing {} — Alice needs WebKitGTK 4.x", stringify!($field)))?;
                    unsafe { std::mem::transmute_copy::<*const c_void, $ty>(&found) }
                }),*
            })
        }
    };
}

bind!(
    handles,
    gtk_init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int,
    gtk_window_new: unsafe extern "C" fn(c_int) -> Obj,
    gtk_window_set_title: unsafe extern "C" fn(Obj, *const c_char),
    gtk_window_set_default_size: unsafe extern "C" fn(Obj, c_int, c_int),
    gtk_window_maximize: unsafe extern "C" fn(Obj),
    gtk_box_new: unsafe extern "C" fn(c_int, c_int) -> Obj,
    gtk_box_pack_start: unsafe extern "C" fn(Obj, Obj, c_int, c_int, c_uint),
    gtk_widget_set_size_request: unsafe extern "C" fn(Obj, c_int, c_int),
    gtk_widget_set_hexpand: unsafe extern "C" fn(Obj, c_int),
    gtk_widget_show_all: unsafe extern "C" fn(Obj),
    gtk_widget_show: unsafe extern "C" fn(Obj),
    gtk_widget_hide: unsafe extern "C" fn(Obj),
    gtk_widget_destroy: unsafe extern "C" fn(Obj),
    gtk_container_add: unsafe extern "C" fn(Obj, Obj),
    gtk_main: unsafe extern "C" fn(),
    gtk_main_quit: unsafe extern "C" fn(),
    g_signal_connect_data: unsafe extern "C" fn(Obj, *const c_char, *const c_void, usize, *const c_void, c_int) -> c_ulong,
    g_object_unref: unsafe extern "C" fn(Obj),
    g_free: unsafe extern "C" fn(*mut c_void),
    g_filename_to_uri: unsafe extern "C" fn(*const c_char, *const c_char, *mut *mut c_void) -> *mut c_char,
    webkit_website_data_manager_new: unsafe extern "C" fn(*const c_char, ...) -> Obj,
    webkit_web_context_new_with_website_data_manager: unsafe extern "C" fn(Obj) -> Obj,
    webkit_web_view_new_with_context: unsafe extern "C" fn(Obj) -> View,
    webkit_web_view_get_settings: unsafe extern "C" fn(View) -> Obj,
    webkit_settings_set_enable_developer_extras: unsafe extern "C" fn(Obj, c_int),
    webkit_settings_set_media_playback_requires_user_gesture: unsafe extern "C" fn(Obj, c_int),
    webkit_web_view_load_uri: unsafe extern "C" fn(View, *const c_char),
    webkit_web_view_load_html: unsafe extern "C" fn(View, *const c_char, *const c_char),
    webkit_web_view_run_javascript: unsafe extern "C" fn(View, *const c_char, Obj, *const c_void, Obj),
    webkit_web_view_get_uri: unsafe extern "C" fn(View) -> *const c_char,
    webkit_web_view_get_title: unsafe extern "C" fn(View) -> *const c_char,
    webkit_web_view_can_go_back: unsafe extern "C" fn(View) -> c_int,
    webkit_web_view_can_go_forward: unsafe extern "C" fn(View) -> c_int,
    webkit_web_view_go_back: unsafe extern "C" fn(View),
    webkit_web_view_go_forward: unsafe extern "C" fn(View),
    webkit_web_view_reload: unsafe extern "C" fn(View),
    webkit_web_view_stop_loading: unsafe extern "C" fn(View),
    webkit_web_view_set_zoom_level: unsafe extern "C" fn(View, f64),
    webkit_download_set_destination: unsafe extern "C" fn(Obj, *const c_char),
    webkit_web_view_get_user_content_manager: unsafe extern "C" fn(View) -> Obj,
    webkit_user_content_manager_register_script_message_handler: unsafe extern "C" fn(Obj, *const c_char) -> c_int,
    webkit_user_content_manager_add_script: unsafe extern "C" fn(Obj, Obj),
    webkit_user_script_new: unsafe extern "C" fn(*const c_char, c_int, c_int, *const *const c_char, *const *const c_char) -> Obj,
    webkit_user_script_unref: unsafe extern "C" fn(Obj),
    webkit_policy_decision_ignore: unsafe extern "C" fn(Obj),
    webkit_navigation_policy_decision_get_navigation_action: unsafe extern "C" fn(Obj) -> Obj,
    webkit_navigation_action_get_request: unsafe extern "C" fn(Obj) -> Obj,
    webkit_uri_request_get_uri: unsafe extern "C" fn(Obj) -> *const c_char,
    webkit_javascript_result_get_js_value: unsafe extern "C" fn(Obj) -> Obj,
    jsc_value_to_string: unsafe extern "C" fn(Obj) -> *mut c_char,
);

const USER_SCRIPT_TOP_FRAME: c_int = 1;
const USER_SCRIPT_ALL_FRAMES: c_int = 0;
const INJECT_AT_START: c_int = 0;

/// Content-blocker filter API (WebKitGTK 2.24+). Loaded separately so an old
/// WebKitGTK still starts, just without network-level host rules.
#[derive(Clone, Copy)]
struct FilterApi {
    store_new: unsafe extern "C" fn(*const c_char) -> Obj,
    load: unsafe extern "C" fn(Obj, *const c_char, Obj, unsafe extern "C" fn(Obj, Obj, usize), usize),
    load_finish: unsafe extern "C" fn(Obj, Obj, *mut *mut c_void) -> Obj,
    save: unsafe extern "C" fn(Obj, *const c_char, Obj, Obj, unsafe extern "C" fn(Obj, Obj, usize), usize),
    save_finish: unsafe extern "C" fn(Obj, Obj, *mut *mut c_void) -> Obj,
    add_filter: unsafe extern "C" fn(Obj, Obj),
    bytes_new: unsafe extern "C" fn(*const c_void, usize) -> Obj,
    bytes_unref: unsafe extern "C" fn(Obj),
    error_free: unsafe extern "C" fn(*mut c_void),
}

fn optional_filter_api(handles: &[*mut c_void]) -> Option<FilterApi> {
    fn sym<T: Copy>(handles: &[*mut c_void], name: &str) -> Option<T> {
        let found = unsafe { symbol(handles, name) }?;
        Some(unsafe { std::mem::transmute_copy::<*const c_void, T>(&found) })
    }
    Some(FilterApi {
        store_new: sym(handles, "webkit_user_content_filter_store_new")?,
        load: sym(handles, "webkit_user_content_filter_store_load")?,
        load_finish: sym(handles, "webkit_user_content_filter_store_load_finish")?,
        save: sym(handles, "webkit_user_content_filter_store_save")?,
        save_finish: sym(handles, "webkit_user_content_filter_store_save_finish")?,
        add_filter: sym(handles, "webkit_user_content_manager_add_filter")?,
        bytes_new: sym(handles, "g_bytes_new")?,
        bytes_unref: sym(handles, "g_bytes_unref")?,
        error_free: sym(handles, "g_error_free")?,
    })
}

struct App {
    api: Api,
    window: Obj,
    box_: Obj,
    chrome_view: View,
    chrome_h: i32,
    views: Vec<(usize, View)>,
    context: Obj,
    core: Core,
    filters: Vec<Obj>,
    filter_api: Option<FilterApi>,
    blocker_lists: Vec<String>,
    blocker_pending: usize,
    /// Download object pointer and destination path for the state callbacks.
    download_paths: Vec<(usize, String)>,
    _filter_store: Obj,
}

thread_local! {
    static APP: Cell<*mut App> = const { Cell::new(ptr::null_mut()) };
}

fn app() -> Option<&'static mut App> {
    APP.with(|cell| {
        let pointer = cell.get();
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { &mut *pointer })
        }
    })
}

fn cstr(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

unsafe fn read_cstr(pointer: *const c_char) -> String {
    if pointer.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned()
    }
}

fn handler_pointer(callback: *const ()) -> *const c_void {
    callback as *const c_void
}

unsafe fn connect(api: &Api, instance: Obj, signal: &str, callback: *const c_void, data: usize) {
    let name = cstr(signal);
    unsafe {
        (api.g_signal_connect_data)(instance, name.as_ptr(), callback, data, ptr::null(), 0);
    }
}

unsafe fn connect_script_message(api: &Api, manager: Obj, data: usize) {
    let callback: unsafe extern "C" fn(Obj, Obj, usize) = on_script_message;
    let name = cstr("alice");
    unsafe {
        (api.webkit_user_content_manager_register_script_message_handler)(manager, name.as_ptr());
        connect(api, manager, "script-message-received::alice", handler_pointer(callback as *const ()), data);
    }
}

unsafe fn add_user_script(api: &Api, manager: Obj, source: &str, frames: c_int) {
    let source = cstr(source);
    unsafe {
        let script = (api.webkit_user_script_new)(source.as_ptr(), frames, INJECT_AT_START, ptr::null(), ptr::null());
        if !script.is_null() {
            (api.webkit_user_content_manager_add_script)(manager, script);
            (api.webkit_user_script_unref)(script);
        }
    }
}

unsafe fn make_view(api: &Api, context: Obj) -> View {
    unsafe {
        let view = (api.webkit_web_view_new_with_context)(context);
        let settings = (api.webkit_web_view_get_settings)(view);
        (api.webkit_settings_set_enable_developer_extras)(settings, 0);
        (api.webkit_settings_set_media_playback_requires_user_gesture)(settings, 0);
        view
    }
}

pub fn run(target: Option<&str>) -> Result<(), String> {
    let mut handles: Vec<*mut c_void> = Vec::new();
    for group in [
        &["libgtk-3.so.0", "libgtk-3.so"][..],
        &["libgobject-2.0.so.0", "libgobject-2.0.so"][..],
        &["libglib-2.0.so.0", "libglib-2.0.so"][..],
    ] {
        let handle = open_library(group).ok_or_else(|| {
            format!("GTK 3 was not found ({}). Install the GTK 3 runtime and try again.", group[0])
        })?;
        handles.push(handle);
    }
    let webkit = open_library(&["libwebkit2gtk-4.1.so.0", "libwebkit2gtk-4.0.so.0", "libwebkit2gtk-4.1.so", "libwebkit2gtk-4.0.so"])
        .ok_or_else(|| "WebKitGTK was not found. Install libwebkit2gtk-4.1-0 (Debian/Ubuntu) or webkit2gtk4.1 (Fedora) and try again.".to_string())?;
    handles.push(webkit);
    let jsc = open_library(&["libjavascriptcoregtk-4.1.so.0", "libjavascriptcoregtk-4.0.so.0"])
        .ok_or_else(|| "JavaScriptCore for WebKitGTK was not found.".to_string())?;
    handles.push(jsc);
    let api = bind_api(&handles)?;
    let filter_api = optional_filter_api(&handles);

    unsafe {
        if (api.gtk_init_check)(ptr::null_mut(), ptr::null_mut()) == 0 {
            return Err("cannot open a window: no display was found".to_string());
        }

        let data_root = gui_core::data_dir();
        let core = Core::new(data_root.clone());
        let webkit_root = data_root.join("webkit");
        if core.settings.ephemeral {
            let _ = fs::remove_dir_all(&webkit_root);
        }
        let data_path = webkit_root.join("data");
        let cache_path = webkit_root.join("cache");
        let _ = fs::create_dir_all(&data_path);
        let _ = fs::create_dir_all(&cache_path);
        let data_key = cstr("base-data-directory");
        let data_value = cstr(&data_path.to_string_lossy());
        let cache_key = cstr("base-cache-directory");
        let cache_value = cstr(&cache_path.to_string_lossy());
        let manager = (api.webkit_website_data_manager_new)(
            data_key.as_ptr(), data_value.as_ptr(), cache_key.as_ptr(), cache_value.as_ptr(),
            ptr::null::<c_char>(),
        );
        if manager.is_null() {
            return Err("WebKitGTK could not create its data manager".to_string());
        }
        let context = (api.webkit_web_context_new_with_website_data_manager)(manager);
        (api.g_object_unref)(manager);
        if context.is_null() {
            return Err("WebKitGTK could not create its browser context".to_string());
        }

        let window = (api.gtk_window_new)(0);
        let box_ = (api.gtk_box_new)(1, 0);
        (api.gtk_container_add)(window, box_);
        let title = cstr("Alice");
        (api.gtk_window_set_title)(window, title.as_ptr());
        (api.gtk_window_set_default_size)(window, 1200, 800);

        let chrome_view = make_view(&api, context);
        let app_ptr = Box::into_raw(Box::new(App {
            api,
            window,
            box_,
            chrome_view,
            chrome_h: gui_core::TOOLBAR_H,
            views: Vec::new(),
            context,
            core,
            filters: Vec::new(),
            filter_api,
            blocker_lists: Vec::new(),
            blocker_pending: 0,
            download_paths: Vec::new(),
            _filter_store: ptr::null_mut(),
        }));
        APP.with(|cell| cell.set(app_ptr));
        let app = &mut *app_ptr;

        (app.api.gtk_box_pack_start)(app.box_, app.chrome_view, 0, 0, 0);
        (app.api.gtk_widget_set_size_request)(app.chrome_view, -1, gui_core::TOOLBAR_H);
        (app.api.gtk_widget_set_hexpand)(app.chrome_view, 1);
        let manager = (app.api.webkit_web_view_get_user_content_manager)(app.chrome_view);
        connect_script_message(&app.api, manager, 0);
        add_user_script(&app.api, manager, &gui_core::bridge_script(false), USER_SCRIPT_TOP_FRAME);
        let destroy: unsafe extern "C" fn(Obj, usize) = on_destroy;
        connect(&app.api, app.window, "destroy", handler_pointer(destroy as *const ()), 0);
        let download: unsafe extern "C" fn(Obj, Obj, usize) = on_download_started;
        connect(&app.api, app.context, "download-started", handler_pointer(download as *const ()), 0);
        (app.api.gtk_widget_show_all)(app.window);
        (app.api.gtk_window_maximize)(app.window);
        let chrome_html = cstr(gui_core::CHROME_HTML);
        (app.api.webkit_web_view_load_html)(app.chrome_view, chrome_html.as_ptr(), ptr::null());
        app.start_blocker(&data_root);

        let effects = app.core.open_tab(target.unwrap_or(""), true);
        app.run(effects);
        (app.api.gtk_main)();
    }
    Ok(())
}

unsafe extern "C" fn on_destroy(_widget: Obj, _data: usize) {
    if let Some(app) = app() {
        unsafe { (app.api.gtk_main_quit)() };
    }
}

unsafe extern "C" fn on_script_message(_manager: Obj, result: Obj, _data: usize) {
    let Some(app) = app() else { return };
    if result.is_null() {
        return;
    }
    unsafe {
        let value = (app.api.webkit_javascript_result_get_js_value)(result);
        if value.is_null() {
            return;
        }
        let raw = (app.api.jsc_value_to_string)(value);
        if raw.is_null() {
            return;
        }
        let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
        (app.api.g_free)(raw as *mut c_void);
        let effects = app.core.handle(&text);
        app.run(effects);
    }
}

unsafe extern "C" fn on_load_changed(view: View, event: c_int, data: usize) {
    let Some(app) = app() else { return };
    unsafe {
        if event == 2 {
            let uri = read_cstr((app.api.webkit_web_view_get_uri)(view));
            let effects = app.core.page_started(data, &uri);
            app.run(effects);
        } else if event == 3 {
            let uri = read_cstr((app.api.webkit_web_view_get_uri)(view));
            let title = read_cstr((app.api.webkit_web_view_get_title)(view));
            let can_back = (app.api.webkit_web_view_can_go_back)(view) != 0;
            let can_forward = (app.api.webkit_web_view_can_go_forward)(view) != 0;
            let effects = app.core.page_finished(data, &uri, &title, can_back, can_forward);
            app.run(effects);
        }
    }
}

unsafe extern "C" fn on_title_changed(view: View, _param: Obj, data: usize) {
    let Some(app) = app() else { return };
    unsafe {
        let title = read_cstr((app.api.webkit_web_view_get_title)(view));
        let effects = app.core.page_title(data, &title);
        app.run(effects);
    }
}

unsafe extern "C" fn on_decide_policy(view: View, decision: Obj, decision_type: c_int, data: usize) -> c_int {
    let _ = view;
    let Some(app) = app() else { return 1 };
    if data == 0 {
        // The chrome web view only ever shows the bundled HTML.
        return 1;
    }
    unsafe {
        if decision_type == 0 || decision_type == 1 {
            let action = (app.api.webkit_navigation_policy_decision_get_navigation_action)(decision);
            let request = if action.is_null() {
                ptr::null_mut()
            } else {
                (app.api.webkit_navigation_action_get_request)(action)
            };
            let uri = if request.is_null() {
                String::new()
            } else {
                read_cstr((app.api.webkit_uri_request_get_uri)(request))
            };
            if decision_type == 1 {
                (app.api.webkit_policy_decision_ignore)(decision);
                if uri.starts_with("http://") || uri.starts_with("https://") {
                    let effects = app.core.handle(&format!("opennew:{uri}"));
                    app.run(effects);
                }
                return 0;
            }
            let Some(parsed) = Url::parse(&uri) else { return 1 };
            let scheme = parsed.scheme.as_str().to_string();
            if scheme == "http" || scheme == "https" {
                match app.core.preview(&parsed) {
                    NavPolicy::Allow => return 1,
                    NavPolicy::Rewrite(_) | NavPolicy::Block(_) => {
                        (app.api.webkit_policy_decision_ignore)(decision);
                        let effects = app.core.navigate_known(data, &parsed);
                        app.run(effects);
                        return 0;
                    }
                }
            }
            if scheme == "about" || scheme == "data" || scheme == "blob" {
                return 1;
            }
            if scheme == "mailto" || scheme == "tel" {
                (app.api.webkit_policy_decision_ignore)(decision);
                app.run(vec![Effect::OpenExternal(uri)]);
                return 0;
            }
        }
    }
    1
}

unsafe extern "C" fn done_callback(_source: Obj, _result: Obj, _data: Obj) {}

/// A stored list with the current content hash exists: attach it directly.
/// A miss (for example the first launch after install or a list update) saves
/// the JSON, which makes WebKit compile it in the background.
unsafe extern "C" fn on_filter_loaded(source: Obj, result: Obj, index: usize) {
    let Some(app) = app() else { return };
    let Some(api) = app.filter_api else { return };
    if source.is_null() || result.is_null() {
        return;
    }
    let filter = unsafe { (api.load_finish)(source, result, ptr::null_mut()) };
    let mut handled = false;
    if !filter.is_null() {
        app.apply_filter(filter);
        handled = true;
    } else if let Some(json) = app.blocker_lists.get(index) {
        let identifier = cstr(&gui_core::content_blocker_identifier(index, json));
        let bytes = unsafe { (api.bytes_new)(json.as_ptr() as *const c_void, json.len()) };
        if !bytes.is_null() {
            let callback: unsafe extern "C" fn(Obj, Obj, usize) = on_filter_saved;
            unsafe {
                (api.save)(source, identifier.as_ptr(), bytes, ptr::null_mut(), callback, bytes as usize);
            }
            handled = true;
        }
    }
    if handled {
        app.blocker_pending = app.blocker_pending.saturating_sub(1);
        if app.blocker_pending == 0 {
            // The rule JSON is no longer needed once every list is attached
            // or handed to WebKit; saved lists keep their own GBytes copy.
            app.blocker_lists = Vec::new();
        }
    }
}

unsafe extern "C" fn on_filter_saved(source: Obj, result: Obj, data: usize) {
    let Some(app) = app() else { return };
    let Some(api) = app.filter_api else { return };
    unsafe {
        let bytes = data as Obj;
        let mut error: *mut c_void = ptr::null_mut();
        let filter = (api.save_finish)(source, result, &mut error);
        if !error.is_null() {
            (api.error_free)(error);
        }
        if !bytes.is_null() {
            (api.bytes_unref)(bytes);
        }
        if !filter.is_null() {
            app.apply_filter(filter);
        }
    }
}

unsafe extern "C" fn on_download_started(_context: Obj, download: Obj, _data: usize) {
    let Some(app) = app() else { return };
    let callback: unsafe extern "C" fn(Obj, *const c_char, usize) -> c_int = on_download_destination;
    let finished: unsafe extern "C" fn(Obj, usize) = on_download_finished;
    let failed: unsafe extern "C" fn(Obj, Obj, usize) = on_download_failed;
    unsafe {
        connect(&app.api, download, "decide-destination", handler_pointer(callback as *const ()), 0);
        connect(&app.api, download, "finished", handler_pointer(finished as *const ()), 0);
        connect(&app.api, download, "failed", handler_pointer(failed as *const ()), 0);
    }
}

unsafe extern "C" fn on_download_destination(
    download: Obj,
    suggested: *const c_char,
    _data: usize,
) -> c_int {
    let Some(app) = app() else { return 0 };
    unsafe {
        let name = read_cstr(suggested);
        let path = gui_core::unique_download_path(&gui_core::download_dir(), &name);
        let path_text = path.to_string_lossy().to_string();
        app.download_paths.retain(|(object, _)| *object != download as usize);
        app.download_paths.push((download as usize, path_text.clone()));
        let destination = cstr(&path_text);
        // WebKitGTK 4.x takes a destination URI; newer builds also accept a
        // plain path, older ones need the file:// form.
        let uri = (app.api.g_filename_to_uri)(destination.as_ptr(), ptr::null(), ptr::null_mut());
        let target = if uri.is_null() { destination.as_ptr() } else { uri };
        (app.api.webkit_download_set_destination)(download, target);
        if !uri.is_null() {
            (app.api.g_free)(uri as *mut c_void);
        }
        let effects = app.core.record_download(&path);
        app.run(effects);
    }
    1
}

unsafe fn finish_gtk_download(download: Obj, ok: bool) {
    let Some(app) = app() else { return };
    let Some(path) = app.take_download_path(download) else { return };
    let effects = if ok {
        app.core.finish_download(&path)
    } else {
        app.core.fail_download(&path)
    };
    app.run(effects);
}

unsafe extern "C" fn on_download_finished(download: Obj, _data: usize) {
    unsafe { finish_gtk_download(download, true) };
}

unsafe extern "C" fn on_download_failed(download: Obj, _error: Obj, _data: usize) {
    unsafe { finish_gtk_download(download, false) };
}

impl App {
    fn take_download_path(&mut self, download: Obj) -> Option<String> {
        let at = self
            .download_paths
            .iter()
            .position(|(object, _)| *object == download as usize)?;
        Some(self.download_paths.remove(at).1)
    }

    fn start_blocker(&mut self, data_root: &std::path::Path) {
        let Some(api) = self.filter_api else { return };
        let dir = data_root.join("webkit").join("filters");
        let _ = fs::create_dir_all(&dir);
        let path = cstr(&dir.to_string_lossy());
        let store = unsafe { (api.store_new)(path.as_ptr()) };
        if store.is_null() {
            return;
        }
        self._filter_store = store;
        self.blocker_lists = gui_core::bundled_content_blocker();
        self.blocker_pending = self.blocker_lists.len();
        let callback: unsafe extern "C" fn(Obj, Obj, usize) = on_filter_loaded;
        for (index, json) in self.blocker_lists.iter().enumerate() {
            let identifier = cstr(&gui_core::content_blocker_identifier(index, json));
            unsafe {
                (api.load)(store, identifier.as_ptr(), ptr::null_mut(), callback, index);
            }
        }
    }

    fn apply_filter(&mut self, filter: Obj) {
        let Some(api) = self.filter_api else { return };
        self.filters.push(filter);
        for (_, view) in &self.views {
            let manager = unsafe { (self.api.webkit_web_view_get_user_content_manager)(*view) };
            if !manager.is_null() {
                unsafe { (api.add_filter)(manager, filter) };
            }
        }
    }

    fn view(&self, id: usize) -> Option<View> {
        self.views.iter().find(|(view_id, _)| *view_id == id).map(|(_, view)| *view)
    }

    fn js(&self, view: View, script: &str) {
        let Ok(source) = CString::new(script) else { return };
        unsafe {
            let callback: unsafe extern "C" fn(Obj, Obj, Obj) = done_callback;
            (self.api.webkit_web_view_run_javascript)(
                view,
                source.as_ptr(),
                ptr::null_mut(),
                handler_pointer(callback as *const ()),
                ptr::null_mut(),
            );
        }
    }

    fn sync(&mut self) {
        let json = self.core.chrome_json();
        self.js(self.chrome_view, &format!("window.aliceState && window.aliceState({json})"));
        let height = self.core.chrome_height();
        if height != self.chrome_h {
            self.chrome_h = height;
            unsafe { (self.api.gtk_widget_set_size_request)(self.chrome_view, -1, height) };
        }
        let title = self.core.active_tab().map(|tab| tab.title.clone()).unwrap_or_default();
        let window_title = if title.is_empty() || title == "New Tab" {
            "Alice".to_string()
        } else {
            format!("{title} — Alice")
        };
        if let Ok(text) = CString::new(window_title) {
            unsafe { (self.api.gtk_window_set_title)(self.window, text.as_ptr()) };
        }
    }

    fn open_external(&self, target: &str) {
        use std::process::Command;
        let allowed = target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
            || target.starts_with("tel:")
            || target.starts_with('/');
        if !allowed || target.len() > 4096 {
            return;
        }
        if Command::new("xdg-open").arg(target).spawn().is_err() {
            let _ = Command::new("gio").args(["open", target]).spawn();
        }
    }

    fn add_tab(&mut self, id: usize) {
        unsafe {
            let view = make_view(&self.api, self.context);
            let manager = (self.api.webkit_web_view_get_user_content_manager)(view);
            connect_script_message(&self.api, manager, id);
            add_user_script(&self.api, manager, &gui_core::bridge_script(true), USER_SCRIPT_TOP_FRAME);
            add_user_script(&self.api, manager, crate::gui::YOUTUBE_ADS, USER_SCRIPT_ALL_FRAMES);
            let load: unsafe extern "C" fn(View, c_int, usize) = on_load_changed;
            let title: unsafe extern "C" fn(View, Obj, usize) = on_title_changed;
            let policy: unsafe extern "C" fn(View, Obj, c_int, usize) -> c_int = on_decide_policy;
            connect(&self.api, view, "load-changed", handler_pointer(load as *const ()), id);
            connect(&self.api, view, "notify::title", handler_pointer(title as *const ()), id);
            connect(&self.api, view, "decide-policy", handler_pointer(policy as *const ()), id);
            if let Some(filter_api) = self.filter_api {
                for filter in &self.filters {
                    (filter_api.add_filter)(manager, *filter);
                }
            }
            (self.api.gtk_box_pack_start)(self.box_, view, 1, 1, 0);
            (self.api.webkit_web_view_set_zoom_level)(view, gui_core::DEFAULT_ZOOM);
            self.views.push((id, view));
        }
    }

    fn remove_tab(&mut self, id: usize) {
        if let Some(index) = self.views.iter().position(|(view_id, _)| *view_id == id) {
            let (_, view) = self.views.remove(index);
            unsafe { (self.api.gtk_widget_destroy)(view) };
        }
    }

    fn show_tab(&mut self, id: usize) {
        for (view_id, view) in &self.views {
            unsafe {
                if *view_id == id {
                    (self.api.gtk_widget_show)(*view);
                } else {
                    (self.api.gtk_widget_hide)(*view);
                }
            }
        }
    }

    pub fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::AddTab(id) => self.add_tab(id),
                Effect::RemoveTab(id) => self.remove_tab(id),
                Effect::ShowTab(id) => self.show_tab(id),
                Effect::LoadUrl(id, url) => {
                    if let Some(view) = self.view(id) {
                        let text = cstr(&url);
                        unsafe { (self.api.webkit_web_view_load_uri)(view, text.as_ptr()) };
                    }
                }
                Effect::LoadHtml(id, html) => {
                    if let Some(view) = self.view(id) {
                        let text = cstr(&html);
                        unsafe { (self.api.webkit_web_view_load_html)(view, text.as_ptr(), ptr::null()) };
                    }
                }
                Effect::Back(id) => {
                    if let Some(view) = self.view(id) {
                        unsafe { (self.api.webkit_web_view_go_back)(view) };
                    }
                }
                Effect::Forward(id) => {
                    if let Some(view) = self.view(id) {
                        unsafe { (self.api.webkit_web_view_go_forward)(view) };
                    }
                }
                Effect::Reload(id) => {
                    if let Some(view) = self.view(id) {
                        unsafe { (self.api.webkit_web_view_reload)(view) };
                    }
                }
                Effect::Stop(id) => {
                    if let Some(view) = self.view(id) {
                        unsafe { (self.api.webkit_web_view_stop_loading)(view) };
                    }
                }
                Effect::Zoom(id, zoom) => {
                    if let Some(view) = self.view(id) {
                        unsafe { (self.api.webkit_web_view_set_zoom_level)(view, zoom) };
                    }
                }
                Effect::Find(id) => {
                    if let Some(view) = self.view(id) {
                        self.js(view, gui_core::FIND_SCRIPT);
                    }
                }
                Effect::InjectCss(id, css) => {
                    if let Some(view) = self.view(id) {
                        self.js(view, &gui_core::cosmetic_script(&css));
                    }
                }
                Effect::SyncChrome => self.sync(),
                Effect::FocusAddress => {
                    self.js(self.chrome_view, "window.aliceFocusAddress && window.aliceFocusAddress()");
                }
                Effect::OpenExternal(target) => self.open_external(&target),
                Effect::Quit => unsafe { (self.api.gtk_main_quit)() },
            }
        }
    }
}
