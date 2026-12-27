//! Names that are not ASCII, made from UTF-8 where a name is there already whose
//! characters are those bytes.

use ferrijs::{RunOptions, Runtime};

#[tokio::test]
async fn a_name_is_not_taken_for_one_that_looks_like_its_bytes() {
  let rt = Runtime::builder().build().await.expect("runtime");
  let given = [serde_json::json!({ "\u{e9}": 1, "\u{4e2d}": 2 })];
  let run = rt
    .eval_script(
      r#"
      const known = { "\u00c3\u00a9": 0, "\u00e4\u00b8\u00ad": 0 };
      const read = JSON.parse('{"\u00e9":1,"\u4e2d":2}');
      const rows = JSON.parse('[{"\u00e9":1},{"\u00e9":2}]');
      return [Object.keys(read), Object.keys(args[0]), rows.map((row) => row["\u00e9"]), Object.keys(known).length];
      "#,
      &given,
      RunOptions::default(),
    )
    .await;
  let value = run.result.expect("runs");
  assert_eq!(
    value,
    serde_json::json!([["\u{e9}", "\u{4e2d}"], ["\u{e9}", "\u{4e2d}"], [1, 2], 2])
  );
}
