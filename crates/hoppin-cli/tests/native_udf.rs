//! Real cdylib/CLI acceptance: lifecycle, allocator ownership and atomic failure.
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
fn q(s: impl AsRef<str>) -> String {
    toml::Value::String(s.as_ref().into()).to_string()
}
// Each case compiles and launches a real shared library. Serialize these
// resource-intensive OS checks instead of timing eight cold host starts at once.
static NATIVE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Case {
    _guard: std::sync::MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    module: PathBuf,
    marker: PathBuf,
}
impl Case {
    fn new(replace: &[(&str, &str)]) -> Self {
        let guard = NATIVE_TEST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Exclude the parent CLI's first executable/code-signature startup from
        // the plugin deadline assertion. The deadline begins inside Native::call.
        static CLI_READY: std::sync::Once = std::sync::Once::new();
        CLI_READY.call_once(|| {
            assert!(
                Command::new(env!("CARGO_BIN_EXE_hoppin"))
                    .arg("--version")
                    .status()
                    .unwrap()
                    .success()
            );
        });
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let marker = dir.path().join("callbacks.txt");
        let mut source =
            std::fs::read_to_string(root.join("fixtures/reliability/native-echo.rs")).unwrap();
        source = source.replace(
            "#[path=\"../../crates/hoppin-cli/src/native_udf/abi.rs\"]",
            &format!(
                "#[path={:?}]",
                root.join("crates/hoppin-cli/src/native_udf/abi.rs")
            ),
        );
        source=source.replace("fn note(_: &str) {}",&format!("fn note(s:&str) {{ use std::io::Write; let mut f=std::fs::OpenOptions::new().create(true).append(true).open({:?}).unwrap();writeln!(f,\"{{s}}\").unwrap(); }}",marker));
        for (a, b) in replace {
            assert!(source.contains(a), "missing fixture replacement {a}");
            source = source.replace(a, b);
        }
        let src = dir.path().join("plugin.rs");
        std::fs::write(&src, source).unwrap();
        let module = dir
            .path()
            .join(format!("plugin.{}", std::env::consts::DLL_EXTENSION));
        let output = Command::new("rustc")
            .args(["--edition=2024", "--crate-type=cdylib", "-C", "panic=abort"])
            .arg(src)
            .arg("-o")
            .arg(&module)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self {
            _guard: guard,
            dir,
            module,
            marker,
        }
    }
    fn def(&self, extra: &str) -> String {
        let sha = Sha256::digest(std::fs::read(&self.module).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        format!(
            "[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['id']\nrows=[['001'],['002'],['日本語']]\n[[steps]]\nname='native'\ntype='external-udf'\ntransport='native'\nmodule={}\nmodule-sha256='{sha}'\nprogram={}\nplugin-id='hoppin.echo'\nplugin-version='1.0.0'\ncolumns=['id']\noutputs={{copied='string'}}\nbatch-size=2\ntimeout-ms=1000\n{extra}\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'",
            q(self.module.to_str().unwrap()),
            q(env!("CARGO_BIN_EXE_hoppin"))
        )
    }
    fn run(&self, text: &str) -> std::process::Output {
        let file = self.dir.path().join("case.toml");
        std::fs::write(&file, text).unwrap();
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .current_dir(self.dir.path())
            .args(["run", "--json"])
            .arg(file)
            .output()
            .unwrap()
    }
    fn notes(&self) -> String {
        std::fs::read_to_string(&self.marker).unwrap_or_default()
    }
    fn failure(&self, def: &str) -> std::process::Output {
        std::fs::write(self.dir.path().join("out.csv"), "existing\n").unwrap();
        let result = self.run(def);
        assert!(
            !result.status.success(),
            "unexpected success {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(self.dir.path().join("out.csv")).unwrap(),
            "existing\n"
        );
        result
    }
}
#[test]
fn initializes_once_releases_each_batch_and_shuts_down_before_publish() {
    let c = Case::new(&[]);
    let result = c.run(&c.def("plugin-config='{}'"));
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        c.notes(),
        "init\nprocess\nrelease\nprocess\nrelease\nshutdown\n"
    );
    assert_eq!(
        std::fs::read_to_string(c.dir.path().join("out.csv")).unwrap(),
        "id,copied\n001,001\n002,002\n日本語,日本語\n"
    );
}
#[test]
fn identity_abi_digest_and_missing_symbols_fail_before_init() {
    for replacement in [
        vec![("abi:1", "abi:2")],
        vec![("size:std::mem::size_of::<ApiV1>()", "size:0")],
        vec![("&API", "std::ptr::null()")],
        vec![("hoppin.echo", "wrong.echo")],
        vec![("hoppin_udf_plugin_v1", "different_symbol")],
        vec![("init:Some(init)", "init:None")],
    ] {
        let c = Case::new(&replacement);
        c.failure(&c.def(""));
        assert_eq!(c.notes(), "");
    }
    let c = Case::new(&[]);
    let mut def = c.def("");
    let hash = Sha256::digest(std::fs::read(&c.module).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    def = def.replace(&hash, &"0".repeat(64));
    c.failure(&def);
    assert_eq!(c.notes(), "");
}
#[test]
fn malformed_json_and_status_release_owned_result_then_shutdown() {
    for replacement in [
        vec![(
            "let bytes=unsafe { std::slice::from_raw_parts(input,len) }.to_vec();",
            "let bytes=b\"invalid\".to_vec();",
        )],
        vec![("Response{status:0,data}", "Response{status:7,data}")],
    ] {
        let c = Case::new(&replacement);
        c.failure(&c.def(""));
        assert_eq!(c.notes(), "init\nprocess\nrelease\nshutdown\n");
    }
}
#[test]
fn shutdown_failure_discards_all_previously_processed_rows() {
    let c = Case::new(&[(
        "unsafe {drop(Box::from_raw(context.cast::<u64>()));}0",
        "unsafe {drop(Box::from_raw(context.cast::<u64>()));}9",
    )]);
    c.failure(&c.def(""));
    assert!(c.notes().ends_with("shutdown\n"));
}
#[test]
fn hung_calls_crashes_and_shutdowns_preserve_output_and_stop_worker() {
    for replacement in [
        vec![(
            "note(\"process\");",
            "note(\"process\");loop { std::thread::sleep(std::time::Duration::from_millis(1)); }",
        )],
        vec![(
            "note(\"process\");",
            "note(\"process\");std::process::abort();",
        )],
        vec![(
            "note(\"shutdown\");",
            "note(\"shutdown\");loop { std::thread::sleep(std::time::Duration::from_millis(1)); }",
        )],
    ] {
        let c = Case::new(&replacement);
        let start = Instant::now();
        let result = c.failure(&c.def(""));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "duration {:?}, notes {:?}, stderr {}, stdout {}",
            start.elapsed(),
            c.notes(),
            String::from_utf8_lossy(&result.stderr),
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(c.notes().starts_with("init\nprocess\n"));
    }
}
#[test]
fn native_is_blocked_by_atomic_quality_and_preview_policies() {
    let c = Case::new(&[]);
    c.failure(&format!("fail-on-rejected=true\n{}", c.def("")));
    assert_eq!(c.notes(), "");
    let d = hoppin_engine::definition::parse(&c.def("")).unwrap();
    let opts = hoppin_engine::runner::RunOptions {
        base_dir: c.dir.path().into(),
        ..Default::default()
    };
    let scratch = tempfile::tempdir().unwrap();
    let preview = hoppin_engine::runner::LocalPreview {
        roots: &[],
        scratch: scratch.path(),
    };
    assert!(preview.plan(&d, &opts).is_err());
    assert_eq!(c.notes(), "");
}

#[test]
fn an_active_guest_can_be_cancelled_and_does_not_publish() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let c = Case::new(&[(
        "note(\"process\");",
        "note(\"process\");loop { std::thread::sleep(std::time::Duration::from_millis(1)); }",
    )]);
    let def = hoppin_engine::definition::parse(&c.def("")).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    let marker = c.marker.clone();
    let watcher = std::thread::spawn(move || {
        let limit = Instant::now() + Duration::from_secs(4);
        while Instant::now() < limit {
            if std::fs::read_to_string(&marker)
                .unwrap_or_default()
                .contains("process")
            {
                signal.store(true, Ordering::Relaxed);
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    let opts = hoppin_engine::runner::RunOptions {
        base_dir: c.dir.path().into(),
        cancel: Some(cancel.clone()),
        ..Default::default()
    };
    let start = Instant::now();
    assert!(hoppin_engine::runner::run(&def, &opts).is_err());
    watcher.join().unwrap();
    assert!(cancel.load(Ordering::Relaxed));
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(!c.dir.path().join("out.csv").exists());
}
#[test]
fn typed_native_batches_keep_large_exact_values_nulls_and_positions() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    use hoppin_engine::transform::Outcome;
    let c = Case::new(&[]);
    let text = c.def("").replace(
        "columns=['id']\noutputs={copied='string'}",
        "columns=['amount','id','flag']\noutputs={a='decimal(38,2)',b='integer',c='boolean'}",
    );
    let d = hoppin_engine::definition::parse(&text).unwrap();
    let hoppin_engine::definition::StepKind::Reliability(config) = &d.steps[1].kind else {
        panic!()
    };
    let mut transform = hoppin_engine::reliability::build(config).unwrap();
    transform
        .output_schema(&Schema::new(vec![
            Field::new(
                "amount",
                DataType::Decimal {
                    precision: 38,
                    scale: 2,
                },
            ),
            Field::new("id", DataType::Integer),
            Field::new("flag", DataType::Boolean),
        ]))
        .unwrap();
    // The checked private artifact, not a later pathname replacement, is loaded.
    std::fs::write(&c.module, b"changed after schema planning").unwrap();
    let values = vec![
        Value::Decimal("9007199254740993.10".into()),
        Value::Int(i64::MAX),
        Value::Bool(true),
    ];
    transform
        .apply(Row {
            row: 91,
            values: values.clone(),
        })
        .unwrap();
    let Outcome::Many(rows) = transform
        .apply(Row {
            row: 32,
            values: vec![Value::Null; 3],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(rows[0].row, 91);
    assert_eq!(&rows[0].values[3..], values);
    assert_eq!(rows[1].values, vec![Value::Null; 6]);
    assert_eq!(rows[1].row, 32);
    assert_eq!(transform.finish().unwrap().count(), 0);
    assert!(c.notes().ends_with("shutdown\n"));
}

#[test]
fn null_and_oversized_response_descriptors_are_released_without_reading() {
    for descriptor in [
        "Buffer{ptr:std::ptr::null(),len:1}",
        "Buffer{ptr:data.ptr,len:usize::MAX}",
    ] {
        let expression = format!("Response{{status:0,data:{descriptor}}}");
        let c = Case::new(&[
            ("Response{status:0,data}", &expression),
            ("unsafe {drop(Box::from_raw(slice));}", "let _=slice;"),
        ]);
        c.failure(&c.def(""));
        assert_eq!(c.notes(), "init\nprocess\nrelease\nshutdown\n");
    }
}

#[cfg(unix)]
#[test]
fn c_header_works_with_a_separate_c_allocator() {
    let c = Case::new(&[]);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let code = format!(
        r#"#include "{}"
#include <stdlib.h>
#include <string.h>
static HoppinUdfBuffer metadata(void) {{static const char m[]="{{\"id\":\"hoppin.echo\",\"version\":\"1.0.0\"}}";return (HoppinUdfBuffer){{(const uint8_t*)m,sizeof(m)-1}};}}
static void *init(const uint8_t *p,size_t n) {{(void)p;(void)n;return calloc(1,1);}}
static HoppinUdfResponse process(void *c,const uint8_t *p,size_t n) {{(void)c;uint8_t *out=malloc(n);if(!out)return (HoppinUdfResponse){{1,{{NULL,0}}}};memcpy(out,p,n);return (HoppinUdfResponse){{0,{{out,n}}}};}}
static void release(void *c,HoppinUdfBuffer b) {{(void)c;free((void*)b.ptr);}}
static int32_t shutdown(void *c) {{free(c);return 0;}}
const HoppinUdfApiV1 *hoppin_udf_plugin_v1(void) {{static const HoppinUdfApiV1 a={{{{sizeof(HoppinUdfApiV1),1}},metadata,init,process,release,shutdown}};return &a;}}
"#,
        root.join("docs/native-udf-v1.h").display()
    );
    let file = c.dir.path().join("plugin.c");
    std::fs::write(&file, code).unwrap();
    let mut cc = Command::new("cc");
    cc.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
    if cfg!(target_os = "macos") {
        cc.arg("-dynamiclib");
    } else {
        cc.args(["-shared", "-fPIC"]);
    }
    let built = cc.arg(file).arg("-o").arg(&c.module).output().unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let result = c.run(&c.def(""));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(
        std::fs::read_to_string(c.dir.path().join("out.csv"))
            .unwrap()
            .contains("001,001")
    );
}
