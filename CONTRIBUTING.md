# Contributing

Work on `dev`. Use synthetic or redistributable media fixtures and keep live checks opt-in. Update the changelog, compatibility matrix and testing notes when behavior changes.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --locked
cargo test --workspace --all-features --locked
cargo test --workspace --no-default-features --locked
cargo build --workspace --locked
cargo build --workspace --release --locked
cargo doc --workspace --all-features --no-deps --locked
cargo deny --all-features --locked check licenses
```

On Windows, use Developer PowerShell when Cargo needs the Visual Studio C toolchain or bundled CMake. The isolated network tests bind a loopback proxy and verify CONNECT and TLS. They require local loopback socket access.
