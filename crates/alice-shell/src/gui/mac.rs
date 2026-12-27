//! macOS backend: AppKit window and WKWebView web views through the system
//! Objective-C runtime. No external crates and no link-time UI frameworks are
//! needed beyond the libraries every Mac provides.

#![allow(non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::sync::Mutex;

use alice_core::Url;

use crate::gui_core::{self, Core, Effect, NavPolicy};

type Id = *mut c_void;
type Sel = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect { x, y, w, h }
}

const CMD: u64 = 1 << 20;
const SHIFT: u64 = 1 << 17;
const CTRL: u64 = 1 << 18;

// libSystem is always linked by std, so these symbols need no `#[link]` (an
// explicit `#[link(name = "System")]` adds a duplicate `-lSystem`).
extern "C" {
    // `dispatch_get_main_queue()` is an inline header function on Apple
    // platforms; the exported main queue object is `_dispatch_main_q`.
    static _dispatch_main_q: c_void;
    fn dispatch_async(queue: *mut c_void, block: *const c_void);
}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
    fn objc_registerClassPair(cls: Id);
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    static _NSConcreteGlobalBlock: c_void;
}

fn cstr(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

unsafe fn class(name: &str) -> Id {
    unsafe {
        let c = cstr(name);
        objc_getClass(c.as_ptr())
    }
}

unsafe fn sel(name: &str) -> Sel {
    unsafe {
        let c = cstr(name);
        sel_registerName(c.as_ptr())
    }
}

unsafe fn msg_send_address() -> *const c_void {
    let symbol: unsafe extern "C" fn() = objc_msgSend;
    unsafe { std::mem::transmute(symbol) }
}

unsafe fn send<T>(obj: Id, name: &str) -> T {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> T = std::mem::transmute(msg_send_address());
        f(obj, sel(name))
    }
}

unsafe fn send1<T, A>(obj: Id, name: &str, a: A) -> T {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A) -> T = std::mem::transmute(msg_send_address());
        f(obj, sel(name), a)
    }
}

unsafe fn send2<T, A, B>(obj: Id, name: &str, a: A, b: B) -> T {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B) -> T = std::mem::transmute(msg_send_address());
        f(obj, sel(name), a, b)
    }
}

unsafe fn send3<T, A, B, C>(obj: Id, name: &str, a: A, b: B, c: C) -> T {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B, C) -> T = std::mem::transmute(msg_send_address());
        f(obj, sel(name), a, b, c)
    }
}

unsafe fn send4<T, A, B, C, D>(obj: Id, name: &str, a: A, b: B, c: C, d: D) -> T {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, A, B, C, D) -> T = std::mem::transmute(msg_send_address());
        f(obj, sel(name), a, b, c, d)
    }
}

unsafe fn ns_string(text: &str) -> Id {
    let c = cstr(text);
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(msg_send_address());
        f(class("NSString"), sel("stringWithUTF8String:"), c.as_ptr())
    }
}

unsafe fn read_ns_string(value: Id) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe {
        let pointer: *const c_char = send(value, "UTF8String");
        if pointer.is_null() {
            String::new()
        } else {
            CStr::from_ptr(pointer).to_string_lossy().into_owned()
        }
    }
}

unsafe fn alloc_init(cls_name: &str) -> Id {
    unsafe {
        let allocated: Id = send(class(cls_name), "alloc");
        send(allocated, "init")
    }
}

unsafe fn view_bounds(view: Id) -> NSRect {
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            let source: unsafe extern "C" fn() = objc_msgSend_stret;
            let raw: *const c_void = std::mem::transmute(source);
            let f: unsafe extern "C" fn(*mut NSRect, Id, Sel) = std::mem::transmute(raw);
            let mut bounds = rect(0.0, 0.0, 0.0, 0.0);
            f(&mut bounds, view, sel("bounds"));
            bounds
        }
        #[cfg(target_arch = "aarch64")]
        {
            let f: unsafe extern "C" fn(Id, Sel) -> NSRect = std::mem::transmute(msg_send_address());
            f(view, sel("bounds"))
        }
    }
}

fn with_pool<R>(work: impl FnOnce() -> R) -> R {
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = work();
        objc_autoreleasePoolPop(pool);
        result
    }
}

macro_rules! imp {
    ($function:expr) => {{
        let pointer: *const () = $function as *const ();
        pointer as *const c_void
    }};
}

#[repr(C)]
struct BlockDescriptor {
    reserved: u64,
    size: u64,
}

/// A global Objective-C block with no captured values. Completion handlers
/// (content rule list compile) get this pointer; WebKit may copy it, and a
/// global block copies as itself.
#[repr(C)]
struct BlockLiteral {
    isa: *const c_void,
    flags: u32,
    reserved: u32,
    invoke: *const c_void,
    descriptor: *const BlockDescriptor,
}

unsafe impl Sync for BlockLiteral {}

const BLOCK_IS_GLOBAL: u32 = 0x1000_0000;

static RULE_BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<BlockLiteral>() as u64,
};

static RULE_BLOCK: BlockLiteral = BlockLiteral {
    isa: std::ptr::addr_of!(_NSConcreteGlobalBlock).cast::<c_void>(),
    flags: BLOCK_IS_GLOBAL,
    reserved: 0,
    invoke: on_rules_compiled as *const () as *const c_void,
    descriptor: std::ptr::addr_of!(RULE_BLOCK_DESCRIPTOR),
};

