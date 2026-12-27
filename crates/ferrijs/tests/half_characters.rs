#![allow(clippy::expect_used)]
//! A string of a script's may hold half a character, which UTF-8 has no form for. What
//! needs UTF-8 gets U+FFFD for it, once, and nothing throws for it.

use ferrijs::{RunOptions, Runtime};

async fn eval(source: &str) -> serde_json::Value {
  let rt = Runtime::builder().build().await.expect("runtime");
  let run = rt.eval_script(source, &[], RunOptions::default()).await;
  run.result.expect("answers")
}

#[tokio::test]
async fn half_a_character_is_text_like_any_other() {
  let answers = eval(
    r"
      const half = 'a\ud800b';
      const form = new FormData();
      form.append(half, half);
      const { Readable } = require('node:stream');
      const { text } = require('node:stream/consumers');
      return [
        [...form][0].join(),
        await new Response(half).text(),
        await text(Readable.from([half])),
        new DOMException(half).message,
        require('node:path').posix.join(half, 'x'),
        require('node:util').toUSVString(half),
        require('node:zlib').gunzipSync(require('node:zlib').gzipSync(half)).toString(),
        Buffer.from(half).toString(),
        Buffer.from('\ud83d\ude00\ude00\ud83d').toString(),
        Buffer.byteLength(half),
      ];
    ",
  )
  .await;
  let one = "a\u{fffd}b";
  assert_eq!(
    answers,
    serde_json::json!([
      format!("{one},{one}"),
      one,
      one,
      one,
      format!("{one}/x"),
      one,
      one,
      one,
      "😀\u{fffd}\u{fffd}",
      5
    ])
  );
}

#[tokio::test]
async fn base64_takes_what_is_no_string_and_refuses_as_node_does() {
  let answers = eval(
    r"
      const answer = (ask) => { try { return ask(); } catch (error) { return `${error.name} ${error.code} ${error.message}`; } };
      return [
        () => btoa(5), () => btoa('\xe9'), () => btoa('\u0436'), () => btoa('\ud800'), () => btoa(),
        () => atob(null), () => atob(' a G V 5 '), () => atob('YR==\t'), () => atob('ab='), () => atob('===='),
        () => atob('abcde'), () => atob('_-aa'),
      ].map(answer);
    ",
  )
  .await;
  assert_eq!(
    answers,
    serde_json::json!([
      "NQ==",
      "6Q==",
      "InvalidCharacterError 5 Invalid character",
      "InvalidCharacterError 5 Invalid character",
      "TypeError ERR_MISSING_ARGS The \"input\" argument must be specified",
      "\u{9e}\u{e9}e",
      "hey",
      "a",
      "InvalidCharacterError 5 Invalid character",
      "InvalidCharacterError 5 Invalid character",
      "InvalidCharacterError 5 The string to be decoded is not correctly encoded.",
      "InvalidCharacterError 5 Invalid character"
    ])
  );
}
