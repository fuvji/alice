//! Raw WebView2 COM bindings.
//!
//! The `windows` and `windows-sys` crates both need dlltool/raw-dylib on this
//! toolchain, so the few interfaces Alice uses are declared here. The vtable
//! field order is taken from Microsoft's `WebView2.h` in the WebView2 NuGet
//! package; unused slots are opaque pointers at their correct positions.

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::c_void;

use crate::win32::{HWND, RECT, S_OK};

pub type Hr = i32;
pub type Token = i64;

pub type CreateEnvironment = unsafe extern "system" fn(
    browser_folder: *const u16,
    user_data_folder: *const u16,
    options: *mut c_void,
    handler: *mut EnvHandler,
) -> Hr;

pub type EnvCallback = unsafe extern "system" fn(app: *mut c_void, hr: Hr, env: *mut c_void);
pub type ControllerCallback =
    unsafe extern "system" fn(app: *mut c_void, tag: usize, hr: Hr, controller: *mut c_void);
pub type EventCallback = unsafe extern "system" fn(
    app: *mut c_void,
    tag: usize,
    kind: u32,
    sender: *mut c_void,
    args: *mut c_void,
);

pub const EVENT_NAVIGATION_STARTING: u32 = 1;
pub const EVENT_SOURCE_CHANGED: u32 = 2;
pub const EVENT_NAVIGATION_COMPLETED: u32 = 3;
pub const EVENT_TITLE_CHANGED: u32 = 4;
pub const EVENT_NEW_WINDOW: u32 = 5;
pub const EVENT_ACCELERATOR_KEY: u32 = 6;
pub const EVENT_WEB_RESOURCE: u32 = 7;
pub const EVENT_PERMISSION_REQUESTED: u32 = 8;

#[repr(C)]
pub struct EnvHandlerVtbl {
    query_interface:
        unsafe extern "system" fn(*mut EnvHandler, *const c_void, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut EnvHandler) -> u32,
    release: unsafe extern "system" fn(*mut EnvHandler) -> u32,
    invoke: unsafe extern "system" fn(*mut EnvHandler, Hr, *mut c_void) -> Hr,
}

#[repr(C)]
pub struct EnvHandler {
    pub vtbl: *const EnvHandlerVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub callback: EnvCallback,
}

#[repr(C)]
pub struct ControllerHandlerVtbl {
    query_interface:
        unsafe extern "system" fn(*mut ControllerHandler, *const c_void, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut ControllerHandler) -> u32,
    release: unsafe extern "system" fn(*mut ControllerHandler) -> u32,
    invoke: unsafe extern "system" fn(*mut ControllerHandler, Hr, *mut c_void) -> Hr,
}

#[repr(C)]
pub struct ControllerHandler {
    pub vtbl: *const ControllerHandlerVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub tag: usize,
    pub callback: ControllerCallback,
}

#[repr(C)]
pub struct EventVtbl {
    query_interface:
        unsafe extern "system" fn(*mut EventHandler, *const c_void, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut EventHandler) -> u32,
    release: unsafe extern "system" fn(*mut EventHandler) -> u32,
    invoke: unsafe extern "system" fn(*mut EventHandler, *mut c_void, *mut c_void) -> Hr,
}

#[repr(C)]
pub struct EventHandler {
    pub vtbl: *const EventVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub tag: usize,
    pub kind: u32,
    pub callback: EventCallback,
}

#[repr(C)]
pub struct EnvVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub create_controller:
        unsafe extern "system" fn(*mut c_void, HWND, *mut ControllerHandler) -> Hr,
    pub create_web_resource_response: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        i32,
        *const u16,
        *const u16,
        *mut *mut c_void,
    ) -> Hr,
    pub _unused_2: *const c_void,
    pub _unused_3: *const c_void,
    pub _unused_4: *const c_void,
}

#[repr(C)]
pub struct ControllerVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub _get_visible: *const c_void,
    pub put_visible: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_bounds: *const c_void,
    pub put_bounds: unsafe extern "system" fn(*mut c_void, RECT) -> Hr,
    pub get_zoom_factor: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hr,
    pub put_zoom_factor: unsafe extern "system" fn(*mut c_void, f64) -> Hr,
    pub _unused_3: *const c_void,
    pub _unused_4: *const c_void,
    pub _unused_5: *const c_void,
    pub move_focus: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _unused_7: *const c_void,
    pub _unused_8: *const c_void,
    pub _unused_9: *const c_void,
    pub _unused_10: *const c_void,
    pub _unused_11: *const c_void,
    pub _unused_12: *const c_void,
    pub add_accelerator_key_pressed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _unused_14: *const c_void,
    pub _unused_15: *const c_void,
    pub _unused_16: *const c_void,
    pub _unused_17: *const c_void,
    pub close: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub get_core: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
}

