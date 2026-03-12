# Repository Guidelines

## Project Structure & Module Organization
The active crate lives at the repository root. Rust source is in [`src/`](./src), with the current entrypoint at `src/main.rs`. Build output is ignored under `target/`.

`refrence/GrokSearch/` is a bundled Python reference implementation of the same idea. It contains upstream-style docs, images, and a Python package under `refrence/GrokSearch/src/grok_search/`. Treat that directory as reference material unless a task explicitly targets the Python version.

## Build, Test, and Development Commands
- `cargo build`: compile the Rust crate.
- `cargo run`: run the current Rust binary locally.
- `cargo test`: run Rust unit and integration tests.
- `cargo fmt`: format Rust code with standard style.
- `cargo clippy --all-targets --all-features -D warnings`: catch lint issues before review.

For the Python reference project only:
- `cd refrence/GrokSearch && uv sync`: install Python dependencies.
- `cd refrence/GrokSearch && uv run grok-search`: start the reference MCP server.

## Coding Style & Naming Conventions
Use Rust 2024 idioms and default `rustfmt` formatting. Prefer 4-space indentation, `snake_case` for functions and modules, `PascalCase` for types, and `SCREAMING_SNAKE_CASE` for constants. Keep modules focused; if `src/main.rs` grows, move logic into dedicated files under `src/`.

For changes inside `refrence/GrokSearch/`, follow existing Python conventions: `snake_case` modules, type-aware code, and minimal, targeted comments.

## Testing Guidelines
There are no committed tests yet in the Rust crate. Add unit tests next to the code with `#[cfg(test)]` for small behaviors, and use a top-level `tests/` directory for integration coverage. Name tests after observable behavior, for example `returns_error_for_missing_api_key`.

If you modify the Python reference project, run `uv run pytest` from `refrence/GrokSearch/`. Add tests alongside new Python behavior even though no suite is currently checked in.

## Commit & Pull Request Guidelines
This repository has no established Git history yet, so use short imperative commit subjects and keep them scoped, for example `feat: add query parser` or `docs: add contributor guide`.

Pull requests should explain intent, summarize code changes, list verification commands, and note any config or API assumptions. Include logs or screenshots only when the change affects CLI output or external integrations.
