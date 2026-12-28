//! Import-free, checksum-pinned WASM batches. No WASI or host functions are linked.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use wasmi::{
    Config, EnforcedLimits, Engine, ExternType, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc, TypedResumableCall, WasmParams, WasmResults,
};
const MODULE_BYTES: usize = 8 * 1024 * 1024;
const QUANTUM: u64 = 10000;
pub(super) struct Wasm {
    engine: Engine,
    module: Module,
    memory: usize,
}
/// Bound structural work before compiling and reject executable start code/imports.
fn inspect_module(bytes: &[u8]) -> Result<(), DataError> {
    use wasmparser::{Parser, Payload};
    if !bytes.starts_with(b"\0asm\x01\0\0\0") {
        return Err(err("WASM UDF needs a binary WebAssembly 1 module"));
    }
    let mut total_locals = 0u64;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|_| err("invalid WASM section structure"))? {
            Payload::StartSection { .. } => {
                return Err(err(
                    "WASM UDF start sections are not supported; initialize through the ABI",
                ));
            }
            Payload::ImportSection(reader) if reader.count() > 0 => {
                return Err(err(
                    "WASM UDF imports are forbidden, including WASI, filesystem and network",
                ));
            }
            Payload::FunctionSection(reader) if reader.count() > 10000 => {
                return Err(err("WASM module exceeds 10000 functions"));
            }
            Payload::TypeSection(reader) if reader.count() > 4096 => {
                return Err(err("WASM module exceeds 4096 type groups"));
            }
            Payload::MemorySection(reader) if reader.count() > 1 => {
                return Err(err("WASM module supports one memory"));
            }
            Payload::TableSection(reader) if reader.count() > 1 => {
                return Err(err("WASM module supports one table"));
            }
            Payload::CodeSectionEntry(body) => {
                let mut count = 0u64;
                for local in body
                    .get_locals_reader()
                    .map_err(|_| err("invalid WASM local declarations"))?
                {
                    let (n, _) = local.map_err(|_| err("invalid WASM local declarations"))?;
                    count += u64::from(n);
                    if count > 10000 {
                        return Err(err("WASM function exceeds its 10000-local limit"));
                    }
                }
                total_locals += count;
                if total_locals > 100000 {
                    return Err(err("WASM module exceeds its 100000-local limit"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}
impl Wasm {
    pub(super) fn open(c: &UdfOptions) -> Result<Self, DataError> {
        let mut bytes = Vec::new();
        File::open(
            c.module
                .as_deref()
                .ok_or_else(|| err("WASM module is required"))?,
        )
        .map_err(|_| err("cannot open WASM module"))?
        .take(MODULE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| err("cannot read WASM module"))?;
        if bytes.len() > MODULE_BYTES {
            return Err(err("WASM module exceeds 8 MiB"));
        }
        let expected = crate::reference::digest_bytes(
            c.module_sha256
                .as_deref()
                .ok_or_else(|| err("WASM module-sha256 is required"))?,
        )
        .map_err(err)?;
        let actual: [u8; 32] = Sha256::digest(&bytes).into();
        if expected != actual {
            return Err(err("WASM module checksum differs from its pin"));
        }
        inspect_module(&bytes)?;
        let mut config = Config::default();
        config
            .consume_fuel(true)
            .compilation_mode(wasmi::CompilationMode::Eager)
            .wasm_multi_memory(false)
            .set_min_stack_height(1024)
            .set_max_stack_height(512 * 1024)
            .set_max_cached_stacks(1)
            .enforced_limits(EnforcedLimits::strict());
        let engine = Engine::new(&config);
        let module = Module::new(&engine, &bytes[..])
            .map_err(|_| err("WASM module validation or compilation failed"))?;
        if module.imports().next().is_some() {
            return Err(err(
                "WASM UDF imports are forbidden, including WASI, filesystem and network",
            ));
        }
        if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
            return Err(err("WASM UDF must export memory"));
        }
        use wasmi::ValType::{I32, I64};
        for (name, params, results) in [
            ("hoppin_udf_abi", &[][..], &[I32][..]),
            ("alloc", &[I32][..], &[I32][..]),
            ("run", &[I32, I32][..], &[I64][..]),
            ("dealloc", &[I32, I32][..], &[][..]),
        ] {
            match module.get_export(name) {
                Some(ExternType::Func(t)) if t.params() == params && t.results() == results => {}
                _ => {
                    return Err(err(format!(
                        "WASM UDF must export function {name} with its ABI signature"
                    )));
                }
            }
        }
        let memory = crate::spill::parse_memory(&c.memory).map_err(err)?;
        Ok(Self {
            engine,
            module,
            memory,
        })
    }
    pub(super) fn call(
        &self,
        c: &UdfOptions,
        request: &[u8],
        stop: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<u8>, DataError> {
        let mut budget = Budget {
            remaining: c.fuel,
            deadline: Instant::now() + Duration::from_millis(c.timeout_ms),
            stop,
            cancel,
        };
        budget.check()?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.memory)
            .trap_on_grow_failure(true)
            .table_elements(4096)
            .instances(1)
            .tables(1)
            .memories(1)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|s| s);
        store
            .set_fuel(0)
            .map_err(|_| err("WASM fuel configuration failed"))?;
        let instance = Linker::new(&self.engine)
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|_| err("WASM instantiation exceeded resource limits or failed"))?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| err("WASM memory is missing"))?;
        let abi = instance
            .get_typed_func::<(), i32>(&store, "hoppin_udf_abi")
            .map_err(|_| err("WASM ABI function signature differs"))?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "alloc")
            .map_err(|_| err("WASM alloc signature differs"))?;
        let run = instance
            .get_typed_func::<(i32, i32), i64>(&store, "run")
            .map_err(|_| err("WASM run signature differs"))?;
        let dealloc = instance
            .get_typed_func::<(i32, i32), ()>(&store, "dealloc")
            .map_err(|_| err("WASM dealloc signature differs"))?;
        if budget.invoke(&mut store, &abi, ())? != 1 {
            return Err(err("unsupported WASM UDF ABI version; expected 1"));
        }
        let length = i32::try_from(request.len()).map_err(|_| err("WASM request is too large"))?;
        let ptr = budget.invoke(&mut store, &alloc, length)?;
        let address = ptr as u32 as usize;
        memory
            .write(&mut store, address, request)
            .map_err(|_| err("WASM input allocation is outside memory"))?;
        let packed = budget.invoke(&mut store, &run, (ptr, length))? as u64;
        let out_ptr = (packed >> 32) as u32 as usize;
        let out_len = packed as u32 as usize;
        if out_len > c.max_bytes {
            return Err(err("WASM response exceeds max-bytes"));
        }
        let mut response = vec![0u8; out_len];
        memory
            .read(&store, out_ptr, &mut response)
            .map_err(|_| err("WASM result is outside memory"))?;
        let input_end = address
            .checked_add(request.len())
            .ok_or_else(|| err("WASM input range overflow"))?;
        let output_end = out_ptr
            .checked_add(out_len)
            .ok_or_else(|| err("WASM result range overflow"))?;
        // In-place responses are allowed. The fresh instance owns all VM allocations.
        if !(out_ptr >= address && output_end <= input_end) {
            if out_ptr < input_end && address < output_end {
                return Err(err("WASM response partially overlaps its input allocation"));
            }
            budget.invoke(&mut store, &dealloc, (out_ptr as i32, out_len as i32))?;
        }
        budget.invoke(&mut store, &dealloc, (ptr, length))?;
        budget.check()?;
        Ok(response)
    }
}
struct Budget<'a> {
    remaining: u64,
    deadline: Instant,
    stop: Option<&'a AtomicBool>,
    cancel: Option<&'a AtomicBool>,
}
impl Budget<'_> {
    fn check(&self) -> Result<(), DataError> {
        if self.stop.is_some_and(|s| s.load(Ordering::Relaxed))
            || self.cancel.is_some_and(|s| s.load(Ordering::Relaxed))
        {
            return Err(err("WASM UDF cancelled; output withheld"));
        }
        if Instant::now() >= self.deadline {
            return Err(err("WASM UDF timed out; output withheld"));
        }
        Ok(())
    }
    fn invoke<P: WasmParams, R: WasmResults>(
        &mut self,
        store: &mut Store<StoreLimits>,
        function: &TypedFunc<P, R>,
        params: P,
    ) -> Result<R, DataError> {
        self.check()?;
        if self.remaining == 0 {
            return Err(err("WASM UDF exhausted fuel; output withheld"));
        }
        let mut allowance = self.remaining.min(QUANTUM);
        store
            .set_fuel(allowance)
            .map_err(|_| err("WASM fuel configuration failed"))?;
        let mut call = function
            .call_resumable(&mut *store, params)
            .map_err(|_| err("WASM UDF trapped; output withheld"))?;
        loop {
            let unused = store
                .get_fuel()
                .map_err(|_| err("WASM fuel accounting failed"))?;
            self.remaining = self
                .remaining
                .saturating_sub(allowance.saturating_sub(unused));
            self.check()?;
            match call {
                TypedResumableCall::Finished(result) => return Ok(result),
                TypedResumableCall::HostTrap(_) => {
                    return Err(err("WASM host calls are forbidden"));
                }
                TypedResumableCall::OutOfFuel(invocation) => {
                    let required = invocation.required_fuel();
                    if self.remaining == 0 || required > self.remaining {
                        return Err(err("WASM UDF exhausted fuel; output withheld"));
                    }
                    allowance = self.remaining.min(QUANTUM.max(required));
                    store
                        .set_fuel(allowance)
                        .map_err(|_| err("WASM fuel configuration failed"))?;
                    call = invocation
                        .resume(&mut *store)
                        .map_err(|_| err("WASM UDF trapped; output withheld"))?;
                }
            }
        }
    }
}