#[repr(C)]
pub struct PermissionArgsVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub get_uri: *const c_void,
    pub get_kind: *const c_void,
    pub get_is_user_initiated: *const c_void,
    pub get_state: *const c_void,
    pub put_state: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

#[repr(C)]
pub struct SettingsVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub _unused_1: *const c_void,
    pub _unused_2: *const c_void,
    pub _unused_3: *const c_void,
    pub _unused_4: *const c_void,
    pub _unused_5: *const c_void,
    pub _unused_6: *const c_void,
    pub _unused_7: *const c_void,
    pub put_status_bar: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _unused_7b: *const c_void,
    pub put_devtools: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _unused_8: *const c_void,
    pub put_context_menus: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _unused_9: *const c_void,
    pub _unused_10: *const c_void,
    pub _unused_11: *const c_void,
    pub _unused_12: *const c_void,
    pub _unused_13: *const c_void,
    pub _unused_14: *const c_void,
    pub _unused_15: *const c_void,
    pub _unused_16: *const c_void,
    pub _unused_17: *const c_void,
}

#[repr(C)]
pub struct CoreVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub get_settings: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    pub get_source: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub navigate: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    pub navigate_to_string: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    pub add_navigation_starting:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _unused_1: *const c_void,
    pub _unused_2: *const c_void,
    pub _unused_3: *const c_void,
    pub add_source_changed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _unused_4: *const c_void,
    pub _unused_5: *const c_void,
    pub _unused_6: *const c_void,
    pub add_navigation_completed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_navigation_completed: *const c_void,
    pub _add_frame_navigation_starting: *const c_void,
    pub _remove_frame_navigation_starting: *const c_void,
    pub _add_frame_navigation_completed: *const c_void,
    pub _remove_frame_navigation_completed: *const c_void,
    pub _add_script_dialog_opening: *const c_void,
    pub _remove_script_dialog_opening: *const c_void,
    pub add_permission_requested:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_permission_requested: *const c_void,
    pub _add_process_failed: *const c_void,
    pub _remove_process_failed: *const c_void,
    pub _add_script_to_execute: *const c_void,
    pub _remove_script_to_execute: *const c_void,
    pub execute_script: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void) -> Hr,
    pub _capture_preview: *const c_void,
    pub reload: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub _post_web_message_as_json: *const c_void,
    pub _post_web_message_as_string: *const c_void,
    pub _add_web_message_received: *const c_void,
    pub _remove_web_message_received: *const c_void,
    pub _call_devtools_protocol_method: *const c_void,
    pub _get_browser_process_id: *const c_void,
    pub _get_can_go_back: *const c_void,
    pub _get_can_go_forward: *const c_void,
    pub go_back: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub go_forward: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub _get_devtools_protocol_event_receiver: *const c_void,
    pub stop: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub add_new_window_requested:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_new_window_requested: *const c_void,
    pub add_title_changed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_title_changed: *const c_void,
    pub get_document_title: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub _add_host_object_to_script: *const c_void,
    pub _remove_host_object_from_script: *const c_void,
    pub _open_devtools_window: *const c_void,
    pub _add_contains_full_screen_element_changed: *const c_void,
    pub _remove_contains_full_screen_element_changed: *const c_void,
    pub _get_contains_full_screen_element: *const c_void,
    pub add_web_resource_requested:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_web_resource_requested: *const c_void,
    pub add_web_resource_requested_filter:
        unsafe extern "system" fn(*mut c_void, *const u16, i32) -> Hr,
    pub _remove_web_resource_requested_filter: *const c_void,
    pub _add_window_close_requested: *const c_void,
    pub _remove_window_close_requested: *const c_void,
}

#[repr(C)]
pub struct NavStartingArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub _unused_1: *const c_void,
    pub _unused_2: *const c_void,
    pub _unused_3: *const c_void,
    pub _get_cancel: *const c_void,
    pub put_cancel: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

#[repr(C)]
pub struct NewWindowArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub _unused_1: *const c_void,
    pub _unused_2: *const c_void,
    pub put_handled: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

#[repr(C)]
pub struct WebResourceArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_request: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    pub get_response: *const c_void,
    pub put_response: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr,
    pub get_deferral: *const c_void,
}

#[repr(C)]
pub struct WebResourceRequestVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub _get_method: *const c_void,
    pub _get_headers: *const c_void,
    pub _get_content: *const c_void,
}

