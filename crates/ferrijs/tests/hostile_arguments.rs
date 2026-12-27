#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Arguments no program means to pass. Each of these once took down the process, hung it
//! where the realm's time limit does not reach, or went on as if nothing were wrong.

use ferrijs::{RunOptions, Runtime};

/// Runs `calls` and returns `"<name> <code>"` of what each threw, or its result.
async fn outcomes(calls: &str) -> Vec<String> {
  let realm = Runtime::builder().build().await.expect("runtime");
  let source = format!(
    r"import crypto from 'node:crypto';
      export default [{calls}].map(call => {{
        try {{ return String(call()); }} catch (error) {{ return `${{error.name}} ${{error.code}}`; }}
      }});"
  );
  let run = realm
    .eval_module_source("entry.mjs", &source, &[], RunOptions::default())
    .await;
  let value = run.result.unwrap_or_else(|e| panic!("{e}"));
  serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn buffers_beyond_reach_are_refused() {
  let refused = "RangeError ERR_OUT_OF_RANGE";
  assert_eq!(
    outcomes(
      "() => Buffer.alloc(2 ** 53), () => Buffer.alloc(2 ** 40, 'a'), () => Buffer.alloc(2 ** 40, 1),
       () => Buffer.allocUnsafe(2 ** 53), () => Buffer.allocUnsafeSlow(2 ** 40), () => crypto.randomBytes(2 ** 40)"
    )
    .await,
    [refused; 6]
  );
  assert_eq!(
    outcomes(
      "() => Buffer.alloc(3, '').join(), () => Buffer.alloc(5, 'ab').toString(),
       () => Buffer.allocUnsafe(3).join(), () => Buffer.allocUnsafeSlow(0).length"
    )
    .await,
    ["0,0,0", "ababa", "0,0,0", "0"]
  );
}

#[tokio::test]
async fn random_numbers_are_drawn_or_refused() {
  let (kind, range) = ("TypeError ERR_INVALID_ARG_TYPE", "RangeError ERR_OUT_OF_RANGE");
  assert_eq!(
    outcomes(
      "() => crypto.getRandomValues([1, 2]), () => crypto.getRandomValues({}),
       () => crypto.randomFillSync([1, 2]), () => crypto.randomFillSync({})"
    )
    .await,
    [kind; 4],
    "nothing may be handed back unfilled"
  );
  assert_eq!(
    outcomes(
      "() => crypto.randomInt(0), () => crypto.randomInt(5, 5), () => crypto.randomInt(5, 2),
       () => crypto.randomInt(0, 2 ** 48 + 1)"
    )
    .await,
    [range; 4]
  );
  assert_eq!(
    outcomes("() => crypto.randomInt(1), () => crypto.randomInt(-3, -2)").await,
    ["0", "-3"]
  );
}

#[tokio::test]
async fn only_events_are_dispatched() {
  let kind = "TypeError ERR_INVALID_ARG_TYPE";
  assert_eq!(
    outcomes(
      "() => new EventTarget().dispatchEvent({}), () => new EventTarget().dispatchEvent(null),
       () => new EventTarget().dispatchEvent({ type: 'x' }), () => Buffer.from('abc').copy({})"
    )
    .await,
    [kind; 4]
  );
  assert_eq!(
    outcomes(
      "() => new EventTarget().dispatchEvent(new Event('x')),
       () => new EventTarget().dispatchEvent(new CustomEvent('x')),
       () => new EventTarget().dispatchEvent(new (class extends Event {})('x'))"
    )
    .await,
    ["true"; 3]
  );
}

/// A body that is still arriving left its `Response` unusable, and `clone()` panicked.
#[cfg(feature = "fetch")]
#[tokio::test]
async fn an_object_stays_usable_while_its_body_is_read() {
  assert_eq!(
    outcomes(
      "() => { const r = new Response(new ReadableStream()); r.text(); return [r.status, r.bodyUsed].join(); },
       () => { const r = new Response(new ReadableStream()); r.text(); r.clone(); },
       () => { const r = new Request('http://localhost', { method: 'POST', body: 'a' }); r.json(); return r.method; },
       () => { const r = new Response('a'); r.text(); return r.text() instanceof Promise; }"
    )
    .await,
    ["200,true", "TypeError undefined", "POST", "true"]
  );
}

#[cfg(feature = "intl")]
#[tokio::test]
async fn an_endless_list_of_locales_is_refused() {
  assert_eq!(
    outcomes("() => new Intl.NumberFormat({ length: 2 ** 40 }), () => 'a'.localeCompare('b', { length: 2 ** 53 })")
      .await,
    ["RangeError undefined"; 2]
  );
}

/// What a key says about itself comes from outside.
#[tokio::test]
async fn keys_that_misname_their_algorithm_are_refused() {
  let realm = Runtime::builder().build().await.expect("runtime");
  let source = r"
    const refused = [];
    for (const alg of ['', 'H', 'HS', 'H\u00e9', '\u00e9', 'A', 'A1', 'A25', 'A256']) {
      for (const algorithm of [{ name: 'HMAC', hash: 'SHA-256' }, { name: 'AES-GCM' }]) {
        const key = { kty: 'oct', k: 'AAAAAAAAAAAAAAAAAAAAAA', alg };
        const usages = algorithm.hash ? ['sign'] : ['encrypt'];
        await crypto.subtle.importKey('jwk', key, algorithm, true, usages).then(
          () => refused.push(`accepted ${alg}`),
          error => refused.push(error.name),
        );
      }
    }
    export default [...new Set(refused)].join();";
  let run = realm
    .eval_module_source("entry.mjs", source, &[], RunOptions::default())
    .await;
  assert_eq!(run.result.unwrap(), "DataError");
}

/// A panic in a native function ends its realm. It must not leave the caller waiting.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_in_a_promise_fails_the_run() {
  let realm = Runtime::builder()
    .extension(ferrijs::FnExtension::new("host", |ctx: &rquickjs::Ctx<'_>| {
      let explode = rquickjs::Function::new(
        ctx.clone(),
        rquickjs::function::Async(|| async {
          tokio::task::yield_now().await;
          "a bug in the host".parse::<i32>().unwrap()
        }),
      )?;
      ctx.globals().set("explode", explode)
    }))
    .build()
    .await
    .expect("runtime");
  let run = realm.eval_script("await explode()", &[], RunOptions::default());
  let run = tokio::time::timeout(std::time::Duration::from_secs(10), run)
    .await
    .expect("the run has to end");
  assert!(run.result.is_err());
  let after = realm.eval_script("1", &[], RunOptions::default()).await;
  assert!(after.result.is_err(), "the realm is gone");
}

