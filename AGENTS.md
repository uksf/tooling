# uksf/tooling

Rust workspace with two release binaries: `uksf-patcher` (patches third-party PBOs from JSON manifests) and `uksf-sign` (Arma key creation, signing, verification). The UKSF API modpack build runs both. The README lists the commands.

For background on PBO obfuscation, ODOL model editing, manifests, and signing rules, install the UKSF agent kit from [`uksf/agents`](https://github.com/uksf/agents) and read `references/concepts/arma-pbo-models-and-dependency-patching.md` in the `uksf-knowledge` skill.

## Checks

CI runs clippy and the tests on Windows and Linux, and the format check on Linux only. Run all three before you push:

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

A `v*` tag builds the release binaries.

## Patcher rules

- Manifests live in `uksf/modpack` under `patches/<mod folder>/<pbo>.json`. Only top-level JSON files in a mod folder are manifests. Nested JSON files are assets that a manifest uses.
- Each asset lists its operations under `ops`. An asset can also set `copyOf` (make a new file from another asset) or `remove: true`, and `remove` excludes `ops` and `copyOf`.
- An op field named `source` is always a file path next to the manifest. The loader reads it and adds it to the patch-set hash. Give any other value another key name, such as `animationSource`.
- Asset paths are read as Latin-1: one character per raw name byte. This is how a manifest names an entry in a Cyrillic-mangled PBO. `uksf-patcher inspect <pbo>` prints names in the same form.
- `pristineSha256` must be the hash of the unpatched Workshop PBO (`uksf-patcher hash <pbo>`). A client's installed mod folder holds patched PBOs, so its hash does not match. Use a fresh Workshop download.
- `--state` must be outside the mod folder. For a scratch test, use `<scratch>/mod/addons` for the PBO and `<scratch>/state` for the state.
- The op dispatcher is `patcher/src/engine_ops.rs`. When you add or rename an op, check every manifest in `uksf/modpack` `origin/main` with `verify`. An unknown op fails the whole manifest with `unknown op '<name>'`. Read manifests from `origin/main` or a fresh worktree, not from a local checkout that can be behind.
- `patcher/tests/oracle` compares this tool with the frozen C# patcher (`uksf/uksf-patcher`). A ported op passes when both tools give identical PBO bytes, semantically identical state JSON and backup files, a passing `verify`, and a second `apply` that leaves the PBO bytes and modification time unchanged.

## Signing rules

- `uksf-sign` computes the three `.bisign` hashes from the PBO as stored, as DSSignFile does. Do not swap in HEMTT's signing hashes: HEMTT re-sorts and decompresses entries, so its signatures differ on third-party PBOs. `sign/tests/fixtures` holds DSSignFile output to test against.
- `verify` must compare the signature's modulus, exponent, and length with the trusted `.bikey` before it checks the hashes. HEMTT's own `verify` uses the key inside the signature and checks only the authority name.