/// WebKit may call compile completion handlers off the main thread. Finished
/// rule lists wait here (retained) until the main queue applies them.
static PENDING_RULES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

static MAIN_BLOCK: BlockLiteral = BlockLiteral {
    isa: std::ptr::addr_of!(_NSConcreteGlobalBlock).cast::<c_void>(),
    flags: BLOCK_IS_GLOBAL,
    reserved: 0,
    invoke: on_rules_main as *const () as *const c_void,
    descriptor: std::ptr::addr_of!(RULE_BLOCK_DESCRIPTOR),
};

/// Already-stored lists (retained) or misses (0) wait here until the main
/// queue attaches or compiles them. Lookups run one at a time.
static PENDING_LOOKUPS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static BLOCKER_QUEUE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static CURRENT_BLOCKER: Mutex<Option<(String, String)>> = Mutex::new(None);

static LOOKUP_BLOCK: BlockLiteral = BlockLiteral {
    isa: std::ptr::addr_of!(_NSConcreteGlobalBlock).cast::<c_void>(),
    flags: BLOCK_IS_GLOBAL,
    reserved: 0,
    invoke: on_rules_lookup as *const () as *const c_void,
    descriptor: std::ptr::addr_of!(RULE_BLOCK_DESCRIPTOR),
};

fn main_queue() -> *mut c_void {
    std::ptr::addr_of!(_dispatch_main_q) as *mut c_void
}

/// Hand work to the main queue. The global block needs no captures.
unsafe fn enqueue_rules_on_main() {
    unsafe {
        dispatch_async(
            main_queue(),
            std::ptr::addr_of!(MAIN_BLOCK) as *const c_void,
        );
    }
}

struct Classes {
    handler: Id,
    nav: Id,
    controller: Id,
    delegate: Id,
    download: Id,
}

struct App {
    core: Core,
    app: Id,
    window: Id,
    content: Id,
    chrome: Id,
    handler: Id,
    nav: Id,
    _controller: Id,
    _delegate: Id,
    download_delegate: Id,
    /// WKDownload object pointer and destination path for the finish callbacks.
    download_paths: Vec<(usize, String)>,
    rule_lists: Vec<Id>,
    chrome_h: i32,
    width: f64,
    total_h: f64,
    views: Vec<(usize, Id)>,
    ephemeral: bool,
}