/// A JWK need not name its algorithm, and one of the right name and size is taken.
#[tokio::test]
async fn keys_need_not_name_their_algorithm() {
  let realm = Runtime::builder().build().await.expect("runtime");
  let source = r"
    const taken = [];
    for (const [algorithm, usage, names] of [
      [{ name: 'HMAC', hash: 'SHA-256' }, 'sign', [undefined, 'HS256', 'HS384']],
      [{ name: 'AES-GCM' }, 'encrypt', [undefined, 'A128GCM', 'A256GCM']],
    ]) {
      for (const alg of names) {
        const key = { kty: 'oct', k: 'AAAAAAAAAAAAAAAAAAAAAA' };
        if (alg) key.alg = alg;
        await crypto.subtle.importKey('jwk', key, algorithm, true, [usage]).then(
          () => taken.push('taken'),
          error => taken.push(error.name),
        );
      }
    }
    export default taken.join();";
  let run = realm
    .eval_module_source("entry.mjs", source, &[], RunOptions::default())
    .await;
  assert_eq!(run.result.unwrap(), "taken,taken,DataError,taken,taken,DataError");
}

#[tokio::test]
async fn a_value_nested_past_the_stack_is_refused() {
  let nested = "import util from 'node:util';
    const nested = () => { let value = 1; for (let i = 0; i < 50000; i++) value = { value }; return value; };
    const [a, b] = [nested(), nested()];";
  let realm = Runtime::builder().build().await.expect("runtime");
  let source = format!(
    "{nested}
     const threw = (call) => {{ try {{ call(); return 'nothing'; }} catch (error) {{ return error.name; }} }};
     export default [
       threw(() => structuredClone(a)),
       threw(() => new MessageChannel().port1.postMessage(a)),
       threw(() => util.isDeepStrictEqual(a, b)),
       threw(() => new Response(a)),
     ];"
  );
  let run = realm
    .eval_module_source("nested.mjs", &source, &[], RunOptions::default())
    .await;
  let value = run.result.unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(
    value,
    serde_json::json!(["RangeError", "RangeError", "RangeError", "nothing"])
  );

  // What it answers with is as deep, and the host walks it.
  let run: ferrijs::Run<serde_json::Value> = realm
    .eval_module_source(
      "answer.mjs",
      &format!("{nested} export default a;"),
      &[],
      RunOptions::default(),
    )
    .await;
  drop(run);
}

