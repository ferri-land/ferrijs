#![allow(clippy::expect_used)]
//! What the runtime does of its own goes by the language as it was, whatever a script put in
//! its place. None of it may take the process down.

use ferrijs::{Permissions, RunOptions, Runtime};
use serde_json::json;

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder()
    .permissions(Permissions::all())
    .build()
    .await
    .expect("runtime");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("runs")
}

/// Asking for the value again and again overflowed the stack, which ends the process.
#[tokio::test]
async fn a_boxed_value_that_answers_with_itself_is_shown() {
  let out = eval(
    r"
    const { inspect, isDeepStrictEqual } = require('node:util');
    const boxed = [new Number(1), new String('s'), new Boolean(true), Object(2n), Object(Symbol('y'))];
    for (const { constructor } of boxed) constructor.prototype.valueOf = function () { return this };
    Date.prototype.valueOf = () => 7;
    const copy = structuredClone([...boxed.slice(0, 4), new Date(5)]);
    return [...boxed.map((one) => inspect(one)), ...copy.map((one) => inspect(one)),
      isDeepStrictEqual(new Number(1), new Number(2)), isDeepStrictEqual(new Date(1), new Date(2))];
    ",
  )
  .await;
  let shown = ["[Number: 1]", "[String: 's']", "[Boolean: true]", "[BigInt: 2n]"];
  let mut expected: Vec<serde_json::Value> = shown.iter().map(|text| json!(text)).collect();
  expected.push(json!("[Symbol: Symbol(y)]"));
  expected.extend(shown.iter().map(|text| json!(text)));
  expected.extend([json!("1970-01-01T00:00:00.005Z"), json!(false), json!(false)]);
  assert_eq!(out, json!(expected));
}

/// What Node does.
#[tokio::test]
async fn replaced_constructors_change_nothing() {
  let out = eval(
    r"
    const { inspect, isDeepStrictEqual } = require('node:util');
    const { serialize, deserialize } = require('node:v8');
    const [fs, path, { EventEmitter }] = [require('node:fs'), require('node:path'), require('node:events')];
    const values = [new Map([[1, 2]]), new Set([1]), new Date(5), /a\/b/gi, new TypeError('m'), -(12n ** 40n),
      new Number(1), new Float32Array([1.5]), new DataView(new ArrayBuffer(4))];
    const say = (body) => { try { return String(body()) } catch (error) { return `${error.name} ${error.code}` } };
    const all = () => [
      say(() => inspect(structuredClone(values).slice(0, 8)).length), say(() => inspect(deserialize(serialize(values)).slice(0, 8)).length),
      say(() => path.join(1)), say(() => Buffer.from('a').readUInt8(99)), say(() => fs.readFileSync('/q/x')),
      say(() => fs.statSync('/').isDirectory()), say(() => typeof fs.statSync('/', { bigint: true }).size),
      say(() => new EventEmitter().emit('error', 'text')), say(() => isDeepStrictEqual(values, values)),
      say(() => new URLPattern({ pathname: '/a/:id' }).exec({ pathname: '/a/7' }).pathname.groups.id),
    ];
    const before = all();
    const stay = { Object, JSON, String };
    const changed = [];
    for (const name of ['Error', 'TypeError', 'RangeError', 'Object', 'Symbol', 'RegExp', 'Date', 'Number', 'String',
      'Boolean', 'BigInt', 'DataView', 'Float32Array', 'Uint8Array', 'ArrayBuffer', 'Map', 'Set', 'Array', 'Promise', 'Reflect']) {
      const was = globalThis[name];
      globalThis[name] = function broken() { throw 'broken' };
      let now;
      try { now = all() } finally { globalThis[name] = was }
      now.forEach((one, at) => { if (one !== before[at] && !(name === 'String')) changed.push([name, at, one]) });
    }
    return [before[2], before[3], before[4], before[9], changed];
    ",
  )
  .await;
  assert_eq!(
    out,
    json!([
      "TypeError ERR_INVALID_ARG_TYPE",
      "RangeError ERR_OUT_OF_RANGE",
      "Error ENOENT",
      "7",
      []
    ])
  );
}

/// The modules lean on what the runtime made, not on what a test put in its place.
#[tokio::test]
async fn replaced_globals_of_the_platform_change_nothing() {
  let out = eval(
    r"
    const [util, url, stream, timers] = ['util', 'url', 'stream', 'timers/promises'].map((name) => require(name));
    const { blob } = require('node:stream/consumers');
    const { execFile } = require('node:child_process');
    const echo = process.platform === 'win32' ? ['cmd', ['/c', 'echo said']] : ['/bin/echo', ['said']];
    const { port1, port2 } = new MessageChannel();
    const [later, error] = [setTimeout, Error];
    const names = ['Buffer', 'process', 'setTimeout', 'clearTimeout', 'setImmediate', 'AbortController', 'AbortSignal',
      'DOMException', 'Blob', 'Headers', 'URL', 'Event', 'MessageEvent', 'CryptoKey', 'performance', 'decodeURIComponent'];
    for (const name of names) {
      const broken = function () { throw new error('broken') };
      broken.prototype = null;
      Object.defineProperty(globalThis, name, { value: broken, writable: true, configurable: true });
    }
    const piped = new Promise((resolve) => stream.pipeline(stream.Readable.from(['x']), async (from) => {
      let all = '';
      for await (const part of from) all += part;
      return all;
    }, (thrown, all) => resolve(thrown?.message ?? all)));
    const heard = new Promise((resolve) => { port1.onmessage = ({ data }) => { port1.close(); resolve(data) } });
    port2.postMessage('posted');
    return [
      util.styleText('red', 'x').includes('x'), util.types.isCryptoKey({}), url.parse('http://u%20:p@h/').auth,
      (await blob(stream.Readable.from(['ab']))).size, await piped, await timers.setTimeout(1, 'late'), await heard,
      await new Promise((resolve) => execFile(...echo, (_, text) => resolve(text.trim()))),
      typeof later(() => {}, 0),
    ];
    ",
  )
  .await;
  assert_eq!(
    out,
    json!([true, false, "u :p", 2, "x", "late", "posted", "said", "object"])
  );
}