#[repr(C)]
pub struct AccelArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_key_event_kind: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_virtual_key: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr,
    pub _get_key_event_lparam: *const c_void,
    pub _get_physical_key_status: *const c_void,
    pub _get_handled: *const c_void,
    pub put_handled: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

static ENV_VTBL: EnvHandlerVtbl = EnvHandlerVtbl {
    query_interface: env_qi,
    add_ref: env_add_ref,
    release: env_release,
    invoke: env_invoke,
};

static CONTROLLER_VTBL: ControllerHandlerVtbl = ControllerHandlerVtbl {
    query_interface: controller_qi,
    add_ref: controller_add_ref,
    release: controller_release,
    invoke: controller_invoke,
};

static EVENT_VTBL: EventVtbl = EventVtbl {
    query_interface: event_qi,
    add_ref: event_add_ref,
    release: event_release,
    invoke: event_invoke,
};

unsafe extern "system" fn env_qi(
    this: *mut EnvHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if !out.is_null() {
        unsafe {
            *out = this as *mut c_void;
            env_add_ref(this);
        }
    }
    S_OK
}

unsafe extern "system" fn env_add_ref(this: *mut EnvHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn env_release(this: *mut EnvHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        (*this).refs
    }
}

unsafe extern "system" fn env_invoke(this: *mut EnvHandler, hr: Hr, env: *mut c_void) -> Hr {
    unsafe {
        ((*this).callback)((*this).app, hr, env);
    }
    S_OK
}

unsafe extern "system" fn controller_qi(
    this: *mut ControllerHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if !out.is_null() {
        unsafe {
            *out = this as *mut c_void;
            controller_add_ref(this);
        }
    }
    S_OK
}

unsafe extern "system" fn controller_add_ref(this: *mut ControllerHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn controller_release(this: *mut ControllerHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        (*this).refs
    }
}

unsafe extern "system" fn controller_invoke(
    this: *mut ControllerHandler,
    hr: Hr,
    controller: *mut c_void,
) -> Hr {
    unsafe {
        ((*this).callback)((*this).app, (*this).tag, hr, controller);
    }
    S_OK
}

unsafe extern "system" fn event_qi(
    this: *mut EventHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if !out.is_null() {
        unsafe {
            *out = this as *mut c_void;
            event_add_ref(this);
        }
    }
    S_OK
}

unsafe extern "system" fn event_add_ref(this: *mut EventHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn event_release(this: *mut EventHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        (*this).refs
    }
}

unsafe extern "system" fn event_invoke(
    this: *mut EventHandler,
    sender: *mut c_void,
    args: *mut c_void,
) -> Hr {
    unsafe {
        ((*this).callback)((*this).app, (*this).tag, (*this).kind, sender, args);
    }
    S_OK
}

pub unsafe fn env_handler(app: *mut c_void, callback: EnvCallback) -> *mut EnvHandler {
    Box::into_raw(Box::new(EnvHandler {
        vtbl: &ENV_VTBL,
        refs: 1,
        app,
        callback,
    }))
}

pub unsafe fn controller_handler(
    app: *mut c_void,
    tag: usize,
    callback: ControllerCallback,
) -> *mut ControllerHandler {
    Box::into_raw(Box::new(ControllerHandler {
        vtbl: &CONTROLLER_VTBL,
        refs: 1,
        app,
        tag,
        callback,
    }))
}

pub unsafe fn event_handler(
    app: *mut c_void,
    tag: usize,
    kind: u32,
    callback: EventCallback,
) -> *mut EventHandler {
    Box::into_raw(Box::new(EventHandler {
        vtbl: &EVENT_VTBL,
        refs: 1,
        app,
        tag,
        kind,
        callback,
    }))
}

unsafe fn vtbl<T>(object: *mut c_void) -> &'static T {
    unsafe { &**(object as *mut *const T) }
}

pub unsafe fn com_add_ref(object: *mut c_void) {
    if !object.is_null() {
        unsafe {
            (vtbl::<ControllerVtbl>(object).add_ref)(object);
        }
    }
}

pub unsafe fn env_create_controller(
    env: *mut c_void,
    hwnd: HWND,
    handler: *mut ControllerHandler,
) -> Hr {
    unsafe { (vtbl::<EnvVtbl>(env).create_controller)(env, hwnd, handler) }
}

pub unsafe fn controller_put_visible(controller: *mut c_void, visible: bool) -> Hr {
    unsafe { (vtbl::<ControllerVtbl>(controller).put_visible)(controller, visible as i32) }
}

