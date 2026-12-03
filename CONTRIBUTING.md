# Contributing

## Bug reporting

Open an issue at <https://github.com/jxtt-dev/rust_demo_preview/issues>. Include:

- the version of the launcher or the command-line tool,
- the command that you ran and its full output,
- the steps that reproduce the problem.

Do not attach a `.dem` file unless it contains no private information.

## Submitting changes

Open a pull request against `main`. Before you submit, make sure these checks pass:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cd demo_viewer; npm ci; npm run verify
```

Add a test for new behavior or a bug fix. Your contribution is licensed under the MIT License
of this repository.
