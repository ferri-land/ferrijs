#![allow(clippy::expect_used)]
//! Classes written in Rust, made and called every way that the language has.

use ferrijs::{RunOptions, Runtime};

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder().build().await.expect("runtime");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("runs")
}

/// What Node answers. `Readable` makes another of its own where the object is none of its
/// line, and `EventEmitter` fills in whatever it gets.
#[tokio::test]
async fn new_target_decides_the_prototype() {
  let out = eval(
    r"
    const { EventEmitter } = require('node:events');
    const { Readable } = require('node:stream');
    return [EventEmitter, Readable].map((Base) => {
      function Other() {}
      const of = (target) => Object.getPrototypeOf(Reflect.construct(Base, [], target));
      class Sub extends Base {}
      const line = [of(Sub) === Sub.prototype, of(Base) === Base.prototype];
      const own = of(Other) === Other.prototype;
      Other.prototype = undefined;
      return [...line, own, of(Other) === Base.prototype];
    });
    ",
  )
  .await;
  assert_eq!(
    out,
    serde_json::json!([[true, true, true, false], [true, true, false, true]])
  );
}

#[tokio::test]
async fn a_class_is_not_taken_for_new_when_it_is_a_method() {
  let out = eval(
    r"
    const { AssertionError } = require('node:assert');
    const thrown = (body) => { try { body(); return 'ran'; } catch (error) { return error.name; } };
    function Holder() {}
    Holder.make = AssertionError;
    Holder.prototype = AssertionError.prototype;
    return [thrown(() => AssertionError({})), thrown(() => Holder.make({})), new AssertionError({ message: 'm' }).message];
    ",
  )
  .await;
  assert_eq!(out, serde_json::json!(["TypeError", "TypeError", "m"]));
}