/// The properties of a view say what a script wants them to. Where its memory is, and how
/// much of it there is, the engine alone knows: anything else was a write out of bounds.
#[tokio::test]
async fn a_view_that_lies_about_its_size_is_as_large_as_it_is() {
  let dir = tempfile::tempdir().expect("a directory");
  let file = dir.path().join("eight");
  std::fs::write(&file, [7; 64]).expect("a file");
  let source = format!(
    r"
    const fs = require('node:fs'), crypto = require('node:crypto'), {{ isDeepStrictEqual }} = require('node:util');
    const lie = (view, size = 1 << 16, offset = 1 << 30) => {{
      for (const [name, value] of [['length', size], ['byteLength', size], ['byteOffset', offset], ['buffer', new ArrayBuffer(1)]]) {{
        Object.defineProperty(view, name, {{ value }});
      }}
      return view;
    }};
    const memory = () => new ArrayBuffer(24);
    const say = (body) => {{ try {{ return body() }} catch (error) {{ return error.name }} }};
    const views = () => [new Uint8Array(memory(), 8, 8), new DataView(memory(), 8, 8), Buffer.from(memory(), 8, 8)];
    const touched = (view, body) => {{
      const all = new Uint8Array(view.buffer); lie(view); say(() => body(view));
      return all.subarray(0, 8).every((one) => one === 0) && all.subarray(16).every((one) => one === 0);
    }};
    const fd = fs.openSync({file:?}, 'r');
    const shared = lie(new Int32Array(new SharedArrayBuffer(8)), 1 << 20, 1 << 30);
    const out = [];
    for (const body of [(v) => globalThis.crypto.getRandomValues(v), (v) => crypto.randomFillSync(v), (v) => fs.readSync(fd, v, 0, 64, 0),
      (v) => fs.readvSync(fd, [v], 0), (v) => new TextEncoder().encodeInto('x'.repeat(64), v)]) {{
      out.push(views().map((view) => touched(view, body)));
    }}
    fs.closeSync(fd);
    return [out.flat().every((one) => one),
      crypto.createHash('sha256').update(lie(new DataView(memory(), 8, 8))).digest('hex') === crypto.createHash('sha256').update(Buffer.alloc(8)).digest('hex'),
      new TextDecoder().decode(lie(new DataView(memory(), 8, 8))).length, new Blob([lie(new DataView(memory(), 8, 8))]).size,
      say(() => Atomics.notify(shared, 1 << 19)), say(() => Atomics.waitAsync(shared, 1 << 19, 0).async),
      structuredClone(lie(new DataView(memory(), 8, 8))).byteLength, isDeepStrictEqual(lie(new Uint8Array(8)), new Uint8Array(8))];
    "
  );
  let rt = Runtime::builder()
    .permissions(ferrijs::Permissions::all())
    .build()
    .await
    .expect("runtime");
  let run = rt.eval_script(&source, &[], RunOptions::default()).await;
  let out: serde_json::Value = run.result.expect("runs");
  assert_eq!(
    out,
    serde_json::json!([true, true, 8, 8, "RangeError", "RangeError", 8, true])
  );
}

/// A length that panicked: of a buffer that was given away, and of a getter that was replaced.
#[tokio::test]
async fn a_length_is_no_reason_to_stop_the_realm() {
  let rt = Runtime::builder().build().await.expect("runtime");
  let source = r"
    const { serialize } = require('node:v8'), querystring = require('node:querystring');
    const buffer = new ArrayBuffer(16), views = [new Uint8Array(buffer, 4), new DataView(buffer), Buffer.from(buffer), buffer];
    structuredClone(buffer, { transfer: [buffer] });
    const bodies = [(v) => new Response(v), (v) => new Blob([v]), (v) => serialize(v), (v) => querystring.parse('a=1', v, v),
      (v) => new TextDecoder().decode(v), (v) => Buffer.from(v), (v) => Buffer.concat([v])];
    for (const view of views) for (const body of bodies) try { body(view) } catch {}
    Object.defineProperty(Object.getPrototypeOf(Uint8Array.prototype), 'length', { get() { return this } });
    for (const body of bodies) try { body(new Uint8Array(4)) } catch {}
    return 'alive'";
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  assert_eq!(run.result.expect("runs"), serde_json::json!("alive"));
}
