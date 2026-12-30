//! Raw WebView2 COM bindings.
//!
//! The `windows` and `windows-sys` crates both need dlltool/raw-dylib on this
//! toolchain, so the few interfaces Alice uses are declared here. The vtable
//! field order is taken from Microsoft's `WebView2.h` in the WebView2 NuGet
//! package; unused slots are opaque pointers at their correct positions.

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use alice_core::HeaderPlan;

use crate::win32::{GUID, HWND, RECT, S_OK};

pub type Hr = i32;
pub type Token = i64;

const E_POINTER: Hr = 0x8000_4003u32 as i32;
const E_OUTOFMEMORY: Hr = 0x8007_000Eu32 as i32;

/// Chromium switches passed through `ICoreWebView2EnvironmentOptions`. They
/// turn off the embedded browser's background services: component updates,
/// crash upload, pings, field trials, sync, domain reliability, client-side
/// phishing lookups and Edge's shopping/identity/on-ramp features. Network
/// traffic that remains is the page the user asked for.
///
/// Site isolation is turned off on purpose. WebView2 raises
/// WebResourceRequested only for requests in the tab's own process, so a
/// cross-origin player iframe (the hoster frame on streaming sites) ran in a
/// separate process and its ad scripts, pop-unders and video ad SDKs were
/// never filtered. In-process frames go through the same native filter, and
/// a tab also uses fewer renderer processes and less memory.
pub const ENGINE_ARGUMENTS: &str = "--disable-background-networking \
--disable-component-update --disable-sync --safebrowsing-disable-auto-update \
--disable-domain-reliability --disable-client-side-phishing-detection \
--disable-default-apps --disable-breakpad --disable-crash-reporter \
--disable-component-extensions-with-background-pages --no-pings \
--no-first-run --no-default-browser-check --disable-field-trial-config --disable-notifications \
--disable-background-mode --disable-site-isolation-trials \
--accept-lang=en-US,en --lang=en-US --autoplay-policy=no-user-gesture-required \
--disable-background-timer-throttling --disable-backgrounding-occluded-windows \
--disable-renderer-backgrounding \
--force-webrtc-ip-handling-policy=default_public_interface_only \
--disable-features=msEdgeOnRamp,msEdgeIdentityFeature,msEdgeFRE,msEdgeSync,msEdgeCollections,msEdgeShopping,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter,InterestFeedContentSuggestions,AutofillServerCommunication,PrivacySandboxSettings4,PrivacySandboxAdsAPIs,TopicsAPI,BrowsingTopics,InterestCohort,AttributionReporting,AttributionReportingCrossAppWeb,InterestGroupStorage,PrivateAggregationApi,SharedStorageAPI,TrustTokens,FirstPartySets,RelatedWebsiteSets,SegmentationPlatform,NetworkTimeServiceQuerying,NetworkPrediction,Prerender2,SpeculationRulesPrefetch,ReduceAcceptLanguage,AcceptCHFrame";

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> GUID {
    GUID {
        data1,
        data2,
        data3,
        data4,
    }
}

const IID_UNKNOWN: GUID = guid(0, 0, 0, [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
const IID_ENV_OPTIONS: GUID = guid(0x2fde08a8, 0x1e9a, 0x4766, [0x8c, 0x05, 0x95, 0xa9, 0xce, 0xb9, 0xd1, 0xc5]);
const IID_SETTINGS4: GUID = guid(0xcb56846c, 0x4168, 0x4d53, [0xb0, 0x4f, 0x03, 0xb6, 0xd6, 0x79, 0x6f, 0xf2]);
const IID_SETTINGS8: GUID = guid(0x9e6b0e8f, 0x86ad, 0x4e81, [0x81, 0x47, 0xa9, 0xb5, 0xed, 0xb6, 0x86, 0x50]);
const IID_CORE_8: GUID = guid(0xe9632730, 0x6e1e, 0x43ab, [0xb7, 0xb8, 0x7b, 0x2c, 0x9e, 0x62, 0xe0, 0x94]);
const IID_CORE_19: GUID = guid(0x6921f954, 0x79b0, 0x437f, [0xa9, 0x97, 0xc8, 0x58, 0x11, 0x89, 0x7c, 0x68]);
const IID_CORE_18: GUID = guid(0x7a626017, 0x28be, 0x49b2, [0xb8, 0x65, 0x3b, 0xa2, 0xb3, 0x52, 0x2d, 0x90]);
const IID_CORE_3: GUID = guid(0xa0d6df20, 0x3b92, 0x416d, [0xaa, 0x0c, 0x43, 0x7a, 0x9c, 0x72, 0x78, 0x57]);
const IID_CORE_13: GUID = guid(0xf75f09a8, 0x667e, 0x4983, [0x88, 0xd6, 0xc8, 0x77, 0x3f, 0x31, 0x5e, 0x84]);
const IID_PROFILE: GUID = guid(0x79110ad3, 0xcd5d, 0x4373, [0x8b, 0xc3, 0xc6, 0x06, 0x58, 0xf1, 0x7a, 0x5f]);
const IID_CONTROLLER2: GUID = guid(0xc979903e, 0xd4ca, 0x4228, [0x92, 0xeb, 0x47, 0xee, 0x3f, 0xa9, 0x6e, 0xab]);
const IID_CORE_4: GUID = guid(0x20d02d59, 0x6df2, 0x42dc, [0xbd, 0x06, 0xf9, 0x8a, 0x69, 0x4b, 0x13, 0x02]);
const IID_FRAME2: GUID = guid(0x7a6a5834, 0xd185, 0x4dbf, [0xb6, 0x3f, 0x4a, 0x9b, 0xc4, 0x31, 0x07, 0xd4]);
const IID_FRAME3: GUID = guid(0xb50d82cc, 0xcc28, 0x481d, [0x96, 0x14, 0xcb, 0x04, 0x88, 0x95, 0xe6, 0xa0]);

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
pub type SuspendCallback =
    unsafe extern "system" fn(app: *mut c_void, tag: usize, suspended: bool);
pub type ScriptCallback =
    unsafe extern "system" fn(app: *mut c_void, tag: usize, generation: u64, hr: Hr, id: *const u16);
pub type ScriptResultCallback =
    unsafe extern "system" fn(app: *mut c_void, tag: usize, generation: u64, hr: Hr, result: *const u16);

pub const EVENT_NAVIGATION_STARTING: u32 = 1;
pub const EVENT_SOURCE_CHANGED: u32 = 2;
pub const EVENT_NAVIGATION_COMPLETED: u32 = 3;
pub const EVENT_TITLE_CHANGED: u32 = 4;
pub const EVENT_NEW_WINDOW: u32 = 5;
pub const EVENT_ACCELERATOR_KEY: u32 = 6;
pub const EVENT_WEB_RESOURCE: u32 = 7;
pub const EVENT_PERMISSION_REQUESTED: u32 = 8;
pub const EVENT_AUDIO: u32 = 9;
pub const EVENT_ZOOM_CHANGED: u32 = 10;
pub const EVENT_FRAME_CREATED: u32 = 11;
pub const EVENT_FRAME_DESTROYED: u32 = 12;
pub const EVENT_DOWNLOAD_STARTING: u32 = 13;
pub const EVENT_DOWNLOAD_STATE: u32 = 14;
pub const EVENT_WEB_MESSAGE: u32 = 15;
pub const EVENT_EXTERNAL_URI: u32 = 16;
pub const EVENT_FULLSCREEN: u32 = 17;
pub const EVENT_DOWNLOAD_PROGRESS: u32 = 18;

/// WebView2 permission kinds (COREWEBVIEW2_PERMISSION_KIND).
pub const PERMISSION_MICROPHONE: i32 = 1;
pub const PERMISSION_CAMERA: i32 = 2;
pub const PERMISSION_AUTOPLAY: i32 = 9;

/// COREWEBVIEW2_COLOR is four bytes in A, R, G, B order.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Color {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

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
    pub add_zoom_factor_changed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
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
    pub get_kind: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_is_user_initiated: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_state: *const c_void,
    pub put_state: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

#[repr(C)]
pub struct WebMessageArgsVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub _get_source: *const c_void,
    pub _get_web_message_as_json: *const c_void,
    pub try_get_web_message_as_string: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
}

#[repr(C)]
pub struct SettingsVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub _get_script: *const c_void,
    pub _put_script: *const c_void,
    pub _get_web_message: *const c_void,
    pub put_web_message: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_script_dialogs: *const c_void,
    pub put_script_dialogs: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_status_bar: *const c_void,
    pub put_status_bar: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_devtools: *const c_void,
    pub put_devtools: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_context_menus: *const c_void,
    pub put_context_menus: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_host_objects: *const c_void,
    pub put_host_objects: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_zoom: *const c_void,
    pub _put_zoom: *const c_void,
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
    pub add_script_to_execute: unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        *mut ScriptHandler,
    ) -> Hr,
    pub remove_script_to_execute:
        unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    pub execute_script: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void) -> Hr,
    pub _capture_preview: *const c_void,
    pub reload: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub _post_web_message_as_json: *const c_void,
    pub _post_web_message_as_string: *const c_void,
    pub add_web_message_received:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_web_message_received: *const c_void,
    pub _call_devtools_protocol_method: *const c_void,
    pub _get_browser_process_id: *const c_void,
    pub get_can_go_back: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_can_go_forward: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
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
    pub open_devtools_window: unsafe extern "system" fn(*mut c_void) -> Hr,
    pub add_contains_full_screen_element_changed:
        unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr,
    pub _remove_contains_full_screen_element_changed: *const c_void,
    pub get_contains_full_screen_element: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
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
    pub put_new_window: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr,
    pub _get_new_window: *const c_void,
    pub put_handled: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    pub _get_handled: *const c_void,
    pub get_is_user_initiated: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_deferral: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
}

