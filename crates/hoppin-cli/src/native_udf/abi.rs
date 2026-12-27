//! Hoppin native UDF C ABI v1. Match the host OS, architecture and pointer size.
//! Callbacks must not unwind, and their buffers must remain valid until release.
use std::ffi::c_void;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Buffer {
    pub ptr: *const u8,
    pub len: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Response {
    pub status: i32,
    pub data: Buffer,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Header {
    pub size: usize,
    pub abi: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ApiV1 {
    pub header: Header,
    /// Borrowed UTF-8 JSON {"id":"...","version":"..."}, valid until unload.
    pub metadata: Option<unsafe extern "C" fn() -> Buffer>,
    /// Borrowed UTF-8 init JSON; return non-null context, or null after cleanup.
    pub init: Option<unsafe extern "C" fn(*const u8, usize) -> *mut c_void>,
    /// Borrowed request; return owned result, even on a nonzero error status.
    pub process: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize) -> Response>,
    /// Release every process response exactly once, using the plugin allocator.
    pub release: Option<unsafe extern "C" fn(*mut c_void, Buffer)>,
    /// Destroy context exactly once; zero means successful shutdown.
    pub shutdown: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
}
