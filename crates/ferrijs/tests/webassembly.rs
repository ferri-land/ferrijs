#![allow(clippy::expect_used, clippy::panic)]
#![cfg(feature = "webassembly")]
//! `WebAssembly` in a realm: it is there, and under the limits that scripts are.

use std::time::Duration;

use ferrijs::{Limits, RunOptions, Runtime, ScriptErrorKind};
use serde_json::json;

/// `(import "m" "f" (func (param i32) (result i32)))`, an exported memory of one page,
/// `add` that calls the import, and `spin` that never ends.
const MODULE: &str = "const bytes = new Uint8Array([
  0,97,115,109, 1,0,0,0,
  1,9,2, 96,1,127,1,127, 96,0,0,
  2,7,1, 1,109, 1,102, 0,0,
  3,3,2, 0,1,
  5,3,1, 0,1,
  7,20,3, 3,97,100,100,0,1, 4,115,112,105,110,0,2, 3,109,101,109,2,0,
  10,16,2, 6,0,32,0,16,0,11, 7,0,3,64,12,0,11,11]);
const imports = { m: { f: (n) => n + 1 } };";

async fn run(rt: &Runtime, source: &str, options: RunOptions) -> ferrijs::Run<serde_json::Value> {
  rt.eval_script(&format!("{MODULE} {source}"), &[], options).await
}

#[tokio::test]
async fn a_module_calls_and_is_called() {
  let rt = Runtime::builder().build().await.expect("a realm");
  let out = run(
    &rt,
    "const { instance } = await WebAssembly.instantiate(bytes, imports);
     new Uint8Array(instance.exports.mem.buffer)[7] = 9;
     return [instance.exports.add(41), instance.exports.mem.buffer.byteLength, WebAssembly.validate(new Uint8Array(4)),
       await WebAssembly.compile(new Uint8Array(4)).catch((error) => error instanceof WebAssembly.CompileError)]",
    RunOptions::default(),
  )
  .await;
  assert_eq!(out.result.expect("a run"), json!([42, 65536, false, true]));
}

#[tokio::test]
async fn a_loop_ends_with_the_deadline() {
  let rt = Runtime::builder().build().await.expect("a realm");
  let options = RunOptions {
    timeout: Some(Duration::from_millis(100)),
    ..RunOptions::default()
  };
  let out = run(
    &rt,
    "new WebAssembly.Instance(new WebAssembly.Module(bytes), imports).exports.spin()",
    options,
  )
  .await;
  assert_eq!(out.result.expect_err("no end").kind, ScriptErrorKind::Timeout);
}

#[tokio::test]
async fn memory_counts_against_the_realm() {
  let rt = Runtime::builder()
    .limits(Limits {
      memory: 32 * 1024 * 1024,
      ..Limits::default()
    })
    .build()
    .await
    .expect("a realm");
  let out = run(
    &rt,
    "const held = []; try { for (;;) held.push(new WebAssembly.Memory({ initial: 16 })) } catch { return held.length }",
    RunOptions::default(),
  )
  .await;
  match out.result {
    Ok(count) => assert!(count.as_u64().is_some_and(|count| count < 32), "{count}"),
    Err(error) => assert_eq!(error.kind, ScriptErrorKind::MemoryLimit, "{error}"),
  }
}

#[tokio::test]
async fn a_realm_may_go_without() {
  for builder in [Runtime::builder().without_webassembly(), Runtime::builder().strict()] {
    let rt = builder.build().await.expect("a realm");
    let out = rt
      .eval_script("return typeof WebAssembly", &[], RunOptions::default())
      .await;
    assert_eq!(out.result.expect("a run"), json!("undefined"));
  }
}