#[repr(C)]
pub struct DeferralVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub complete: unsafe extern "system" fn(*mut c_void) -> Hr,
}

#[repr(C)]
pub struct WebResourceArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_request: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    pub get_response: *const c_void,
    pub put_response: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr,
    pub get_deferral: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
}

#[repr(C)]
pub struct WebResourceRequestVtbl {
    pub query_interface: *const c_void,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: *const c_void,
    pub get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    pub put_uri: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    pub get_method: *const c_void,
    pub put_method: *const c_void,
    pub get_content: *const c_void,
    pub put_content: *const c_void,
    pub get_headers: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
}

#[repr(C)]
pub struct HttpHeadersVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_header: *const c_void,
    pub get_headers: *const c_void,
    pub contains: *const c_void,
    pub set_header: unsafe extern "system" fn(*mut c_void, *const u16, *const u16) -> Hr,
    pub remove_header: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    pub get_iterator: *const c_void,
}

// ICoreWebView2EnvironmentOptions, the one COM object the shell implements
// itself: it carries the hardened Chromium arguments and refuses OS single
// sign-on.
#[repr(C)]
pub struct EnvOptionsVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut EnvOptions, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut EnvOptions) -> u32,
    pub release: unsafe extern "system" fn(*mut EnvOptions) -> u32,
    pub get_arguments: unsafe extern "system" fn(*mut EnvOptions, *mut *mut u16) -> Hr,
    pub put_arguments: unsafe extern "system" fn(*mut EnvOptions, *const u16) -> Hr,
    pub get_language: unsafe extern "system" fn(*mut EnvOptions, *mut *mut u16) -> Hr,
    pub put_language: unsafe extern "system" fn(*mut EnvOptions, *const u16) -> Hr,
    pub get_version: unsafe extern "system" fn(*mut EnvOptions, *mut *mut u16) -> Hr,
    pub put_version: unsafe extern "system" fn(*mut EnvOptions, *const u16) -> Hr,
    pub get_sso: unsafe extern "system" fn(*mut EnvOptions, *mut i32) -> Hr,
    pub put_sso: unsafe extern "system" fn(*mut EnvOptions, i32) -> Hr,
}

#[repr(C)]
pub struct EnvOptions {
    pub vtbl: *const EnvOptionsVtbl,
    pub refs: u32,
    pub arguments: Vec<u16>,
    pub version: Vec<u16>,
}

#[repr(C)]
pub struct SuspendHandlerVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut SuspendHandler, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut SuspendHandler) -> u32,
    pub release: unsafe extern "system" fn(*mut SuspendHandler) -> u32,
    pub invoke: unsafe extern "system" fn(*mut SuspendHandler, Hr, i32) -> Hr,
}

#[repr(C)]
pub struct SuspendHandler {
    pub vtbl: *const SuspendHandlerVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub tag: usize,
    pub callback: SuspendCallback,
}

#[repr(C)]
pub struct ScriptHandlerVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut ScriptHandler, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut ScriptHandler) -> u32,
    pub release: unsafe extern "system" fn(*mut ScriptHandler) -> u32,
    pub invoke: unsafe extern "system" fn(*mut ScriptHandler, Hr, *const u16) -> Hr,
}

#[repr(C)]
pub struct ScriptHandler {
    pub vtbl: *const ScriptHandlerVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub tag: usize,
    pub generation: u64,
    pub callback: ScriptCallback,
}

#[repr(C)]
pub struct ExecuteHandlerVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut ExecuteHandler, *const c_void, *mut *mut c_void) -> Hr,
    pub add_ref: unsafe extern "system" fn(*mut ExecuteHandler) -> u32,
    pub release: unsafe extern "system" fn(*mut ExecuteHandler) -> u32,
    pub invoke: unsafe extern "system" fn(*mut ExecuteHandler, Hr, *const u16) -> Hr,
}

#[repr(C)]
pub struct ExecuteHandler {
    pub vtbl: *const ExecuteHandlerVtbl,
    pub refs: u32,
    pub app: *mut c_void,
    pub tag: usize,
    pub generation: u64,
    pub callback: ScriptResultCallback,
}

