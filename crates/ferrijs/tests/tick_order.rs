#![allow(clippy::expect_used)]
//! The order that ticks, microtasks and timers run in, as Node has it for a script.

use ferrijs::{RunOptions, Runtime};

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder().build().await.expect("runtime");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("runs")
}

#[tokio::test]
async fn all_ticks_run_before_a_microtask_and_all_microtasks_before_the_next_tick() {
  let out = eval(
    r"
    const out = [];
    const log = (x) => out.push(x);
    await new Promise((done) => setTimeout(() => {
      Promise.resolve().then(() => {
        log('p1');
        process.nextTick(log, 't-in-p1');
        Promise.resolve().then(() => log('p-in-p1'));
      }).then(() => log('p2'));
      process.nextTick(() => {
        log('t1');
        Promise.resolve().then(() => log('p-in-t1'));
        process.nextTick(log, 't-in-t1');
      });
      queueMicrotask(() => log('m1'));
      process.nextTick(log, 't2');
      (async () => { log('sync'); await 0; log('await'); })();
      setTimeout(() => {
        process.nextTick(log, 'timer-tick');
        Promise.resolve().then(() => log('timer-promise'));
      }, 1);
      setTimeout(done, 30);
    }, 0));
    return out.join(' ');
    ",
  )
  .await;
  assert_eq!(
    out,
    "sync t1 t2 t-in-t1 p1 m1 await p-in-t1 p-in-p1 p2 t-in-p1 timer-tick timer-promise"
  );
}

#[tokio::test]
async fn a_context_follows_a_tick() {
  let out = eval(
    r"
    const { AsyncLocalStorage } = require('node:async_hooks');
    const storage = new AsyncLocalStorage();
    const seen = [];
    await new Promise((done) => {
      storage.run('a', () => process.nextTick(() => { seen.push(storage.getStore()); queueMicrotask(() => seen.push(storage.getStore())); }));
      storage.run('b', () => Promise.resolve().then(() => { seen.push(storage.getStore()); process.nextTick(() => { seen.push(storage.getStore()); done(); }); }));
      process.nextTick(() => seen.push(storage.getStore() ?? null));
    });
    return seen;
    ",
  )
  .await;
  assert_eq!(out, serde_json::json!(["a", null, "b", "a", "b"]));
}
