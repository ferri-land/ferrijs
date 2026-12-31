#![allow(clippy::expect_used, clippy::panic)]
#![cfg(feature = "fetch-classes")]
//! `Headers`, `Request` and `Response` where a realm has no `fetch`, with the client in
//! the build or without it.

use ferrijs::{FnExtension, RunOptions, Runtime};
use serde_json::json;

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder()
    .without_fetch()
    .extension(FnExtension::new("server", ferrijs::web::define_classes))
    .build()
    .await
    .expect("a realm");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.unwrap_or_else(|error| panic!("{error}"))
}

#[tokio::test]
async fn bodies_are_read_copied_and_streamed() {
  let read = eval(
    "const answer = Response.json({ n: 1 }, { status: 201, headers: { 'x-a': 'b' } });
     const copy = answer.clone();
     const streamed = new Response(new Blob(['a', 'b']).stream());
     const form = new FormData(); form.set('note', 'hi');
     const sent = new Request('http://acme.example/', { method: 'POST', body: form });
     const again = new Request(sent);
     const chunks = [];
     for await (const chunk of copy.body) chunks.push(...chunk);
     return [typeof fetch, answer.status, answer.headers.get('x-a'), (await answer.json()).n,
       new TextDecoder().decode(new Uint8Array(chunks)), await streamed.text(),
       (await again.formData()).get('note'), sent.bodyUsed];",
  )
  .await;
  assert_eq!(read, json!(["undefined", 201, "b", 1, "{\"n\":1}", "ab", "hi", true]));
}

#[tokio::test]
async fn a_body_is_read_once() {
  let read = eval(
    "const none = new Response(null); const some = new Response('a');
     await none.text(); await some.text();
     const refused = await some.text().catch((error) => error.name);
     return [await none.text(), none.body, none.bodyUsed, some.bodyUsed, refused, some.body.locked];",
  )
  .await;
  assert_eq!(read, json!(["", null, false, true, "TypeError", true]));
}