#[repr(C)]
pub struct AccelArgsVtbl {
    pub query_interface: *const c_void,
    pub add_ref: *const c_void,
    pub release: *const c_void,
    pub get_key_event_kind: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    pub get_virtual_key: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr,
    pub get_key_event_lparam: unsafe extern "system" fn(*mut c_void, *mut isize) -> Hr,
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

static ENV_OPTIONS_VTBL: EnvOptionsVtbl = EnvOptionsVtbl {
    query_interface: env_options_qi,
    add_ref: env_options_add_ref,
    release: env_options_release,
    get_arguments: env_options_get_arguments,
    put_arguments: env_options_put_arguments,
    get_language: env_options_get_empty,
    put_language: env_options_put_ignore,
    get_version: env_options_get_version,
    put_version: env_options_put_ignore,
    get_sso: env_options_get_sso,
    put_sso: env_options_put_sso,
};

static SUSPEND_VTBL: SuspendHandlerVtbl = SuspendHandlerVtbl {
    query_interface: suspend_qi,
    add_ref: suspend_add_ref,
    release: suspend_release,
    invoke: suspend_invoke,
};

static SCRIPT_VTBL: ScriptHandlerVtbl = ScriptHandlerVtbl {
    query_interface: script_qi,
    add_ref: script_add_ref,
    release: script_release,
    invoke: script_invoke,
};

static EXECUTE_VTBL: ExecuteHandlerVtbl = ExecuteHandlerVtbl {
    query_interface: execute_qi,
    add_ref: execute_add_ref,
    release: execute_release,
    invoke: execute_invoke,
};

unsafe extern "system" fn env_options_qi(
    this: *mut EnvOptions,
    iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    const E_NOINTERFACE: Hr = 0x8000_4002u32 as i32;
    if out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = std::ptr::null_mut();
    }
    if iid.is_null() {
        return E_NOINTERFACE;
    }
    // Only the two identities this object actually implements. The loader
    // probes for newer options interfaces (slots past this vtable); answering
    // yes for those would make it call memory that is not a method.
    let mut known = false;
    for candidate in [&IID_UNKNOWN, &IID_ENV_OPTIONS] {
        let a = unsafe { std::slice::from_raw_parts(iid as *const u8, 16) };
        let b = unsafe {
            std::slice::from_raw_parts(candidate as *const GUID as *const u8, 16)
        };
        if a == b {
            known = true;
            break;
        }
    }
    if !known {
        return E_NOINTERFACE;
    }
    unsafe {
        *out = this as *mut c_void;
        env_options_add_ref(this);
    }
    S_OK
}

unsafe extern "system" fn env_options_add_ref(this: *mut EnvOptions) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn env_options_release(this: *mut EnvOptions) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        (*this).refs
    }
}

/// The loader frees this with `CoTaskMemFree`, so the copy must come from the
/// COM allocator rather than the object's own buffer.
unsafe extern "system" fn env_options_get_arguments(this: *mut EnvOptions, out: *mut *mut u16) -> Hr {
    let value = unsafe { &(*this).arguments };
    unsafe { task_wide_copy(value, out) }
}

unsafe extern "system" fn env_options_put_arguments(_this: *mut EnvOptions, _value: *const u16) -> Hr {
    S_OK
}

/// Copy a NUL-terminated wide string into COM task memory.
unsafe fn task_wide_copy(value: &[u16], out: *mut *mut u16) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    if value.is_empty() {
        unsafe { *out = std::ptr::null_mut() };
        return S_OK;
    }
    let memory = unsafe { crate::win32::CoTaskMemAlloc(value.len() * 2) } as *mut u16;
    if memory.is_null() {
        return E_OUTOFMEMORY;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), memory, value.len());
        *out = memory;
    }
    S_OK
}

/// The loader rejects a missing target version (E_INVALIDARG). Microsoft's own
/// options class defaults it to the runtime it was built against; Alice passes
/// the version of the runtime it found on disk.
unsafe extern "system" fn env_options_get_version(this: *mut EnvOptions, out: *mut *mut u16) -> Hr {
    let value = unsafe { &(*this).version };
    unsafe { task_wide_copy(value, out) }
}

unsafe extern "system" fn env_options_get_empty(_this: *mut EnvOptions, out: *mut *mut u16) -> Hr {
    if !out.is_null() {
        unsafe { *out = std::ptr::null_mut() };
    }
    S_OK
}

unsafe extern "system" fn env_options_put_ignore(_this: *mut EnvOptions, _value: *const u16) -> Hr {
    S_OK
}

/// Never sign in with the Windows account. WebView2 would otherwise offer
/// silent SSO into Microsoft services.
unsafe extern "system" fn env_options_get_sso(_this: *mut EnvOptions, out: *mut i32) -> Hr {
    if !out.is_null() {
        unsafe { *out = 0 };
    }
    S_OK
}

unsafe extern "system" fn env_options_put_sso(_this: *mut EnvOptions, _value: i32) -> Hr {
    S_OK
}

unsafe extern "system" fn suspend_qi(
    this: *mut SuspendHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = this as *mut c_void;
        suspend_add_ref(this);
    }
    S_OK
}

unsafe extern "system" fn suspend_add_ref(this: *mut SuspendHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn suspend_release(this: *mut SuspendHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        let refs = (*this).refs;
        if refs == 0 {
            drop(Box::from_raw(this));
        }
        refs
    }
}

unsafe extern "system" fn suspend_invoke(this: *mut SuspendHandler, hr: Hr, ok: i32) -> Hr {
    unsafe {
        let callback = (*this).callback;
        callback((*this).app, (*this).tag, hr >= 0 && ok != 0);
    }
    S_OK
}

unsafe extern "system" fn script_qi(
    this: *mut ScriptHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = this as *mut c_void;
        script_add_ref(this);
    }
    S_OK
}

unsafe extern "system" fn script_add_ref(this: *mut ScriptHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn script_release(this: *mut ScriptHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        let refs = (*this).refs;
        if refs == 0 {
            drop(Box::from_raw(this));
        }
        refs
    }
}

unsafe extern "system" fn script_invoke(
    this: *mut ScriptHandler,
    hr: Hr,
    id: *const u16,
) -> Hr {
    unsafe {
        let callback = (*this).callback;
        callback((*this).app, (*this).tag, (*this).generation, hr, id);
    }
    S_OK
}

unsafe extern "system" fn execute_qi(
    this: *mut ExecuteHandler,
    _iid: *const c_void,
    out: *mut *mut c_void,
) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = this as *mut c_void;
        execute_add_ref(this);
    }
    S_OK
}

unsafe extern "system" fn execute_add_ref(this: *mut ExecuteHandler) -> u32 {
    unsafe {
        (*this).refs += 1;
        (*this).refs
    }
}

unsafe extern "system" fn execute_release(this: *mut ExecuteHandler) -> u32 {
    unsafe {
        (*this).refs = (*this).refs.saturating_sub(1);
        let refs = (*this).refs;
        if refs == 0 {
            drop(Box::from_raw(this));
        }
        refs
    }
}

unsafe extern "system" fn execute_invoke(
    this: *mut ExecuteHandler,
    hr: Hr,
    result: *const u16,
) -> Hr {
    unsafe {
        let callback = (*this).callback;
        callback((*this).app, (*this).tag, (*this).generation, hr, result);
    }
    S_OK
}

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

/// Ask any COM object for one of its interfaces. Every WebView2 object starts
/// with the same `QueryInterface`/`AddRef`/`Release` slots.
unsafe fn query_interface(object: *mut c_void, iid: &GUID) -> *mut c_void {
    if object.is_null() {
        return std::ptr::null_mut();
    }
    let mut out: *mut c_void = std::ptr::null_mut();
    let qi = unsafe { vtbl::<ControllerVtbl>(object).query_interface };
    let hr = unsafe { qi(object, iid as *const GUID as *const c_void, &mut out) };
    if hr < 0 {
        std::ptr::null_mut()
    } else {
        out
    }
}

