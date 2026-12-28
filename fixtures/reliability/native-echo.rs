//! Build with `rustc --edition=2024 --crate-type=cdylib native-echo.rs`.
//! Uses C layout, not the unstable Rust ABI. Only use trusted native libraries.
#[path="../../crates/hoppin-cli/src/native_udf/abi.rs"]
mod abi;
use abi::{ApiV1,Buffer,Header,Response};
use std::ffi::c_void;
fn note(_: &str) {}
unsafe extern "C" fn metadata()->Buffer {
    let bytes=br#"{"id":"hoppin.echo","version":"1.0.0"}"#;
    Buffer{ptr:bytes.as_ptr(),len:bytes.len()}
}
unsafe extern "C" fn init(_config:*const u8,_len:usize)->*mut c_void {
    note("init");Box::into_raw(Box::new(0u64)).cast()
}
unsafe extern "C" fn process(context:*mut c_void,input:*const u8,len:usize)->Response {
    note("process");
    // SAFETY: v1 host borrows the input for this callback and supplies our context.
    let count=unsafe { &mut *context.cast::<u64>() };*count+=1;
    let bytes=unsafe { std::slice::from_raw_parts(input,len) }.to_vec();
    let mut bytes=bytes.into_boxed_slice();
    let data=Buffer{ptr:bytes.as_mut_ptr(),len:bytes.len()};std::mem::forget(bytes);
    Response{status:0,data}
}
unsafe extern "C" fn release(_context:*mut c_void,buffer:Buffer) {
    note("release");
    // SAFETY: process allocated this boxed slice with this library's allocator.
    let slice=std::ptr::slice_from_raw_parts_mut(buffer.ptr.cast_mut(),buffer.len);
    unsafe {drop(Box::from_raw(slice));}
}
unsafe extern "C" fn shutdown(context:*mut c_void)->i32 {
    note("shutdown");
    // SAFETY: exactly one successful init owns this context until shutdown.
    unsafe {drop(Box::from_raw(context.cast::<u64>()));}0
}
#[unsafe(no_mangle)]
pub extern "C" fn hoppin_udf_plugin_v1()->*const ApiV1 {
    static API:ApiV1=ApiV1{header:Header{size:std::mem::size_of::<ApiV1>(),abi:1},metadata:Some(metadata),init:Some(init),process:Some(process),release:Some(release),shutdown:Some(shutdown)};
    &API
}
