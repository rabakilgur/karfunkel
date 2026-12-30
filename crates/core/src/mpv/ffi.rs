//! The parts of `mpv/client.h` and `mpv/render.h` that Karfunkel uses.

use std::{
    ffi::{c_char, c_int, c_void},
    path::Path,
    ptr,
};

pub const FORMAT_NONE: c_int = 0;
pub const FORMAT_STRING: c_int = 1;
pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;
pub const FORMAT_NODE: c_int = 6;
pub const FORMAT_NODE_ARRAY: c_int = 7;
pub const FORMAT_NODE_MAP: c_int = 8;

pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_VIDEO_RECONFIG: c_int = 17;
pub const EVENT_PLAYBACK_RESTART: c_int = 21;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;
pub const EVENT_HOOK: c_int = 25;

#[repr(C)]
#[derive(Clone, Copy)]
pub union RawValue {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double: f64,
    pub list: *mut RawNodeList,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawNode {
    pub value: RawValue,
    pub format: c_int,
}

impl Default for RawNode {
    fn default() -> Self {
        Self { value: RawValue { list: ptr::null_mut() }, format: FORMAT_NONE }
    }
}

#[repr(C)]
pub struct RawNodeList {
    pub num: c_int,
    pub values: *mut RawNode,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
pub struct RawEvent {
    pub id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct RawProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct RawEndFile {
    pub reason: c_int,
    pub error: c_int,
}

#[repr(C)]
pub struct RawHook {
    pub name: *const c_char,
    pub id: u64,
}

#[repr(C)]
pub struct RawLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
}

pub const RENDER_PARAM_API_TYPE: c_int = 1;
pub const RENDER_PARAM_SW_SIZE: c_int = 17;
pub const RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const RENDER_PARAM_SW_POINTER: c_int = 20;
pub const RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}

macro_rules! api {
    ($($field:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _library: libloading::Library,
        }

        impl Api {
            pub fn load(path: &Path) -> Result<Self, libloading::Error> {
                // SAFETY: the file is libmpv, whose initialization has no preconditions, and the signatures below follow its headers.
                unsafe {
                    let library = libloading::Library::new(path)?;
                    Ok(Self { $($field: *library.get(concat!($symbol, "\0").as_bytes())?,)* _library: library })
                }
            }
        }
    };
}

api! {
    create = "mpv_create": fn() -> *mut c_void;
    initialize = "mpv_initialize": fn(*mut c_void) -> c_int;
    terminate_destroy = "mpv_terminate_destroy": fn(*mut c_void);
    error_string = "mpv_error_string": fn(c_int) -> *const c_char;
    set_option_string = "mpv_set_option_string": fn(*mut c_void, *const c_char, *const c_char) -> c_int;
    command = "mpv_command": fn(*mut c_void, *mut *const c_char) -> c_int;
    command_async = "mpv_command_async": fn(*mut c_void, u64, *mut *const c_char) -> c_int;
    set_property = "mpv_set_property": fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
    set_property_async = "mpv_set_property_async": fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int;
    get_property = "mpv_get_property": fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
    free_node_contents = "mpv_free_node_contents": fn(*mut RawNode);
    observe_property = "mpv_observe_property": fn(*mut c_void, u64, *const c_char, c_int) -> c_int;
    hook_add = "mpv_hook_add": fn(*mut c_void, u64, *const c_char, c_int) -> c_int;
    hook_continue = "mpv_hook_continue": fn(*mut c_void, u64) -> c_int;
    request_log_messages = "mpv_request_log_messages": fn(*mut c_void, *const c_char) -> c_int;
    wait_event = "mpv_wait_event": fn(*mut c_void, f64) -> *mut RawEvent;
    wakeup = "mpv_wakeup": fn(*mut c_void);
    render_context_create = "mpv_render_context_create": fn(*mut *mut c_void, *mut c_void, *mut RenderParam) -> c_int;
    render_context_set_update_callback = "mpv_render_context_set_update_callback": fn(*mut c_void, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
    render_context_update = "mpv_render_context_update": fn(*mut c_void) -> u64;
    render_context_render = "mpv_render_context_render": fn(*mut c_void, *mut RenderParam) -> c_int;
    render_context_free = "mpv_render_context_free": fn(*mut c_void);
}