/// Call a one-argument setter on an interface whose full vtable is not
/// declared (versioned WebView2 interfaces only append methods).
unsafe fn put_bool_slot(object: *mut c_void, slot: usize, value: bool) -> Hr {
    let table = unsafe { *(object as *mut *const *const c_void) };
    let entry = unsafe { *table.add(slot) };
    let setter: unsafe extern "system" fn(*mut c_void, i32) -> Hr =
        unsafe { std::mem::transmute(entry) };
    unsafe { setter(object, value as i32) }
}

/// Query an interface and read one vtable slot. The caller must release the
/// returned object.
unsafe fn interface_entry(
    object: *mut c_void,
    iid: &GUID,
    slot: usize,
) -> (*mut c_void, *const c_void) {
    let interface = unsafe { query_interface(object, iid) };
    if interface.is_null() {
        return (interface, std::ptr::null());
    }
    let table = unsafe { *(interface as *mut *const *const c_void) };
    (interface, unsafe { *table.add(slot) })
}

/// Create the environment options object with Alice's hardened switches.
pub unsafe fn env_options(arguments: &str, target_version: &str) -> *mut EnvOptions {
    Box::into_raw(Box::new(EnvOptions {
        vtbl: &ENV_OPTIONS_VTBL,
        refs: 1,
        arguments: crate::win32::wide(arguments),
        version: crate::win32::wide(target_version),
    }))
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

/// Subscribe to ZoomFactorChanged (ICoreWebView2Controller slot 9). The event
/// fires for controller zoom changes, including Ctrl+wheel inside the page.
pub unsafe fn controller_add_zoom_changed(
    controller: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) {
    let handler = unsafe { event_handler(app, tag, EVENT_ZOOM_CHANGED, callback) };
    let mut token: Token = 0;
    unsafe {
        (vtbl::<ControllerVtbl>(controller).add_zoom_factor_changed)(controller, handler, &mut token);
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
        // Web messages stay on for internal page links (alice: actions); the
        // host ignores every message from a tab that is not an internal page.
        // No alert/confirm popups, no status bar, no host objects. DevTools
        // stay enabled for F12 and the menu. The engine context menu is off:
        // pages send the right click to the host, which draws Alice's rounded
        // menu instead.
        (vt.put_web_message)(settings, 1);
        (vt.put_script_dialogs)(settings, 0);
        (vt.put_status_bar)(settings, 0);
        (vt.put_devtools)(settings, 1);
        (vt.put_context_menus)(settings, 0);
        (vt.put_host_objects)(settings, 0);
    }
    // ICoreWebView2Settings4: no form autofill and no password autosave.
    let s4 = unsafe { query_interface(settings, &IID_SETTINGS4) };
    if !s4.is_null() {
        unsafe {
            put_bool_slot(s4, 26, false);
            put_bool_slot(s4, 28, false);
            com_release(s4);
        }
    }
    // ICoreWebView2Settings8: SmartScreen sends URLs to Microsoft. Off.
    let s8 = unsafe { query_interface(settings, &IID_SETTINGS8) };
    if !s8.is_null() {
        unsafe {
            put_bool_slot(s8, 36, false);
            com_release(s8);
        }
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

/// Subscribe to WebMessageReceived on ICoreWebView2 (slot 34). Internal pages
/// post their alice: action links through window.chrome.webview.postMessage.
pub unsafe fn core_add_web_message_received(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    let handler = unsafe { event_handler(app, tag, EVENT_WEB_MESSAGE, callback) };
    let mut token: Token = 0;
    unsafe { (vtbl::<CoreVtbl>(core).add_web_message_received)(core, handler, &mut token) }
}

/// String posted by the page, or an empty string when the message is not a
/// plain string.
pub unsafe fn web_message_string(args: *mut c_void) -> String {
    let mut message = std::ptr::null_mut();
    let hr = unsafe {
        (vtbl::<WebMessageArgsVtbl>(args).try_get_web_message_as_string)(args, &mut message)
    };
    if hr < 0 || message.is_null() {
        return String::new();
    }
    unsafe { crate::win32::take_com_string(message) }
}

/// Permission kind a page is asking for, or 0 when unknown.
pub unsafe fn permission_kind(args: *mut c_void) -> i32 {
    let mut kind = 0i32;
    unsafe {
        (vtbl::<PermissionArgsVtbl>(args).get_kind)(args, &mut kind);
    }
    kind
}

/// True when the permission request came from a user click or key gesture.
pub unsafe fn permission_user_initiated(args: *mut c_void) -> bool {
    let mut value = 0i32;
    unsafe {
        (vtbl::<PermissionArgsVtbl>(args).get_is_user_initiated)(args, &mut value);
    }
    value != 0
}

/// COREWEBVIEW2_PERMISSION_STATE_DENY. Location, notifications, sensors,
/// clipboard reads and every other prompt are refused without UI or a remote
/// lookup. Autoplay is allowed; microphone and camera need a user gesture.
pub unsafe fn permission_deny(args: *mut c_void) {
    unsafe {
        (vtbl::<PermissionArgsVtbl>(args).put_state)(args, 2);
    }
}

/// COREWEBVIEW2_PERMISSION_STATE_ALLOW, used only for autoplay and for
/// user-initiated microphone or camera requests.
pub unsafe fn permission_allow(args: *mut c_void) {
    unsafe {
        (vtbl::<PermissionArgsVtbl>(args).put_state)(args, 1);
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

/// Register a script that runs in every new document before page scripts.
/// The completion handler receives an id that can later remove the script.
pub unsafe fn core_add_document_script(
    core: *mut c_void,
    script: &str,
    app: *mut c_void,
    tag: usize,
    generation: u64,
    callback: ScriptCallback,
) -> Hr {
    let script = crate::win32::wide(script);
    let handler = Box::into_raw(Box::new(ScriptHandler {
        vtbl: &SCRIPT_VTBL,
        refs: 1,
        app,
        tag,
        generation,
        callback,
    }));
    let hr = unsafe {
        (vtbl::<CoreVtbl>(core).add_script_to_execute)(core, script.as_ptr(), handler)
    };
    unsafe {
        script_release(handler);
    }
    hr
}

pub unsafe fn core_remove_document_script(core: *mut c_void, id: &str) -> Hr {
    let id = crate::win32::wide(id);
    unsafe { (vtbl::<CoreVtbl>(core).remove_script_to_execute)(core, id.as_ptr()) }
}

pub unsafe fn core_reload(core: *mut c_void) {
    unsafe {
        (vtbl::<CoreVtbl>(core).reload)(core);
    }
}

pub unsafe fn core_can_go_back(core: *mut c_void) -> bool {
    let mut value = 0i32;
    unsafe {
        (vtbl::<CoreVtbl>(core).get_can_go_back)(core, &mut value);
    }
    value != 0
}

pub unsafe fn core_can_go_forward(core: *mut c_void) -> bool {
    let mut value = 0i32;
    unsafe {
        (vtbl::<CoreVtbl>(core).get_can_go_forward)(core, &mut value);
    }
    value != 0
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
        let text = crate::win32::take_com_string(uri);
        com_release(request);
        text
    }
}

/// Borrowed request object with one added reference, so a deferred rewrite can
/// call `web_resource_put_uri` after the event handler returned.
pub unsafe fn web_resource_request(args: *mut c_void) -> *mut c_void {
    if args.is_null() {
        return std::ptr::null_mut();
    }
    let mut request = std::ptr::null_mut();
    unsafe {
        (vtbl::<WebResourceArgsVtbl>(args).get_request)(args, &mut request);
        if !request.is_null() {
            (vtbl::<WebResourceRequestVtbl>(request).add_ref)(request);
        }
    }
    request
}

/// Deferral (slot 6) that keeps the request open until `deferral_complete`.
pub unsafe fn web_resource_deferral(args: *mut c_void) -> *mut c_void {
    let mut deferral = std::ptr::null_mut();
    if args.is_null() {
        return deferral;
    }
    let hr = unsafe { (vtbl::<WebResourceArgsVtbl>(args).get_deferral)(args, &mut deferral) };
    if hr < 0 {
        std::ptr::null_mut()
    } else {
        deferral
    }
}

/// Rewrite the request URI (request slot 4) before the network sends it.
pub unsafe fn web_resource_put_uri(request: *mut c_void, uri: &str) -> bool {
    if request.is_null() {
        return false;
    }
    let wide = crate::win32::wide(uri);
    unsafe { (vtbl::<WebResourceRequestVtbl>(request).put_uri)(request, wide.as_ptr()) >= 0 }
}

thread_local! {
    /// Wide header names and values are static for the life of the process.
    /// Every request shapes about twenty headers, so caching the UTF-16
    /// buffers removes that many allocations from the per-request path.
    static WIDE_HEADER_NAMES: RefCell<HashMap<&'static str, Vec<u16>>> =
        RefCell::new(HashMap::new());
    static WIDE_HEADER_VALUES: RefCell<HashMap<&'static str, Vec<u16>>> =
        RefCell::new(HashMap::new());
}

fn with_wide_name<R>(text: &'static str, f: impl FnOnce(*const u16) -> R) -> R {
    WIDE_HEADER_NAMES.with(|cache| {
        let mut map = cache.borrow_mut();
        let wide = map.entry(text).or_insert_with(|| crate::win32::wide(text));
        f(wide.as_ptr())
    })
}

fn with_wide_value<R>(text: &'static str, f: impl FnOnce(*const u16) -> R) -> R {
    WIDE_HEADER_VALUES.with(|cache| {
        let mut map = cache.borrow_mut();
        let wide = map.entry(text).or_insert_with(|| crate::win32::wide(text));
        f(wide.as_ptr())
    })
}

/// Apply the engine's header plan to a request before the network sees it:
/// assert DNT and Sec-GPC, strip client hints and (cross-site) the referrer.
/// Returns true when the request carried a mutable header collection.
pub unsafe fn web_resource_shape(args: *mut c_void, plan: &HeaderPlan) -> bool {
    let mut request = std::ptr::null_mut();
    unsafe {
        (vtbl::<WebResourceArgsVtbl>(args).get_request)(args, &mut request);
        if request.is_null() {
            return false;
        }
        let mut headers = std::ptr::null_mut();
        (vtbl::<WebResourceRequestVtbl>(request).get_headers)(request, &mut headers);
        if headers.is_null() {
            com_release(request);
            return false;
        }
        let vt = vtbl::<HttpHeadersVtbl>(headers);
        for &(name, value) in plan.set {
            with_wide_name(name, |name_ptr| {
                with_wide_value(value, |value_ptr| {
                    (vt.set_header)(headers, name_ptr, value_ptr);
                });
            });
        }
        for &name in plan.remove {
            let canonical = canonical_header(name);
            if canonical == "Referer" {
                // The network stack recomputes Referer after this event, so
                // RemoveHeader is a no-op for it. Setting it to an empty value
                // wins and Chromium then omits the header on the wire
                // (scripts/test-headers.ps1 proves this against a live socket).
                with_wide_name(canonical, |name_ptr| {
                    with_wide_value("", |value_ptr| {
                        (vt.set_header)(headers, name_ptr, value_ptr);
                    });
                });
            } else {
                with_wide_name(canonical, |name_ptr| {
                    (vt.remove_header)(headers, name_ptr);
                });
            }
        }
        com_release(headers);
        com_release(request);
        true
    }
}

/// Canonical header casing for the static plan lists. Unknown names pass
/// through unchanged; every plan header is in this table.
fn canonical_header(name: &'static str) -> &'static str {
    match name {
        "referer" => "Referer",
        "x-client-data" => "X-Client-Data",
        "sec-ch-ua" => "Sec-Ch-Ua",
        "sec-ch-ua-mobile" => "Sec-Ch-Ua-Mobile",
        "sec-ch-ua-platform" => "Sec-Ch-Ua-Platform",
        "sec-ch-ua-arch" => "Sec-Ch-Ua-Arch",
        "sec-ch-ua-model" => "Sec-Ch-Ua-Model",
        "sec-ch-ua-bitness" => "Sec-Ch-Ua-Bitness",
        "sec-ch-ua-full-version" => "Sec-Ch-Ua-Full-Version",
        "sec-ch-ua-full-version-list" => "Sec-Ch-Ua-Full-Version-List",
        "sec-ch-ua-platform-version" => "Sec-Ch-Ua-Platform-Version",
        "sec-ch-ua-wow64" => "Sec-Ch-Ua-Wow64",
        "sec-ch-ua-form-factors" => "Sec-Ch-Ua-Form-Factors",
        "sec-ch-prefers-color-scheme" => "Sec-Ch-Prefers-Color-Scheme",
        "sec-ch-prefers-reduced-motion" => "Sec-Ch-Prefers-Reduced-Motion",
        "sec-ch-prefers-contrast" => "Sec-Ch-Prefers-Contrast",
        "sec-ch-viewport-width" => "Sec-Ch-Viewport-Width",
        "sec-ch-viewport-height" => "Sec-Ch-Viewport-Height",
        "sec-ch-device-memory" => "Sec-Ch-Device-Memory",
        "sec-ch-dpr" => "Sec-Ch-Dpr",
        "dnt" => "Dnt",
        "sec-gpc" => "Sec-Gpc",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::canonical_header;
    use alice_core::privacy::{HEADER_REMOVE_ALL, HEADER_SET};

    fn title_case(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        let mut upper = true;
        for ch in name.chars() {
            if ch == '-' {
                upper = true;
                out.push('-');
            } else if upper {
                out.extend(ch.to_uppercase());
                upper = false;
            } else {
                out.push(ch);
            }
        }
        out
    }

    #[test]
    fn every_plan_header_has_a_cached_canonical_name() {
        for &name in HEADER_REMOVE_ALL {
            assert_eq!(canonical_header(name), title_case(name), "{name}");
        }
        for &(name, _) in HEADER_SET {
            assert_eq!(canonical_header(name), title_case(name), "{name}");
        }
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

/// True when the new window request came from a user gesture such as a click
/// on a link or a form button (slot 8); script `window.open` without one is
/// false, so Alice can apply the popup-blocking rule Edge applies in its own
/// window.
pub unsafe fn new_window_is_user_initiated(args: *mut c_void) -> bool {
    if args.is_null() {
        return false;
    }
    let mut value = 0i32;
    let hr = unsafe { (vtbl::<NewWindowArgsVtbl>(args).get_is_user_initiated)(args, &mut value) };
    hr >= 0 && value != 0
}

/// Take a deferral (slot 9) on NewWindowRequested so the host can create the
/// new tab's view and hand it to the engine before the request completes.
pub unsafe fn new_window_deferral(args: *mut c_void) -> *mut c_void {
    let mut deferral = std::ptr::null_mut();
    if args.is_null() {
        return deferral;
    }
    let hr = unsafe { (vtbl::<NewWindowArgsVtbl>(args).get_deferral)(args, &mut deferral) };
    if hr < 0 {
        std::ptr::null_mut()
    } else {
        deferral
    }
}

/// Host the new window in `core` (put_NewWindow, slot 4). The engine then runs
/// the original navigation there, including a form POST body.
pub unsafe fn new_window_set(args: *mut c_void, core: *mut c_void) -> bool {
    if args.is_null() || core.is_null() {
        return false;
    }
    unsafe { (vtbl::<NewWindowArgsVtbl>(args).put_new_window)(args, core) >= 0 }
}

/// Complete a deferral taken with `new_window_deferral` (slot 3).
pub unsafe fn deferral_complete(deferral: *mut c_void) {
    if deferral.is_null() {
        return;
    }
    unsafe {
        (vtbl::<DeferralVtbl>(deferral).complete)(deferral);
    }
}

pub unsafe fn accelerator_key(args: *mut c_void) -> u32 {
    let mut key = 0u32;
    unsafe {
        (vtbl::<AccelArgsVtbl>(args).get_virtual_key)(args, &mut key);
    }
    key
}

/// True when the accelerator key event is an auto-repeat (KeyEventLParam bit
/// 30, the same bit as WM_KEYDOWN lParam). Holding F11 must toggle once.
pub unsafe fn accelerator_key_repeat(args: *mut c_void) -> bool {
    // KeyEventLParam is an INT in the WebView2 IDL; an isize slot stays safe
    // whether the engine writes 4 or 8 bytes.
    let mut lparam: isize = 0;
    unsafe {
        let get = vtbl::<AccelArgsVtbl>(args).get_key_event_lparam;
        (get)(args, &mut lparam);
    }
    (lparam as usize & (1 << 30)) != 0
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

/// Read the muted flag through ICoreWebView2_8 (vtable slot 83).
pub unsafe fn core_is_muted(core: *mut c_void) -> Option<bool> {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_8, 83) };
    if object.is_null() {
        return None;
    }
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let mut value = 0i32;
    let ok = unsafe { get(object, &mut value) } >= 0;
    unsafe { com_release(object) };
    ok.then_some(value != 0)
}

/// Mute or unmute every audio stream in one view (ICoreWebView2_8 slot 84).
pub unsafe fn core_set_muted(core: *mut c_void, muted: bool) -> bool {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_8, 84) };
    if object.is_null() {
        return false;
    }
    let set: unsafe extern "system" fn(*mut c_void, i32) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let ok = unsafe { set(object, muted as i32) } >= 0;
    unsafe { com_release(object) };
    ok
}

/// True while this view is producing audio (ICoreWebView2_8 slot 87).
pub unsafe fn core_is_playing_audio(core: *mut c_void) -> Option<bool> {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_8, 87) };
    if object.is_null() {
        return None;
    }
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let mut value = 0i32;
    let ok = unsafe { get(object, &mut value) } >= 0;
    unsafe { com_release(object) };
    ok.then_some(value != 0)
}

/// Subscribe to IsMutedChanged (slot 81) and IsDocumentPlayingAudioChanged
/// (slot 85) on ICoreWebView2_8. Both callbacks carry the view as sender.
pub unsafe fn core_add_audio_events(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) {
    let object = unsafe { query_interface(core, &IID_CORE_8) };
    if object.is_null() {
        return;
    }
    let table = unsafe { *(object as *mut *const *const c_void) };
    for slot in [81usize, 85usize] {
        let handler = unsafe { event_handler(app, tag, EVENT_AUDIO, callback) };
        let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
            unsafe { std::mem::transmute(*table.add(slot)) };
        let mut token: Token = 0;
        unsafe {
            let _ = add(object, handler, &mut token);
        }
    }
    unsafe { com_release(object) };
}

/// ICoreWebView2LaunchingExternalUriSchemeEventArgs vtable: IUnknown (3),
/// get_Uri (3), get_InitiatingOrigin (4), get_IsUserInitiated (5),
/// get_Cancel (6), put_Cancel (7).
#[repr(C)]
struct ExternalUriArgsVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: *const c_void,
    get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    get_origin: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr,
    get_user_initiated: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    get_cancel: *const c_void,
    put_cancel: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
}

/// A page-initiated external URI launch reported by WebView2.
pub struct ExternalUri {
    pub uri: String,
    pub origin: String,
    pub user_initiated: bool,
}

/// ICoreWebView2_18::add_LaunchingExternalUriScheme. The handler decides each
/// launch: it cancels the engine launch and its blocking "open this app?"
/// prompt, then starts the Roblox launcher itself for a Roblox Play link.
pub unsafe fn core_add_external_uri_handler(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) {
    let object = unsafe { query_interface(core, &IID_CORE_18) };
    if object.is_null() {
        return;
    }
    let table = unsafe { *(object as *mut *const *const c_void) };
    let handler = unsafe { event_handler(app, tag, EVENT_EXTERNAL_URI, callback) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(*table.add(117)) };
    let mut token: Token = 0;
    unsafe {
        let _ = add(object, handler, &mut token);
        com_release(object);
    }
}

/// Read the URI, the initiating origin and the user-gesture flag from
/// LaunchingExternalUriScheme args.
pub unsafe fn external_uri_request(args: *mut c_void) -> ExternalUri {
    let vt = unsafe { vtbl::<ExternalUriArgsVtbl>(args) };
    let mut uri = std::ptr::null_mut();
    let mut origin = std::ptr::null_mut();
    let mut user_initiated = 0i32;
    unsafe {
        (vt.get_uri)(args, &mut uri);
        (vt.get_origin)(args, &mut origin);
        let _ = (vt.get_user_initiated)(args, &mut user_initiated);
    }
    ExternalUri {
        uri: crate::win32::take_com_string(uri),
        origin: crate::win32::take_com_string(origin),
        user_initiated: user_initiated != 0,
    }
}

/// Cancel the launch from LaunchingExternalUriScheme args (put_Cancel, slot 7).
/// The engine then starts no app and shows no dialog.
pub unsafe fn external_uri_cancel(args: *mut c_void) {
    let vt = unsafe { vtbl::<ExternalUriArgsVtbl>(args) };
    unsafe {
        (vt.put_cancel)(args, 1);
    }
}

/// Open the WebView2 DevTools window of one view.
pub unsafe fn core_open_devtools(core: *mut c_void) -> Hr {
    if core.is_null() {
        return -1;
    }
    unsafe { (vtbl::<CoreVtbl>(core).open_devtools_window)(core) }
}

/// ICoreWebView2_19::put_MemoryUsageTargetLevel. `low` asks the renderer to
/// trim its working set; it is a hint, not a suspend.
pub unsafe fn core_set_memory_low(core: *mut c_void, low: bool) -> bool {
    let object = unsafe { query_interface(core, &IID_CORE_19) };
    if object.is_null() {
        return false;
    }
    let ok = unsafe { put_bool_slot(object, 120, low) } >= 0;
    unsafe { com_release(object) };
    ok
}

/// ICoreWebView2_3::TrySuspend. The request is asynchronous: `callback` gets
/// the real outcome. When it succeeds the WebView stops running scripts and
/// releases its renderer resources until it is resumed.
pub unsafe fn core_try_suspend(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: SuspendCallback,
) -> bool {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_3, 68) };
    if object.is_null() {
        return false;
    }
    let handler = Box::into_raw(Box::new(SuspendHandler {
        vtbl: &SUSPEND_VTBL,
        refs: 1,
        app,
        tag,
        callback,
    }));
    let try_suspend: unsafe extern "system" fn(*mut c_void, *mut SuspendHandler) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let hr = unsafe { try_suspend(object, handler) };
    unsafe {
        suspend_release(handler);
        com_release(object);
    }
    hr >= 0
}

