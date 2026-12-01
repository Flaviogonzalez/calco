# Working on calco

## Code

- English everywhere: identifiers, messages, docs.
- No comments. Every public item gets a one-line `///` doc; `#![warn(missing_docs)]` enforces it.
  Doc comments on `src/ir` types become the JSON Schema descriptions in `schema/`.
- Library errors are `calco::Error` (setup and tools) or `ir::Failure` (a document or surface
  that could not be read). No `Result<_, String>` in the library.
- Nothing specific to one set of documents in `src/`: thresholds, lexicons and languages belong
  to a policy.

## Checks before a PR

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

- `schema/` changes only when a contract changes: regenerate with `UPDATE_SCHEMAS=1 cargo test`
  and say so in the PR.
- For changes that affect reading, run `calco bench run` on the synthetic set before and after and
  attach `calco bench compare`; a PR that makes pages worse is not ready.
- `tests/golden.rs` reads small generated PDFs end to end with the default policy and OCR off;
  `tests/decisions.rs` is the decision table of the default rules. Fixtures use non-embedded
  Helvetica, which pdfium replaces with a different system font on each platform, so vertical
  coordinates are compared in whole points. Both are `insta` snapshots in
  `tests/snapshots/`. A new reading case gets a fixture in `src/pdf/fixtures.rs` and a `golden!`
  line; a new rule or threshold gets rows in the table.
- When a snapshot changes, review the diff with `cargo insta review` and accept it only if the new
  output is the intended one; say which snapshots changed and why in the PR.
- Never edit `schema/` or `tests/snapshots/` to make a test pass.
