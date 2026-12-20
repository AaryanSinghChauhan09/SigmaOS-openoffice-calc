# SigmaOS-openoffice-calc

Spreadsheet calculation engine for SigmaOS — cell grid model (`CalcGrid`), A1-style cell refs, and formula evaluation.

- **Category:** Office
- **Engine:** office_suite
- **Language:** Rust

## Usage

```sh
cargo build && cargo test
```

Core calc engine for the SigmaOS office suite (`SigmaOS-genoffice`); `CellValue` covers empty/number/text/formula.

## Build & Test

```sh
cargo build
cargo test
```

Tests follow AAA pattern (`tests/integration_test.rs`).

Part of the SigmaOS multi-repository component ecosystem.

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet connector and registry