/// ICoreWebView2_3::Resume. Safe to call on a view that is not suspended.
pub unsafe fn core_resume(core: *mut c_void) -> bool {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_3, 69) };
    if object.is_null() {
        return false;
    }
    let resume: unsafe extern "system" fn(*mut c_void) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let ok = unsafe { resume(object) } >= 0;
    unsafe { com_release(object) };
    ok
}

/// ICoreWebView2Controller2::put_DefaultBackgroundColor (slot 27). A dark
/// default background removes the white flash before a page paints and shows
/// the chrome colour behind transparent pages.
pub unsafe fn controller_set_dark_background(controller: *mut c_void) -> bool {
    let object = unsafe { query_interface(controller, &IID_CONTROLLER2) };
    if object.is_null() {
        return false;
    }
    let table = unsafe { *(object as *mut *const *const c_void) };
    let put: unsafe extern "system" fn(*mut c_void, Color) -> Hr =
        unsafe { std::mem::transmute(*table.add(27)) };
    let color = Color {
        a: 0xff,
        r: 0x0f,
        g: 0x10,
        b: 0x14,
    };
    let ok = unsafe { put(object, color) } >= 0;
    unsafe { com_release(object) };
    ok
}

/// Force `prefers-color-scheme: dark` for every page through
/// ICoreWebView2_13::get_Profile (slot 105) and
/// ICoreWebView2Profile::put_PreferredColorScheme (slot 9, DARK = 2).
pub unsafe fn core_set_dark_scheme(core: *mut c_void) -> bool {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_13, 105) };
    if object.is_null() {
        return false;
    }
    let get_profile: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let mut profile = std::ptr::null_mut();
    let mut ok = false;
    if unsafe { get_profile(object, &mut profile) } >= 0 && !profile.is_null() {
        let profile_object = unsafe { query_interface(profile, &IID_PROFILE) };
        if !profile_object.is_null() {
            let table = unsafe { *(profile_object as *mut *const *const c_void) };
            let put: unsafe extern "system" fn(*mut c_void, i32) -> Hr =
                unsafe { std::mem::transmute(*table.add(9)) };
            ok = unsafe { put(profile_object, 2) } >= 0;
            unsafe { com_release(profile_object) };
        }
        unsafe { com_release(profile) };
    }
    unsafe { com_release(object) };
    ok
}