pub unsafe fn controller_put_bounds(controller: *mut c_void, bounds: RECT) -> Hr {
    unsafe { (vtbl::<ControllerVtbl>(controller).put_bounds)(controller, bounds) }
}

pub unsafe fn controller_zoom(controller: *mut c_void) -> f64 {
    let mut zoom = 1.0f64;
    unsafe {
        (vtbl::<ControllerVtbl>(controller).get_zoom_factor)(controller, &mut zoom);
    }
    zoom
}

pub unsafe fn controller_put_zoom(controller: *mut c_void, zoom: f64) -> Hr {
    unsafe { (vtbl::<ControllerVtbl>(controller).put_zoom_factor)(controller, zoom) }
}

pub unsafe fn controller_move_focus(controller: *mut c_void, reason: i32) -> Hr {
    unsafe { (vtbl::<ControllerVtbl>(controller).move_focus)(controller, reason) }
}

pub unsafe fn controller_add_accelerator(controller: *mut c_void, handler: *mut EventHandler) {
    let mut token: Token = 0;
    unsafe {
        (vtbl::<ControllerVtbl>(controller).add_accelerator_key_pressed)(
            controller, handler, &mut token,
        );
    }
}

pub unsafe fn controller_get_core(controller: *mut c_void) -> *mut c_void {
    let mut core = std::ptr::null_mut();
    unsafe {
        (vtbl::<ControllerVtbl>(controller).get_core)(controller, &mut core);
    }
    core
}

pub unsafe fn controller_close(controller: *mut c_void) {
    unsafe {
        (vtbl::<ControllerVtbl>(controller).close)(controller);
    }
}

pub unsafe fn com_release(object: *mut c_void) {
    if !object.is_null() {
        unsafe {
            (vtbl::<ControllerVtbl>(object).release)(object);
        }
    }
}

pub unsafe fn core_get_settings(core: *mut c_void) -> *mut c_void {
    let mut settings = std::ptr::null_mut();
    unsafe {
        (vtbl::<CoreVtbl>(core).get_settings)(core, &mut settings);
    }
    settings
}

pub unsafe fn settings_harden(settings: *mut c_void) {
    let vt = unsafe { vtbl::<SettingsVtbl>(settings) };
    unsafe {
        (vt.put_status_bar)(settings, 0);
        (vt.put_devtools)(settings, 0);
        (vt.put_context_menus)(settings, 1);
    }
}

pub unsafe fn core_add_web_resource_filter(core: *mut c_void, pattern: &str, context: i32) -> Hr {
    let pattern = crate::win32::wide(pattern);
    unsafe {
        (vtbl::<CoreVtbl>(core).add_web_resource_requested_filter)(core, pattern.as_ptr(), context)
    }
}

pub unsafe fn core_add_web_resource_requested(core: *mut c_void, handler: *mut EventHandler) -> Hr {
    let mut token: Token = 0;
    unsafe { (vtbl::<CoreVtbl>(core).add_web_resource_requested)(core, handler, &mut token) }
}

pub unsafe fn core_add_permission_requested(core: *mut c_void, handler: *mut EventHandler) -> Hr {
    let mut token: Token = 0;
    unsafe { (vtbl::<CoreVtbl>(core).add_permission_requested)(core, handler, &mut token) }
}

/// COREWEBVIEW2_PERMISSION_STATE_DENY. Every permission prompt a page can
/// raise — location, notifications, camera, microphone, clipboard, sensors —
/// is refused without showing UI or asking a remote service.
pub unsafe fn permission_deny(args: *mut c_void) {
    unsafe {
        (vtbl::<PermissionArgsVtbl>(args).put_state)(args, 2);
    }
}

pub unsafe fn core_navigate(core: *mut c_void, url: &str) -> Hr {
    let url = crate::win32::wide(url);
    unsafe { (vtbl::<CoreVtbl>(core).navigate)(core, url.as_ptr()) }
}

pub unsafe fn core_navigate_to_string(core: *mut c_void, html: &str) -> Hr {
    let html = crate::win32::wide(html);
    unsafe { (vtbl::<CoreVtbl>(core).navigate_to_string)(core, html.as_ptr()) }
}

pub unsafe fn core_execute_script(core: *mut c_void, script: &str) -> Hr {
    let script = crate::win32::wide(script);
    unsafe { (vtbl::<CoreVtbl>(core).execute_script)(core, script.as_ptr(), std::ptr::null_mut()) }
}

pub unsafe fn core_reload(core: *mut c_void) {
    unsafe {
        (vtbl::<CoreVtbl>(core).reload)(core);
    }
}

pub unsafe fn core_go_back(core: *mut c_void) {
    unsafe {
        (vtbl::<CoreVtbl>(core).go_back)(core);
    }
}

