//! Trusted native code is loaded only in this isolated CLI worker. This module
//! owns the foreign pointers; the ETL engine never dereferences them.
mod abi;
use abi::{ApiV1, Buffer, Header};
use libloading::Library;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    io::{Read, Write},
    path::Path,
};
type Result<T> = std::result::Result<T, ()>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Init {
    module: String,
    sha256: String,
    plugin_id: String,
    plugin_version: String,
    config: serde_json::Value,
    columns: Vec<String>,
    outputs: std::collections::BTreeMap<String, String>,
    max_bytes: usize,
}
fn read_frame(r: &mut impl Read, max: usize) -> Result<Option<Vec<u8>>> {
    let mut head = [0; 4];
    // A clean EOF is the failure-cleanup path; partial headers are invalid.
    loop {
        match r.read(&mut head[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
    r.read_exact(&mut head[1..]).map_err(|_| ())?;
    let n = u32::from_be_bytes(head) as usize;
    if n == 0 || n > max {
        return Err(());
    }
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes).map_err(|_| ())?;
    Ok(Some(bytes))
}
fn write_frame(w: &mut impl Write, bytes: &[u8]) -> Result<()> {
    let n = u32::try_from(bytes.len()).map_err(|_| ())?;
    w.write_all(&n.to_be_bytes())
        .and_then(|_| w.write_all(bytes))
        .and_then(|_| w.flush())
        .map_err(|_| ())
}
struct Plugin {
    api: ApiV1,
    context: *mut c_void,
    _library: Library,
}
impl Plugin {
    fn load(c: &Init) -> Result<Self> {
        if !(1..=256 * 1024 * 1024).contains(&c.max_bytes)
            || !c.config.is_object()
            || !Path::new(&c.module).is_absolute()
        {
            return Err(());
        }
        let mut bytes = vec![];
        std::fs::File::open(&c.module)
            .map_err(|_| ())?
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ())?;
        if bytes.len() > 64 * 1024 * 1024
            || c.sha256.to_ascii_lowercase()
                != Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
        {
            return Err(());
        }
        drop(bytes);
        // SAFETY: the operator explicitly trusts this checksum-pinned library.
        // Its constructors/callbacks run in a disposable child, never the engine.
        let library = unsafe { Library::new(&c.module) }.map_err(|_| ())?;
        // SAFETY: the documented symbol is an extern-C v1 table getter. A
        // dishonest pointer can crash this worker, which the parent treats as failure.
        let getter = unsafe {
            library.get::<unsafe extern "C" fn() -> *const ApiV1>(b"hoppin_udf_plugin_v1\0")
        }
        .map_err(|_| ())?;
        let ptr = unsafe { getter() };
        if ptr.is_null() || !(ptr as usize).is_multiple_of(std::mem::align_of::<ApiV1>()) {
            return Err(());
        }
        // Read only the common prefix before accepting the full table size.
        let header = unsafe { ptr.cast::<Header>().read() };
        if header.abi != 1 || header.size != std::mem::size_of::<ApiV1>() {
            return Err(());
        }
        let api = unsafe { ptr.read() };
        let (Some(metadata), Some(init), Some(_), Some(_), Some(_)) = (
            api.metadata,
            api.init,
            api.process,
            api.release,
            api.shutdown,
        ) else {
            return Err(());
        };
        let metadata = unsafe { metadata() };
        let metadata = copy(metadata, 4096)?;
        let meta: serde_json::Value = serde_json::from_slice(&metadata).map_err(|_| ())?;
        if meta["id"].as_str() != Some(&c.plugin_id)
            || meta["version"].as_str() != Some(&c.plugin_version)
        {
            return Err(());
        }
        let init_data=serde_json::to_vec(&serde_json::json!({"protocol":"hoppin-udf-v1","config":c.config,"columns":c.columns,"outputs":c.outputs})).map_err(|_|())?;
        // Borrowed init bytes are valid for the callback only; the plugin must copy.
        let context = unsafe { init(init_data.as_ptr(), init_data.len()) };
        if context.is_null() {
            return Err(());
        }
        Ok(Self {
            api,
            context,
            _library: library,
        })
    }
    fn process(&mut self, request: &[u8], max: usize) -> Result<Vec<u8>> {
        // SAFETY: callbacks and context were validated together, and remain
        // live until shutdown. The request is borrowed only during this call.
        let response =
            unsafe { self.api.process.unwrap()(self.context, request.as_ptr(), request.len()) };
        let result = if response.status == 0 {
            copy(response.data, max)
        } else {
            Err(())
        };
        // Release exactly once, even if status/length/UTF-8/JSON is invalid.
        unsafe { self.api.release.unwrap()(self.context, response.data) };
        result
    }
    fn close(&mut self) -> Result<()> {
        if self.context.is_null() {
            return Ok(());
        }
        let context = std::mem::replace(&mut self.context, std::ptr::null_mut());
        // Shutdown precedes library unload, and is never called twice.
        if unsafe { self.api.shutdown.unwrap()(context) } == 0 {
            Ok(())
        } else {
            Err(())
        }
    }
}
fn copy(buffer: Buffer, max: usize) -> Result<Vec<u8>> {
    if buffer.len > max
        || buffer.len > isize::MAX as usize
        || (buffer.len > 0 && buffer.ptr.is_null())
    {
        return Err(());
    }
    if buffer.len == 0 {
        return Ok(vec![]);
    }
    // SAFETY: a trusted ABI implementation promises a readable buffer of len
    // bytes through its release callback (or until unload for metadata).
    Ok(unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) }.to_vec())
}
impl Drop for Plugin {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
pub(super) fn run() -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let bytes = read_frame(&mut input, 1024 * 1024)?.ok_or(())?;
    let init: Init = serde_json::from_slice(&bytes).map_err(|_| ())?;
    let mut plugin = Plugin::load(&init)?;
    write_frame(&mut output, b"{\"ready\":1}")?;
    while let Some(request) = read_frame(&mut input, init.max_bytes.max(64))? {
        // Close is a separate control frame, never confused with a row batch.
        if request == b"{\"close\":1}" {
            plugin.close()?;
            return write_frame(&mut output, b"{\"closed\":1}");
        }
        if request.len() > init.max_bytes {
            return Err(());
        }
        let result = plugin.process(&request, init.max_bytes)?;
        write_frame(&mut output, &result)?;
    }
    plugin.close()
}