thread_local! {
    static APP: std::cell::Cell<*mut App> = const { std::cell::Cell::new(ptr::null_mut()) };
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

fn perform(message: &str) {
    with_pool(|| {
        if let Some(app) = app() {
            let effects = app.core.handle(message);
            app.run(effects);
        }
    });
}

fn register_class(name: &str, superclass: &str, methods: &[(&str, *const c_void, &str)]) -> Id {
    unsafe {
        let base = class(superclass);
        let class_name = cstr(name);
        let cls = objc_allocateClassPair(base, class_name.as_ptr(), 0);
        for (method, implementation, types) in methods {
            let types = cstr(types);
            class_addMethod(cls, sel(method), *implementation, types.as_ptr());
        }
        objc_registerClassPair(cls);
        cls
    }
}

// MARK: - Script messages

extern "C" fn on_message(_this: Id, _cmd: Sel, _controller: Id, message: Id) {
    with_pool(|| unsafe {
        if message.is_null() {
            return;
        }
        let body: Id = send(message, "body");
        let text = read_ns_string(body);
        if text.starts_with("width:") || text.starts_with("size:") {
            if let Some(app) = app() {
                app.layout();
            }
            return;
        }
        if text.is_empty() {
            return;
        }
        perform(&text);
    });
}

// MARK: - Navigation delegate

unsafe fn call_decision_value(block: *mut c_void, value: i64) {
    if block.is_null() {
        return;
    }
    unsafe {
        let invoke: unsafe extern "C" fn(*mut c_void, i64) =
            std::mem::transmute(*((block as *const *const c_void).add(2)));
        invoke(block, value);
    }
}

unsafe fn call_decision(block: *mut c_void, allow: bool) {
    call_decision_value(block, if allow { 1 } else { 0 });
}

/// Content rule lists compiled in the background are handed back here on an
/// arbitrary queue: retain the list, queue it, and let the main thread apply it.
extern "C" fn on_rules_compiled(_block: *const BlockLiteral, rule_list: Id, _error: Id) {
    with_pool(|| unsafe {
        if rule_list.is_null() {
            return;
        }
        let _: Id = send(rule_list, "retain");
        if let Ok(mut pending) = PENDING_RULES.lock() {
            pending.push(rule_list as usize);
        }
        enqueue_rules_on_main();
    });
}

/// Lookup completion: a stored list is retained, a miss is marked with 0.
/// Both go to the main queue, because store calls must run on the main thread.
extern "C" fn on_rules_lookup(_block: *const BlockLiteral, rule_list: Id, _error: Id) {
    with_pool(|| unsafe {
        let item = if rule_list.is_null() {
            0usize
        } else {
            let _: Id = send(rule_list, "retain");
            rule_list as usize
        };
        if let Ok(mut pending) = PENDING_LOOKUPS.lock() {
            pending.push(item);
        }
        enqueue_rules_on_main();
    });
}

/// Compile the list whose lookup just missed.
unsafe fn compile_current_blocker() {
    let current = match CURRENT_BLOCKER.lock() {
        Ok(mut guard) => guard.take(),
        Err(_) => None,
    };
    let Some((identifier, json)) = current else { return };
    unsafe {
        let store: Id = send(class("WKContentRuleListStore"), "defaultStore");
        if store.is_null() {
            return;
        }
        send3::<(), Id, Id, *const c_void>(
            store,
            "compileContentRuleListForIdentifier:encodedContentRuleList:completionHandler:",
            ns_string(&identifier),
            ns_string(&json),
            std::ptr::addr_of!(RULE_BLOCK) as *const c_void,
        );
    }
}

/// Start the lookup for the next queued list, if any.
unsafe fn start_next_lookup() {
    let next = match BLOCKER_QUEUE.lock() {
        Ok(mut queue) if !queue.is_empty() => Some(queue.remove(0)),
        _ => None,
    };
    let Some((identifier, json)) = next else { return };
    match CURRENT_BLOCKER.lock() {
        Ok(mut current) => *current = Some((identifier.clone(), json)),
        Err(_) => return,
    }
    unsafe {
        let store: Id = send(class("WKContentRuleListStore"), "defaultStore");
        if store.is_null() {
            return;
        }
        send2::<(), Id, *const c_void>(
            store,
            "lookUpContentRuleListForIdentifier:completionHandler:",
            ns_string(&identifier),
            std::ptr::addr_of!(LOOKUP_BLOCK) as *const c_void,
        );
    }
}

/// Main-thread half: attach each found or finished list to every open web
/// view's user content controller and store it for tabs created later.
extern "C" fn on_rules_main(_block: *const BlockLiteral) {
    with_pool(|| unsafe {
        let Some(app) = app() else { return };
        let rules: Vec<usize> = match PENDING_RULES.lock() {
            Ok(mut pending) => pending.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for rule in rules {
            app.add_rule_list(rule as Id);
        }
        let lookups: Vec<usize> = match PENDING_LOOKUPS.lock() {
            Ok(mut pending) => pending.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for item in lookups {
            if item != 0 {
                app.add_rule_list(item as Id);
            } else {
                compile_current_blocker();
            }
            start_next_lookup();
        }
    });
}

/// Decide what to do with a navigation response: a file the web view cannot
/// show, or a Content-Disposition attachment, becomes a WKDownload when the
/// system offers WKDownload (macOS 11.3 and later).
extern "C" fn on_decide_response(_this: Id, _cmd: Sel, _webview: Id, response: Id, block: *mut c_void) {
    with_pool(|| unsafe {
        if response.is_null() || block.is_null() || class("WKDownload").is_null() {
            call_decision(block, true);
            return;
        }
        let main_frame: bool = send(response, "isForMainFrame");
        if !main_frame {
            call_decision(block, true);
            return;
        }
        let can_show: bool = send(response, "canShowMIMEType");
        let mut download = !can_show;
        if !download {
            let url_response: Id = send(response, "response");
            if !url_response.is_null() {
                let responds: bool = send1::<bool, Sel>(
                    url_response,
                    "respondsToSelector:",
                    sel("allHeaderFields"),
                );
                if responds {
                    let headers: Id = send(url_response, "allHeaderFields");
                    if !headers.is_null() {
                        let value: Id =
                            send1::<Id, Id>(headers, "objectForKey:", ns_string("Content-Disposition"));
                        let disposition = read_ns_string(value).to_ascii_lowercase();
                        if disposition.contains("attachment") {
                            download = true;
                        }
                    }
                }
            }
        }
        call_decision_value(block, if download { 2 } else { 1 });
    });
}

extern "C" fn on_became_download(_this: Id, _cmd: Sel, _webview: Id, _response: Id, download: Id) {
    with_pool(|| unsafe {
        let Some(app) = app() else { return };
        if !download.is_null() {
            send1::<(), Id>(download, "setDelegate:", app.download_delegate);
        }
    });
}

extern "C" fn on_download_destination(
    _this: Id,
    _cmd: Sel,
    download: Id,
    _response: Id,
    suggested: Id,
    block: *mut c_void,
) {
    with_pool(|| unsafe {
        if block.is_null() {
            return;
        }
        let name = read_ns_string(suggested);
        let path = gui_core::unique_download_path(&gui_core::download_dir(), &name);
        let path_text = path.to_string_lossy().to_string();
        let url: Id = send1(
            class("NSURL"),
            "fileURLWithPath:",
            ns_string(&path_text),
        );
        let invoke: unsafe extern "C" fn(*mut c_void, Id) =
            std::mem::transmute(*((block as *const *const c_void).add(2)));
        if url.is_null() {
            invoke(block, ptr::null_mut());
            return;
        }
        invoke(block, url);
        if let Some(app) = app() {
            if !download.is_null() {
                app.download_paths.retain(|(object, _)| *object != download as usize);
                app.download_paths.push((download as usize, path_text));
            }
            let effects = app.core.record_download(&path);
            app.run(effects);
        }
    });
}

extern "C" fn on_became_download_action(
    _this: Id,
    _cmd: Sel,
    _webview: Id,
    _action: Id,
    download: Id,
) {
    with_pool(|| unsafe {
        let Some(app) = app() else { return };
        if !download.is_null() {
            send1::<(), Id>(download, "setDelegate:", app.download_delegate);
        }
    });
}

fn finish_mac_download(download: Id, ok: bool) {
    with_pool(|| {
        let Some(app) = app() else { return };
        let Some(at) = app
            .download_paths
            .iter()
            .position(|(object, _)| *object == download as usize)
        else {
            return;
        };
        let (_, path) = app.download_paths.remove(at);
        let effects = if ok {
            app.core.finish_download(&path)
        } else {
            app.core.fail_download(&path)
        };
        app.run(effects);
    });
}

extern "C" fn on_download_finish(_this: Id, _cmd: Sel, download: Id) {
    finish_mac_download(download, true);
}

extern "C" fn on_download_failed(_this: Id, _cmd: Sel, download: Id, _error: Id, _resume: Id) {
    finish_mac_download(download, false);
}

extern "C" fn on_decide_policy(_this: Id, _cmd: Sel, webview: Id, action: Id, block: *mut c_void) {
    with_pool(|| unsafe {
        let Some(app) = app() else {
            call_decision(block, true);
            return;
        };
        let tab_id = app
            .views
            .iter()
            .find(|(_, view)| *view == webview)
            .map(|(id, _)| *id);
        let Some(tab_id) = tab_id else {
            call_decision(block, true);
            return;
        };
        let action_null = action.is_null();
        // A link with the download attribute asks WebKit to download it
        // (macOS 11.3+). Turn that action into a WKDownload right here.
        if !action_null
            && !class("WKDownload").is_null()
            && send1::<bool, Sel>(action, "respondsToSelector:", sel("shouldPerformDownload"))
            && send::<bool>(action, "shouldPerformDownload")
        {
            call_decision_value(block, 2);
            return;
        }
        let target_frame: Id = if action_null { ptr::null_mut() } else { send(action, "targetFrame") };
        let request: Id = if action_null { ptr::null_mut() } else { send(action, "request") };
        let url: Id = if request.is_null() { ptr::null_mut() } else { send(request, "URL") };
        let uri = read_ns_string(url);
        let navigation_type: i64 = if action_null { 5 } else { send(action, "navigationType") };

        if !action_null && target_frame.is_null() {
            // A new window (target=_blank or window.open): open it as a tab.
            call_decision(block, false);
            if uri.starts_with("http://") || uri.starts_with("https://") {
                let effects = app.core.handle(&format!("opennew:{uri}"));
                app.run(effects);
            }
            return;
        }

        let Some(parsed) = Url::parse(&uri) else {
            call_decision(block, true);
            return;
        };
        let scheme = parsed.scheme.as_str().to_string();
        if scheme != "http" && scheme != "https" {
            if scheme == "about" || scheme == "data" || scheme == "blob" {
                call_decision(block, true);
            } else {
                call_decision(block, false);
                if scheme == "mailto" || scheme == "tel" {
                    app.run(vec![Effect::OpenExternal(uri)]);
                }
            }
            return;
        }
        if navigation_type == 2 || navigation_type == 3 || navigation_type == 4 {
            // Back, forward and reload keep the web view's own history.
            call_decision(block, true);
            return;
        }
        match app.core.preview(&parsed) {
            NavPolicy::Allow => call_decision(block, true),
            NavPolicy::Rewrite(_) | NavPolicy::Block(_) => {
                call_decision(block, false);
                let effects = app.core.navigate_known(tab_id, &parsed);
                app.run(effects);
            }
        }
    });
}

extern "C" fn on_did_start(_this: Id, _cmd: Sel, webview: Id, _navigation: Id) {
    with_pool(|| unsafe {
        let Some(app) = app() else { return };
        let Some(tab_id) = app.views.iter().find(|(_, view)| *view == webview).map(|(id, _)| *id) else {
            return;
        };
        let url: Id = send(webview, "URL");
        let uri = read_ns_string(send(url, "absoluteString"));
        let effects = app.core.page_started(tab_id, &uri);
        app.run(effects);
    });
}

extern "C" fn on_did_finish(_this: Id, _cmd: Sel, webview: Id, _navigation: Id) {
    with_pool(|| unsafe {
        let Some(app) = app() else { return };
        let Some(tab_id) = app.views.iter().find(|(_, view)| *view == webview).map(|(id, _)| *id) else {
            return;
        };
        let url: Id = send(webview, "URL");
        let uri = read_ns_string(send(url, "absoluteString"));
        let title = read_ns_string(send(webview, "title"));
        let can_back = send::<bool>(webview, "canGoBack");
        let can_forward = send::<bool>(webview, "canGoForward");
        let effects = app.core.page_finished(tab_id, &uri, &title, can_back, can_forward);
        app.run(effects);
    });
}

extern "C" fn app_should_terminate(_this: Id, _cmd: Sel, _sender: Id) -> i8 {
    1
}

// MARK: - Menu actions

extern "C" fn act_new_tab(_this: Id, _cmd: Sel, _sender: Id) {
    perform("newtab");
}
extern "C" fn act_close_tab(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:closetab");
}
extern "C" fn act_reopen_tab(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:reopen");
}
extern "C" fn act_reload(_this: Id, _cmd: Sel, _sender: Id) {
    perform("reload");
}
extern "C" fn act_back(_this: Id, _cmd: Sel, _sender: Id) {
    perform("back");
}
extern "C" fn act_forward(_this: Id, _cmd: Sel, _sender: Id) {
    perform("forward");
}
extern "C" fn act_focus_address(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:focus");
}
extern "C" fn act_find(_this: Id, _cmd: Sel, _sender: Id) {
    perform("item:find");
}
extern "C" fn act_star(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:star");
}
extern "C" fn act_zoom_in(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:zoomin");
}
extern "C" fn act_zoom_out(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:zoomout");
}
extern "C" fn act_zoom_reset(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:zoomreset");
}
extern "C" fn act_toggle_bar(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:bar");
}
extern "C" fn act_bookmarks(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:bookmarks");
}
extern "C" fn act_downloads(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:downloads");
}
extern "C" fn act_settings(_this: Id, _cmd: Sel, _sender: Id) {
    perform("item:settings");
}
extern "C" fn act_next_tab(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:nexttab");
}
extern "C" fn act_previous_tab(_this: Id, _cmd: Sel, _sender: Id) {
    perform("cmd:prevtab");
}

unsafe fn menu_item(title: &str, action: &str, key: &str, modifiers: u64, target: Id) -> Id {
    unsafe {
        let allocated: Id = send(class("NSMenuItem"), "alloc");
        let item: Id = send3(
            allocated,
            "initWithTitle:action:keyEquivalent:",
            ns_string(title),
            if action.is_empty() { ptr::null() } else { sel(action) },
            ns_string(key),
        );
        if !target.is_null() {
            send1::<(), Id>(item, "setTarget:", target);
        }
        if modifiers != 0 {
            send1::<(), u64>(item, "setKeyEquivalentModifierMask:", modifiers);
        }
        item
    }
}

unsafe fn add_item(menu: Id, title: &str, action: &str, key: &str, modifiers: u64, target: Id) {
    unsafe {
        let item = menu_item(title, action, key, modifiers, target);
        send1::<(), Id>(menu, "addItem:", item);
    }
}

unsafe fn add_separator(menu: Id) {
    unsafe {
        let item: Id = send(class("NSMenuItem"), "separatorItem");
        send1::<(), Id>(menu, "addItem:", item);
    }
}

unsafe fn make_submenu(parent: Id) -> Id {
    unsafe {
        let menu: Id = send1(send(class("NSMenu"), "alloc"), "initWithTitle:", ns_string(""));
        send1::<(), Id>(parent, "setSubmenu:", menu);
        menu
    }
}

unsafe fn install_menu(app_id: Id, controller: Id) {
    unsafe {
        let main: Id = alloc_init("NSMenu");
        // Application menu
        let app_item = menu_item("Alice", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", app_item);
        let app_menu = make_submenu(app_item);
        add_item(app_menu, "Hide Alice", "hide:", "h", CMD, ptr::null_mut());
        add_item(app_menu, "Quit Alice", "terminate:", "q", CMD, ptr::null_mut());
        // File menu
        let file_item = menu_item("File", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", file_item);
        let file_menu = make_submenu(file_item);
        add_item(file_menu, "New Tab", "newTab:", "t", CMD, controller);
        add_item(file_menu, "Close Tab", "closeTab:", "w", CMD, controller);
        add_item(file_menu, "Reopen Closed Tab", "reopenTab:", "t", CMD | SHIFT, controller);
        add_separator(file_menu);
        add_item(file_menu, "Close Window", "performClose:", "w", CMD | SHIFT, ptr::null_mut());
        // Edit menu
        let edit_item = menu_item("Edit", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", edit_item);
        let edit_menu = make_submenu(edit_item);
        add_item(edit_menu, "Undo", "undo:", "z", CMD, ptr::null_mut());
        add_item(edit_menu, "Redo", "redo:", "z", CMD | SHIFT, ptr::null_mut());
        add_separator(edit_menu);
        add_item(edit_menu, "Cut", "cut:", "x", CMD, ptr::null_mut());
        add_item(edit_menu, "Copy", "copy:", "c", CMD, ptr::null_mut());
        add_item(edit_menu, "Paste", "paste:", "v", CMD, ptr::null_mut());
        add_item(edit_menu, "Select All", "selectAll:", "a", CMD, ptr::null_mut());
        add_separator(edit_menu);
        add_item(edit_menu, "Find in Page", "findInPage:", "f", CMD, controller);
        // View menu
        let view_item = menu_item("View", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", view_item);
        let view_menu = make_submenu(view_item);
        add_item(view_menu, "Reload Page", "reloadPage:", "r", CMD, controller);
        add_separator(view_menu);
        add_item(view_menu, "Back", "goBack:", "[", CMD, controller);
        add_item(view_menu, "Forward", "goForward:", "]", CMD, controller);
        add_separator(view_menu);
        add_item(view_menu, "Zoom In", "zoomIn:", "=", CMD, controller);
        add_item(view_menu, "Zoom Out", "zoomOut:", "-", CMD, controller);
        add_item(view_menu, "Actual Size", "zoomReset:", "0", CMD, controller);
        add_separator(view_menu);
        add_item(view_menu, "Bookmarks Bar", "toggleBookmarksBar:", "b", CMD | SHIFT, controller);
        add_item(view_menu, "Focus Address", "focusAddress:", "l", CMD, controller);
        // Bookmarks menu
        let marks_item = menu_item("Bookmarks", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", marks_item);
        let marks_menu = make_submenu(marks_item);
        add_item(marks_menu, "Bookmark This Page", "toggleBookmark:", "d", CMD, controller);
        add_item(marks_menu, "Show Bookmarks", "showBookmarks:", "o", CMD | SHIFT, controller);
        add_item(marks_menu, "Downloads", "showDownloads:", "j", CMD, controller);
        add_separator(marks_menu);
        add_item(marks_menu, "Settings", "showSettings:", ",", CMD, controller);
        // Window menu
        let window_item = menu_item("Window", "", "", 0, ptr::null_mut());
        send1::<(), Id>(main, "addItem:", window_item);
        let window_menu = make_submenu(window_item);
        add_item(window_menu, "Minimize", "performMiniaturize:", "m", CMD, ptr::null_mut());
        add_separator(window_menu);
        add_item(window_menu, "Next Tab", "nextTab:", "\t", CTRL, controller);
        add_item(window_menu, "Previous Tab", "previousTab:", "\t", CTRL | SHIFT, controller);
        send1::<(), Id>(app_id, "setMainMenu:", main);
        let window_menu_id: Id = window_menu;
        send1::<(), Id>(app_id, "setWindowsMenu:", window_menu_id);
    }
}

fn register_classes() -> Classes {
    let handler = register_class(
        "AliceMessageHandler",
        "NSObject",
        &[("userContentController:didReceiveScriptMessage:", imp!(on_message), "v@:@@")],
    );
    let nav = register_class(
        "AliceNavigationDelegate",
        "NSObject",
        &[
            (
                "webView:decidePolicyForNavigationAction:decisionHandler:",
                imp!(on_decide_policy),
                "v@:@@@?",
            ),
            ("webView:didStartProvisionalNavigation:", imp!(on_did_start), "v@:@@"),
            ("webView:didFinishNavigation:", imp!(on_did_finish), "v@:@@"),
            (
                "webView:decidePolicyForNavigationResponse:decisionHandler:",
                imp!(on_decide_response),
                "v@:@@@?",
            ),
            (
                "webView:navigationResponse:didBecomeDownload:",
                imp!(on_became_download),
                "v@:@@@",
            ),
            (
                "webView:navigationAction:didBecomeDownload:",
                imp!(on_became_download_action),
                "v@:@@@",
            ),
        ],
    );
    let controller = register_class(
        "AliceController",
        "NSObject",
        &[
            ("newTab:", imp!(act_new_tab), "v@:@"),
            ("closeTab:", imp!(act_close_tab), "v@:@"),
            ("reopenTab:", imp!(act_reopen_tab), "v@:@"),
            ("reloadPage:", imp!(act_reload), "v@:@"),
            ("goBack:", imp!(act_back), "v@:@"),
            ("goForward:", imp!(act_forward), "v@:@"),
            ("focusAddress:", imp!(act_focus_address), "v@:@"),
            ("findInPage:", imp!(act_find), "v@:@"),
            ("toggleBookmark:", imp!(act_star), "v@:@"),
            ("zoomIn:", imp!(act_zoom_in), "v@:@"),
            ("zoomOut:", imp!(act_zoom_out), "v@:@"),
            ("zoomReset:", imp!(act_zoom_reset), "v@:@"),
            ("toggleBookmarksBar:", imp!(act_toggle_bar), "v@:@"),
            ("showBookmarks:", imp!(act_bookmarks), "v@:@"),
            ("showDownloads:", imp!(act_downloads), "v@:@"),
            ("showSettings:", imp!(act_settings), "v@:@"),
            ("nextTab:", imp!(act_next_tab), "v@:@"),
            ("previousTab:", imp!(act_previous_tab), "v@:@"),
        ],
    );
    let download = register_class(
        "AliceDownloadDelegate",
        "NSObject",
        &[
            (
                "download:decideDestinationUsingResponse:suggestedFilename:completionHandler:",
                imp!(on_download_destination),
                "v@:@@@@?",
            ),
            ("downloadDidFinish:", imp!(on_download_finish), "v@:@"),
            ("download:didFailWithError:resumeData:", imp!(on_download_failed), "v@:@@@"),
        ],
    );
    register_class(
        "AliceAppDelegate",
        "NSObject",
        &[("applicationShouldTerminateAfterLastWindowClosed:", imp!(app_should_terminate), "c@:@")],
    );
    let _ = (handler, nav, controller, download);
    unsafe {
        Classes {
            handler: alloc_init("AliceMessageHandler"),
            nav: alloc_init("AliceNavigationDelegate"),
            controller: alloc_init("AliceController"),
            delegate: alloc_init("AliceAppDelegate"),
            download: alloc_init("AliceDownloadDelegate"),
        }
    }
}

impl App {
    /// Keep a compiled content rule list and attach it to the user content
    /// controller of every content web view that already exists.
    unsafe fn add_rule_list(&mut self, list: Id) {
        unsafe {
            self.rule_lists.push(list);
            for (_, view) in &self.views {
                let config: Id = send(*view, "configuration");
                if config.is_null() {
                    continue;
                }
                let ucc: Id = send(config, "userContentController");
                if !ucc.is_null() {
                    send1::<(), Id>(ucc, "addContentRuleList:", list);
                }
            }
        }
    }

    unsafe fn make_webview(&mut self, with_scripts: bool) -> Id {
        unsafe {
            let config = alloc_init("WKWebViewConfiguration");
            if with_scripts {
                let ucc = alloc_init("WKUserContentController");
                send2::<(), Id, Id>(ucc, "addScriptMessageHandler:name:", self.handler, ns_string("alice"));
                let bridge = ns_string(&gui_core::bridge_script(false));
                let script = send3::<Id, Id, i64, i64>(
                    send(class("WKUserScript"), "alloc"),
                    "initWithSource:injectionTime:forMainFrameOnly:",
                    bridge,
                    0,
                    1,
                );
                send1::<(), Id>(ucc, "addUserScript:", script);
                let youtube = ns_string(crate::gui::YOUTUBE_ADS);
                let script = send3::<Id, Id, i64, i64>(
                    send(class("WKUserScript"), "alloc"),
                    "initWithSource:injectionTime:forMainFrameOnly:",
                    youtube,
                    0,
                    1,
                );
                send1::<(), Id>(ucc, "addUserScript:", script);
                let lists = self.rule_lists.clone();
                for list in lists {
                    send1::<(), Id>(ucc, "addContentRuleList:", list);
                }
                send1::<(), Id>(config, "setUserContentController:", ucc);
            } else {
                // The chrome page needs only the script message handler.
                let ucc = alloc_init("WKUserContentController");
                send2::<(), Id, Id>(ucc, "addScriptMessageHandler:name:", self.handler, ns_string("alice"));
                send1::<(), Id>(config, "setUserContentController:", ucc);
            }
            let store: Id = if self.ephemeral {
                send(class("WKWebsiteDataStore"), "nonPersistentDataStore")
            } else {
                send(class("WKWebsiteDataStore"), "defaultDataStore")
            };
            send1::<(), Id>(config, "setWebsiteDataStore:", store);
            let view: Id = send2(
                send(class("WKWebView"), "alloc"),
                "initWithFrame:configuration:",
                rect(0.0, 0.0, self.width, 1.0),
                config,
            );
            send1::<(), Id>(view, "setNavigationDelegate:", self.nav);
            view
        }
    }

    unsafe fn add_tab(&mut self, id: usize) {
        unsafe {
            let view = self.make_webview(true);
            send1::<(), Id>(self.content, "addSubview:", view);
            // NSViewWidthSizable | NSViewHeightSizable (18): keep the page
            // view sized with the window even before chrome JS reports a width.
            send1::<(), u64>(view, "setAutoresizingMask:", 18);
            send1::<(), f64>(view, "setPageZoom:", gui_core::DEFAULT_ZOOM);
            self.views.push((id, view));
            self.frame_views();
        }
    }

    unsafe fn frame_views(&self) {
        unsafe {
            let height = (self.total_h - self.chrome_h as f64).max(0.0);
            let chrome_frame = rect(0.0, self.total_h - self.chrome_h as f64, self.width, self.chrome_h as f64);
            send1::<(), NSRect>(self.chrome, "setFrame:", chrome_frame);
            for (_, view) in &self.views {
                send1::<(), NSRect>(*view, "setFrame:", rect(0.0, 0.0, self.width, height));
            }
        }
    }

    unsafe fn layout(&mut self) {
        unsafe {
            let bounds = view_bounds(self.content);
            if bounds.w > 1.0 && bounds.h > 1.0 {
                self.width = bounds.w;
                self.total_h = bounds.h;
            }
            let height = self.core.chrome_height();
            self.chrome_h = height;
            self.frame_views();
        }
    }

    fn js(&self, view: Id, script: &str) {
        unsafe {
            send2::<(), Id, Id>(view, "evaluateJavaScript:completionHandler:", ns_string(script), ptr::null_mut());
        }
    }

    unsafe fn sync(&mut self) {
        let json = self.core.chrome_json();
        self.js(self.chrome, &format!("window.aliceState && window.aliceState({json})"));
        self.layout();
        let title = self.core.active_tab().map(|tab| tab.title.clone()).unwrap_or_default();
        let window_title = if title.is_empty() || title == "New Tab" {
            "Alice".to_string()
        } else {
            format!("{title} — Alice")
        };
        unsafe { send1::<(), Id>(self.window, "setTitle:", ns_string(&window_title)) };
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
        let _ = Command::new("open").arg(target).spawn();
    }

    fn view(&self, id: usize) -> Option<Id> {
        self.views.iter().find(|(view_id, _)| *view_id == id).map(|(_, view)| *view)
    }

    unsafe fn show_tab(&self, id: usize) {
        unsafe {
            for (view_id, view) in &self.views {
                send1::<(), i64>(*view, "setHidden:", if *view_id == id { 0 } else { 1 });
            }
            send1::<(), Id>(self.window, "makeFirstResponder:", self.view(id).unwrap_or(self.chrome));
        }
    }

    unsafe fn remove_tab(&mut self, id: usize) {
        if let Some(index) = self.views.iter().position(|(view_id, _)| *view_id == id) {
            let (_, view) = self.views.remove(index);
            unsafe {
                send::<()>(view, "stopLoading");
                send1::<(), Id>(view, "setNavigationDelegate:", ptr::null_mut());
                send::<()>(view, "removeFromSuperview");
            }
        }
    }

    pub fn run(&mut self, effects: Vec<Effect>) {
        with_pool(|| {
            for effect in effects {
                match effect {
                    Effect::AddTab(id) => unsafe { self.add_tab(id) },
                    Effect::RemoveTab(id) => unsafe { self.remove_tab(id) },
                    Effect::ShowTab(id) => unsafe { self.show_tab(id) },
                    Effect::LoadUrl(id, url) => {
                        if let Some(view) = self.view(id) {
                            unsafe {
                                let ns_url: Id = send1(class("NSURL"), "URLWithString:", ns_string(&url));
                                if !ns_url.is_null() {
                                    let request: Id = send1(class("NSURLRequest"), "requestWithURL:", ns_url);
                                    send1::<(), Id>(view, "loadRequest:", request);
                                }
                            }
                        }
                    }
                    Effect::LoadHtml(id, html) => {
                        if let Some(view) = self.view(id) {
                            unsafe {
                                send2::<(), Id, Id>(view, "loadHTMLString:baseURL:", ns_string(&html), ptr::null_mut());
                            }
                        }
                    }
                    Effect::Back(id) => {
                        if let Some(view) = self.view(id) {
                            unsafe { let _: Id = send::<Id>(view, "goBack"); }
                        }
                    }
                    Effect::Forward(id) => {
                        if let Some(view) = self.view(id) {
                            unsafe { let _: Id = send::<Id>(view, "goForward"); }
                        }
                    }
                    Effect::Reload(id) => {
                        if let Some(view) = self.view(id) {
                            unsafe { let _: Id = send::<Id>(view, "reload"); }
                        }
                    }
                    Effect::Stop(id) => {
                        if let Some(view) = self.view(id) {
                            unsafe { send::<()>(view, "stopLoading") };
                        }
                    }
                    Effect::Zoom(id, zoom) => {
                        if let Some(view) = self.view(id) {
                            unsafe { send1::<(), f64>(view, "setPageZoom:", zoom) };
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
                    Effect::SyncChrome => unsafe { self.sync() },
                    Effect::FocusAddress => {
                        self.js(self.chrome, "window.aliceFocusAddress && window.aliceFocusAddress()");
                    }
                    Effect::OpenExternal(target) => self.open_external(&target),
                    Effect::Quit => unsafe {
                        send1::<(), Id>(self.app, "terminate:", ptr::null_mut());
                    },
                }
            }
        });
    }
}

/// Compile the bundled host list into WebKit content rule lists. Compilation
/// runs in the background and each finished list is attached when ready.
/// Older macOS versions without WKContentRuleListStore keep running with the
/// page-level policy only.
unsafe fn start_blocker() {
    unsafe {
        if class("WKContentRuleListStore").is_null() {
            return;
        }
        let store: Id = send(class("WKContentRuleListStore"), "defaultStore");
        if store.is_null() {
            return;
        }
        let lists = gui_core::bundled_content_blocker();
        if let Ok(mut queue) = BLOCKER_QUEUE.lock() {
            queue.clear();
            for (index, json) in lists.into_iter().enumerate() {
                let identifier = gui_core::content_blocker_identifier(index, &json);
                queue.push((identifier, json));
            }
        }
        start_next_lookup();
    }
}

pub fn run(target: Option<&str>) -> Result<(), String> {
    let classes = register_classes();
    with_pool(|| unsafe {
        let ns_app: Id = send(class("NSApplication"), "sharedApplication");
        send1::<(), i64>(ns_app, "setActivationPolicy:", 0);
        send1::<(), Id>(ns_app, "setDelegate:", classes.delegate);
        install_menu(ns_app, classes.controller);

        let window: Id = send4(
            send(class("NSWindow"), "alloc"),
            "initWithContentRect:styleMask:backing:defer:",
            rect(120.0, 120.0, 1200.0, 800.0),
            15u64,
            2u64,
            0u64,
        );
        send1::<(), i64>(window, "setReleasedWhenClosed:", 0);
        send1::<(), Id>(window, "setTitle:", ns_string("Alice"));
        let content: Id = send(window, "contentView");

        let core = Core::new(gui_core::data_dir());
        let ephemeral = core.settings.ephemeral;
        let app_ptr = Box::into_raw(Box::new(App {
            core,
            app: ns_app,
            window,
            content,
            chrome: ptr::null_mut(),
            handler: classes.handler,
            nav: classes.nav,
            _controller: classes.controller,
            _delegate: classes.delegate,
            download_delegate: classes.download,
            download_paths: Vec::new(),
            rule_lists: Vec::new(),
            chrome_h: gui_core::TOOLBAR_H,
            width: 1200.0,
            total_h: 800.0,
            views: Vec::new(),
            ephemeral,
        }));
        APP.with(|cell| cell.set(app_ptr));
        let app = &mut *app_ptr;

        let chrome = app.make_webview(false);
        app.chrome = chrome;
        send1::<(), Id>(content, "addSubview:", chrome);
        send1::<(), i64>(chrome, "setAutoresizingMask:", 10);
        app.frame_views();

        send::<()>(app.window, "center");
        send1::<(), Id>(app.window, "makeKeyAndOrderFront:", ptr::null_mut());
        // Start maximized to fill the screen, like the Windows and Linux windows.
        send1::<(), Id>(app.window, "zoom:", ptr::null_mut());
        send1::<(), i64>(ns_app, "activateIgnoringOtherApps:", 1);
        start_blocker();

        let chrome_html = ns_string(gui_core::CHROME_HTML);
        send2::<(), Id, Id>(app.chrome, "loadHTMLString:baseURL:", chrome_html, ptr::null_mut());

        let effects = app.core.open_tab(target.unwrap_or(""), true);
        app.run(effects);

        send::<()>(ns_app, "run");
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_helper_keeps_geometry() {
        let frame = rect(1.0, 2.0, 3.0, 4.0);
        assert_eq!((frame.x, frame.y, frame.w, frame.h), (1.0, 2.0, 3.0, 4.0));
    }
}