pub unsafe fn core_go_forward(core: *mut c_void) {
    unsafe {
        (vtbl::<CoreVtbl>(core).go_forward)(core);
    }
}

pub unsafe fn core_source(core: *mut c_void) -> String {
    let mut source = std::ptr::null_mut();
    unsafe {
        (vtbl::<CoreVtbl>(core).get_source)(core, &mut source);
        crate::win32::take_com_string(source)
    }
}

pub unsafe fn core_title(core: *mut c_void) -> String {
    let mut title = std::ptr::null_mut();
    unsafe {
        (vtbl::<CoreVtbl>(core).get_document_title)(core, &mut title);
        crate::win32::take_com_string(title)
    }
}

pub unsafe fn add_event(
    core: *mut c_void,
    kind: u32,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) {
    let handler = unsafe { event_handler(app, tag, kind, callback) };
    let mut token: Token = 0;
    let vt = unsafe { vtbl::<CoreVtbl>(core) };
    unsafe {
        match kind {
            EVENT_NAVIGATION_STARTING => {
                (vt.add_navigation_starting)(core, handler, &mut token);
            }
            EVENT_SOURCE_CHANGED => {
                (vt.add_source_changed)(core, handler, &mut token);
            }
            EVENT_NAVIGATION_COMPLETED => {
                (vt.add_navigation_completed)(core, handler, &mut token);
            }
            EVENT_TITLE_CHANGED => {
                (vt.add_title_changed)(core, handler, &mut token);
            }
            EVENT_NEW_WINDOW => {
                (vt.add_new_window_requested)(core, handler, &mut token);
            }
            _ => {}
        }
    }
}

pub unsafe fn web_resource_uri(args: *mut c_void) -> String {
    let mut request = std::ptr::null_mut();
    unsafe {
        (vtbl::<WebResourceArgsVtbl>(args).get_request)(args, &mut request);
        if request.is_null() {
            return String::new();
        }
        let mut uri = std::ptr::null_mut();
        (vtbl::<WebResourceRequestVtbl>(request).get_uri)(request, &mut uri);
        crate::win32::take_com_string(uri)
    }
}

pub unsafe fn web_resource_block(args: *mut c_void, env: *mut c_void) -> Hr {
    let reason = crate::win32::wide("Blocked");
    let headers = crate::win32::wide("Content-Type: text/plain\r\n");
    let mut response = std::ptr::null_mut();
    let hr = unsafe {
        (vtbl::<EnvVtbl>(env).create_web_resource_response)(
            env,
            std::ptr::null_mut(),
            403,
            reason.as_ptr(),
            headers.as_ptr(),
            &mut response,
        )
    };
    if hr < 0 || response.is_null() {
        return hr;
    }
    let put = unsafe { (vtbl::<WebResourceArgsVtbl>(args).put_response)(args, response) };
    unsafe { com_release(response) };
    put
}

pub unsafe fn nav_starting_uri(args: *mut c_void) -> String {
    let mut uri = std::ptr::null_mut();
    unsafe {
        (vtbl::<NavStartingArgsVtbl>(args).get_uri)(args, &mut uri);
        crate::win32::take_com_string(uri)
    }
}

pub unsafe fn nav_starting_cancel(args: *mut c_void, cancel: bool) {
    unsafe {
        (vtbl::<NavStartingArgsVtbl>(args).put_cancel)(args, cancel as i32);
    }
}

pub unsafe fn new_window_uri(args: *mut c_void) -> String {
    let mut uri = std::ptr::null_mut();
    unsafe {
        (vtbl::<NewWindowArgsVtbl>(args).get_uri)(args, &mut uri);
        crate::win32::take_com_string(uri)
    }
}

pub unsafe fn new_window_handled(args: *mut c_void, handled: bool) {
    unsafe {
        (vtbl::<NewWindowArgsVtbl>(args).put_handled)(args, handled as i32);
    }
}

pub unsafe fn accelerator_key(args: *mut c_void) -> u32 {
    let mut key = 0u32;
    unsafe {
        (vtbl::<AccelArgsVtbl>(args).get_virtual_key)(args, &mut key);
    }
    key
}

pub unsafe fn accelerator_key_kind(args: *mut c_void) -> i32 {
    let mut kind = 1i32;
    unsafe {
        (vtbl::<AccelArgsVtbl>(args).get_key_event_kind)(args, &mut kind);
    }
    kind
}

pub unsafe fn accelerator_handled(args: *mut c_void, handled: bool) {
    unsafe {
        (vtbl::<AccelArgsVtbl>(args).put_handled)(args, handled as i32);
    }
}
