#![allow(clippy::expect_used, clippy::panic)]
#![cfg(not(feature = "node"))]
//! A build without the `node` feature: the web's globals and a plain `process`, and no
//! module of Node's by any name.

use ferrijs::{Permissions, RunOptions, Runtime};
use serde_json::json;

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder()
    .permissions(Permissions::all())
    .build()
    .await
    .expect("a realm");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.unwrap_or_else(|error| panic!("{error}"))
}

#[tokio::test]
async fn no_module_is_served_whatever_is_granted() {
  let refused = eval(
    "const found = [];
     for (const name of ['fs', 'node:fs', 'node:stream', 'node:child_process', 'os', 'util', 'node:module']) {
       try { require(name); found.push(name); } catch {}
       if (process.getBuiltinModule(name)) found.push(name);
     }
     return found;",
  )
  .await;
  assert_eq!(refused, json!([]));
}

#[tokio::test]
async fn process_is_there_for_what_reads_it() {
  let read = eval(
    "const heard = [];
     process.on('told', (what) => heard.push(what));
     process.emit('told', 1);
     await new Promise((done) => process.nextTick(done));
     process.stdout.write('shown');
     return [typeof process.env, process.env.NODE_ENV ?? null, typeof process.cwd(), heard, 'stdin' in process];",
  )
  .await;
  assert_eq!(read, json!(["object", null, "string", [1], false]));
}

#[tokio::test]
async fn what_names_a_module_inside_says_that_it_is_not_there() {
  let said = eval("try { process.loadEnvFile('.env') } catch (error) { return error.code }").await;
  assert_eq!(said, json!("ERR_FEATURE_UNAVAILABLE_ON_PLATFORM"));
}

#[tokio::test]
async fn the_streams_of_the_web_need_no_module() {
  let text = eval(
    "const packed = new Blob(['hello']).stream().pipeThrough(new CompressionStream('gzip'));
     const chunks = [];
     for await (const chunk of packed.pipeThrough(new DecompressionStream('gzip'))) chunks.push(...chunk);
     return [new TextDecoder().decode(new Uint8Array(chunks)), structuredClone(new Map([[1, 2]])).get(1)];",
  )
  .await;
  assert_eq!(text, json!(["hello", 2]));
}