/// Subscribe to iframe creation events on ICoreWebView2_4 (slot 73).
pub unsafe fn core_add_frame_created(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_4, 73) };
    if object.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let handler = unsafe { event_handler(app, tag, EVENT_FRAME_CREATED, callback) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let mut token: Token = 0;
    let hr = unsafe { add(object, handler, &mut token) };
    unsafe { com_release(object) };
    hr
}

/// Subscribe to DownloadStarting on ICoreWebView2_4 (slot 75). Args carry the
/// download operation (slot 3), ResultFilePath (slots 6/7) and Handled (8/9).
pub unsafe fn core_add_download_starting(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    let (object, entry) = unsafe { interface_entry(core, &IID_CORE_4, 75) };
    if object.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let handler = unsafe { event_handler(app, tag, EVENT_DOWNLOAD_STARTING, callback) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(entry) };
    let mut token: Token = 0;
    let hr = unsafe { add(object, handler, &mut token) };
    unsafe { com_release(object) };
    hr
}

/// Subscribe to ContainsFullScreenElementChanged on ICoreWebView2 (slot 52).
/// The event fires when the document enters or leaves an HTML fullscreen
/// element, such as a video player's fullscreen button or a page script.
pub unsafe fn core_add_fullscreen_changed(
    core: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    if core.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let handler = unsafe { event_handler(app, tag, EVENT_FULLSCREEN, callback) };
    let add = unsafe { vtbl::<CoreVtbl>(core).add_contains_full_screen_element_changed };
    let mut token: Token = 0;
    unsafe { add(core, handler, &mut token) }
}

