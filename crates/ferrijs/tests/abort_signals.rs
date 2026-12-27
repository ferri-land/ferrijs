#![allow(clippy::expect_used)]
//! Signals that abort together, and the shape of the classes a script sees, as Node has them.

use ferrijs::{RunOptions, Runtime};

async fn eval(rt: &Runtime, source: &str) -> serde_json::Value {
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("answers")
}

#[tokio::test]
async fn followers_have_aborted_before_any_listener_is_told() {
  let rt = Runtime::builder().build().await.expect("runtime");
  let seen = eval(
    &rt,
    r"
      const log = [];
      const source = new AbortController();
      const follower = AbortSignal.any(new Set([source.signal, new AbortController().signal]));
      const further = AbortSignal.any([follower]);
      further.addEventListener('abort', () => log.push('further'));
      follower.onabort = () => log.push('follower');
      source.signal.addEventListener('abort', () => log.push('source', follower.aborted, further.aborted));
      source.abort('why');
      source.abort('again');
      return [...log, follower.reason, further.reason, AbortSignal.any([follower]).reason];
    ",
  )
  .await;
  assert_eq!(
    seen,
    serde_json::json!(["source", true, true, "follower", "further", "why", "why", "why"])
  );
}

#[tokio::test]
async fn a_signal_keeps_a_follower_only_for_who_listens() {
  let rt = Runtime::builder().build().await.expect("runtime");
  let seen = eval(
    &rt,
    r"
      const long = new AbortController();
      const kept = [];
      let told = 0;
      for (let i = 0; i < 200; i++) {
        const follower = AbortSignal.any([long.signal]);
        kept.push(new WeakRef(follower));
        if (i % 2) follower.addEventListener('abort', () => told++);
      }
      await new Promise((resolve) => setTimeout(resolve));
      const left = kept.filter((ref) => ref.deref()).length;
      long.abort();
      return [left, told];
    ",
  )
  .await;
  assert_eq!(seen, serde_json::json!([100, 100]));
}

#[tokio::test]
async fn classes_have_the_shape_that_web_idl_gives_them() {
  let rt = Runtime::builder().build().await.expect("runtime");
  let seen = eval(
    &rt,
    r"
      const thrown = (ask) => { try { return ask(); } catch (error) { return `${error.name}: ${error.message}`; } };
      const shape = (of, name) => {
        const { enumerable, configurable, writable } = Object.getOwnPropertyDescriptor(of, name);
        return [enumerable, configurable, writable ?? null].join();
      };
      return [
        thrown(() => new AbortSignal()),
        thrown(() => URL('http://example.com')),
        shape(URL.prototype, 'href'), shape(Blob.prototype, 'text'), shape(FormData.prototype, Symbol.iterator),
        [URL.length, File.length, Event.length, CompressionStream.length].join(),
        Object.getPrototypeOf(AbortSignal) === EventTarget,
        thrown(() => AbortSignal.timeout(-1)),
        thrown(() => AbortSignal.any([1])),
      ];
    ",
  )
  .await;
  assert_eq!(
    seen,
    serde_json::json!([
      "TypeError: Illegal constructor",
      "TypeError: Class constructor URL cannot be invoked without 'new'",
      "true,true,",
      "true,true,true",
      "false,true,true",
      "1,2,1,1",
      true,
      "RangeError: The value of \"delay\" is out of range. It must be >= 0 && <= 4294967295. Received -1",
      "TypeError: signals[0] is not of type AbortSignal."
    ])
  );
}
