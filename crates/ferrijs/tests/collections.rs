#![allow(clippy::expect_used)]
//! A `Map` and a `Set` as the runtime reads and makes them, whatever a script did to theirs.

use ferrijs::{RunOptions, Runtime};

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder().build().await.expect("runtime");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("runs")
}

/// What Node answers, but for `inspect`, which there goes by the methods and throws.
#[tokio::test]
async fn replaced_methods_change_no_copy() {
  let out = eval(
    r"
    const { serialize, deserialize } = require('node:v8');
    const { inspect } = require('node:util');
    class Own extends Map { get size() { return 9; } *[Symbol.iterator]() {} }
    const [map, set, own] = [new Map([[1, 'a'], [{ k: 1 }, new Set([2])]]), new Set([1, { k: 1 }]), new Own([[1, 2]])];
    const called = () => { throw new Error('called'); };
    for (const { prototype } of [Map, Set]) {
      for (const name of ['entries', 'values', 'keys', 'forEach', 'set', 'add', 'get', Symbol.iterator]) {
        if (name in prototype) prototype[name] = called;
      }
    }
    Array.from = called;
    globalThis.Map = globalThis.Set = called;
    const cloned = [map, set, own].map((from) => structuredClone(from));
    const read = [map, set].map((from) => deserialize(serialize(from)));
    return [...cloned, ...read].map((copy) => inspect(copy)).concat(cloned[2] instanceof Own);
    ",
  )
  .await;
  let (map, set) = (
    "Map(2) { 1 => 'a', { k: 1 } => Set(1) { 2 } }",
    "Set(2) { 1, { k: 1 } }",
  );
  assert_eq!(out, serde_json::json!([map, set, "Map(1) { 1 => 2 }", map, set, false]));
}

#[tokio::test]
async fn deleted_entries_are_not_copied() {
  let out = eval(
    r"
    const map = new Map([[1, 1], [2, 2], [3, 3]]);
    const walk = map.keys();
    walk.next();
    map.delete(1);
    const copy = structuredClone(map);
    map.clear();
    return [[...copy], structuredClone(map).size, walk.next().done];
    ",
  )
  .await;
  assert_eq!(out, serde_json::json!([[[2, 2], [3, 3]], 0, true]));
}

/// What Node answers.
#[tokio::test]
async fn collections_are_equal_by_what_they_hold() {
  let out = eval(
    r"
    const assert = require('node:assert');
    const equal = (how, a, b) => { try { assert[how](a, b); return true; } catch { return false; } };
    const pairs = [
      [new Map([[1, { a: 1 }]]), new Map([[1, { a: 1 }]])],
      [new Map([[{ k: 1 }, 1], [{ k: 2 }, 2]]), new Map([[{ k: 2 }, 2], [{ k: 1 }, 1]])],
      [new Map([[1, undefined]]), new Map([[2, undefined]])],
      [new Map([[1, 1]]), new Map([['1', 1]])],
      [new Map([[0, 1]]), new Map([[-0, 1]])],
      [new Set([{ a: 1 }, 2]), new Set([2, { a: 1 }])],
      [new Set([1]), new Set(['1'])],
      [new Set([NaN]), new Set([NaN])],
      [new Set([1, 2]), new Set([1])],
    ];
    return pairs.map(([a, b]) => [equal('deepStrictEqual', a, b), equal('deepEqual', a, b)]);
    ",
  )
  .await;
  let (yes, no, loosely) = ([true, true], [false, false], [false, true]);
  assert_eq!(
    out,
    serde_json::json!([yes, yes, no, loosely, yes, yes, loosely, yes, no])
  );
}