/// True while the view's document holds a fullscreen element
/// (ICoreWebView2 slot 54, get_ContainsFullScreenElement).
pub unsafe fn core_contains_fullscreen(core: *mut c_void) -> bool {
    if core.is_null() {
        return false;
    }
    let get = unsafe { vtbl::<CoreVtbl>(core).get_contains_full_screen_element };
    let mut value = 0i32;
    unsafe { get(core, &mut value) >= 0 && value != 0 }
}

/// Suggested file path of a DownloadStarting event args object (slot 6).
pub unsafe fn download_starting_path(args: *mut c_void) -> String {
    if args.is_null() {
        return String::new();
    }
    let table = unsafe { *(args as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr =
        unsafe { std::mem::transmute(*table.add(6)) };
    let mut path = std::ptr::null_mut();
    if unsafe { get(args, &mut path) } < 0 {
        return String::new();
    }
    unsafe { crate::win32::take_com_string(path) }
}

/// Put_ResultFilePath (slot 7). True when the engine accepted the path.
pub unsafe fn download_start_path(args: *mut c_void, path: &str) -> bool {
    if args.is_null() {
        return false;
    }
    let table = unsafe { *(args as *mut *const *const c_void) };
    let put: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr =
        unsafe { std::mem::transmute(*table.add(7)) };
    let wide = crate::win32::wide(path);
    unsafe { put(args, wide.as_ptr()) >= 0 }
}

/// Put_Handled (slot 9). True suppresses the engine download dialog.
pub unsafe fn download_start_handled(args: *mut c_void, handled: bool) {
    if args.is_null() {
        return;
    }
    let table = unsafe { *(args as *mut *const *const c_void) };
    let put: unsafe extern "system" fn(*mut c_void, i32) -> Hr =
        unsafe { std::mem::transmute(*table.add(9)) };
    unsafe {
        let _ = put(args, if handled { 1 } else { 0 });
    }
}

/// Download operation carried by DownloadStarting event args (slot 3).
pub unsafe fn download_starting_operation(args: *mut c_void) -> *mut c_void {
    if args.is_null() {
        return std::ptr::null_mut();
    }
    let table = unsafe { *(args as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(3)) };
    let mut operation = std::ptr::null_mut();
    if unsafe { get(args, &mut operation) } < 0 {
        return std::ptr::null_mut();
    }
    operation
}

/// Subscribe to StateChanged on an ICoreWebView2DownloadOperation (slot 7).
pub unsafe fn download_add_state_changed(
    operation: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    if operation.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let handler = unsafe { event_handler(app, tag, EVENT_DOWNLOAD_STATE, callback) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(*table.add(7)) };
    let mut token: Token = 0;
    unsafe { add(operation, handler, &mut token) }
}

/// Subscribe to BytesReceivedChanged on an ICoreWebView2DownloadOperation
/// (slot 3). This event drives the live progress, speed and percentage.
pub unsafe fn download_add_progress_changed(
    operation: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    if operation.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let handler = unsafe { event_handler(app, tag, EVENT_DOWNLOAD_PROGRESS, callback) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(*table.add(3)) };
    let mut token: Token = 0;
    unsafe { add(operation, handler, &mut token) }
}

/// Current COREWEBVIEW2_DOWNLOAD_STATE of an operation (slot 16):
/// 0 = in progress, 1 = interrupted, 2 = completed.
pub unsafe fn download_state(operation: *mut c_void) -> i32 {
    if operation.is_null() {
        return 1;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(*table.add(16)) };
    let mut state = 0i32;
    if unsafe { get(operation, &mut state) } < 0 {
        return 1;
    }
    state
}

/// Bytes received and expected total (slots 13 and 12). A total below zero
/// or zero means the server sent no usable Content-Length.
pub unsafe fn download_bytes(operation: *mut c_void) -> (i64, i64) {
    if operation.is_null() {
        return (0, -1);
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let received: unsafe extern "system" fn(*mut c_void, *mut i64) -> Hr =
        unsafe { std::mem::transmute(*table.add(13)) };
    let total: unsafe extern "system" fn(*mut c_void, *mut i64) -> Hr =
        unsafe { std::mem::transmute(*table.add(12)) };
    let mut bytes = 0i64;
    let mut expected = -1i64;
    unsafe {
        let _ = received(operation, &mut bytes);
        let _ = total(operation, &mut expected);
    }
    (bytes, expected)
}

/// COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON (slot 17). 0 when not interrupted.
pub unsafe fn download_interrupt_reason(operation: *mut c_void) -> i32 {
    if operation.is_null() {
        return 0;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(*table.add(17)) };
    let mut reason = 0i32;
    if unsafe { get(operation, &mut reason) } < 0 {
        return 0;
    }
    reason
}

/// get_CanResume (slot 21): the operation may be resumed after an interruption.
pub unsafe fn download_can_resume(operation: *mut c_void) -> bool {
    if operation.is_null() {
        return false;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(*table.add(21)) };
    let mut value = 0i32;
    unsafe { get(operation, &mut value) >= 0 && value != 0 }
}

/// Pause, Resume and Cancel on the download operation (slots 19, 20 and 18).
pub unsafe fn download_pause(operation: *mut c_void) -> Hr {
    if operation.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let call: unsafe extern "system" fn(*mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(19)) };
    unsafe { call(operation) }
}

pub unsafe fn download_resume(operation: *mut c_void) -> Hr {
    if operation.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let call: unsafe extern "system" fn(*mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(20)) };
    unsafe { call(operation) }
}

pub unsafe fn download_cancel(operation: *mut c_void) -> Hr {
    if operation.is_null() {
        return 0x8000_4002u32 as i32;
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let call: unsafe extern "system" fn(*mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(18)) };
    unsafe { call(operation) }
}

/// Source URI of the operation (slot 9).
pub unsafe fn download_uri(operation: *mut c_void) -> String {
    if operation.is_null() {
        return String::new();
    }
    let table = unsafe { *(operation as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hr =
        unsafe { std::mem::transmute(*table.add(9)) };
    let mut uri = std::ptr::null_mut();
    if unsafe { get(operation, &mut uri) } < 0 {
        return String::new();
    }
    unsafe { crate::win32::take_com_string(uri) }
}

/// Frame carried by a FrameCreated event args object (slot 3, owned ref).
pub unsafe fn frame_created_frame(args: *mut c_void) -> *mut c_void {
    if args.is_null() {
        return std::ptr::null_mut();
    }
    let table = unsafe { *(args as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(3)) };
    let mut frame = std::ptr::null_mut();
    if unsafe { get(args, &mut frame) } < 0 {
        return std::ptr::null_mut();
    }
    frame
}

pub unsafe fn frame_query_frame2(frame: *mut c_void) -> *mut c_void {
    unsafe { query_interface(frame, &IID_FRAME2) }
}

pub unsafe fn frame_query_frame3(frame: *mut c_void) -> *mut c_void {
    unsafe { query_interface(frame, &IID_FRAME3) }
}

/// Subscribe to this iframe's Destroyed event (ICoreWebView2Frame slot 8).
pub unsafe fn frame_add_destroyed(
    frame: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> bool {
    if frame.is_null() {
        return false;
    }
    let handler = unsafe { event_handler(app, tag, EVENT_FRAME_DESTROYED, callback) };
    let table = unsafe { *(frame as *mut *const *const c_void) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(*table.add(8)) };
    let mut token: Token = 0;
    unsafe { add(frame, handler, &mut token) >= 0 }
}

/// Route iframe microphone/camera requests through the same gesture policy.
/// ICoreWebView2Frame3 adds PermissionRequested at slot 24.
pub unsafe fn frame_add_permission_requested(
    frame3: *mut c_void,
    app: *mut c_void,
    tag: usize,
    callback: EventCallback,
) -> Hr {
    if frame3.is_null() {
        return 0x8000_4003u32 as i32;
    }
    let handler = unsafe { event_handler(app, tag, EVENT_PERMISSION_REQUESTED, callback) };
    let table = unsafe { *(frame3 as *mut *const *const c_void) };
    let add: unsafe extern "system" fn(*mut c_void, *mut EventHandler, *mut Token) -> Hr =
        unsafe { std::mem::transmute(*table.add(24)) };
    let mut token: Token = 0;
    unsafe { add(frame3, handler, &mut token) }
}

/// Run the probe inside one iframe (ICoreWebView2Frame2 slot 19).
pub unsafe fn frame_execute_script_result(
    frame2: *mut c_void,
    script: &str,
    app: *mut c_void,
    tag: usize,
    generation: u64,
    callback: ScriptResultCallback,
) -> Hr {
    if frame2.is_null() {
        return 0x8000_4003u32 as i32;
    }
    let script = crate::win32::wide(script);
    let handler = Box::into_raw(Box::new(ExecuteHandler {
        vtbl: &EXECUTE_VTBL,
        refs: 1,
        app,
        tag,
        generation,
        callback,
    }));
    let table = unsafe { *(frame2 as *mut *const *const c_void) };
    let run: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void) -> Hr =
        unsafe { std::mem::transmute(*table.add(19)) };
    let hr = unsafe { run(frame2, script.as_ptr(), handler as *mut c_void) };
    unsafe {
        execute_release(handler);
    }
    hr
}

/// Safe to call after destruction: reports whether the iframe is gone.
pub unsafe fn frame_is_destroyed(frame: *mut c_void) -> bool {
    if frame.is_null() {
        return true;
    }
    let table = unsafe { *(frame as *mut *const *const c_void) };
    let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
        unsafe { std::mem::transmute(*table.add(10)) };
    let mut value = 0i32;
    unsafe { get(frame, &mut value) >= 0 && value != 0 }
}

/// Run an expression in the page and hand its JSON result back to `callback`.
/// The result string belongs to WebView2 and is copied before the callback
/// returns to its caller.
pub unsafe fn core_execute_script_result(
    core: *mut c_void,
    script: &str,
    app: *mut c_void,
    tag: usize,
    generation: u64,
    callback: ScriptResultCallback,
) -> Hr {
    let script = crate::win32::wide(script);
    let handler = Box::into_raw(Box::new(ExecuteHandler {
        vtbl: &EXECUTE_VTBL,
        refs: 1,
        app,
        tag,
        generation,
        callback,
    }));
    let run = unsafe { vtbl::<CoreVtbl>(core).execute_script };
    let hr = unsafe { run(core, script.as_ptr(), handler as *mut c_void) };
    unsafe {
        execute_release(handler);
    }
    hr
}

/// Copy a WebView2-owned NUL-terminated wide string without freeing it.
pub unsafe fn read_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
}
