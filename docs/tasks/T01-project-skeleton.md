# T01 — Schelet de proiect (workspace Cargo)

- **Status:** done
- **Depinde de:** —
- **Branch:** `feature/t01-project-skeleton`

## Scop

Creează scheletul workspace-ului Cargo cu cele trei crate-uri (`common`, `server`, `client`) conform `ENGINEERING_RULES.md` §1. Stabilește structura de module, `.gitignore` și o bază care compilează și trece verificările, fără logică de domeniu încă.

Nu intră în scope: TLS, SQLite, autentificare, protocol complet. Doar scheletul care compilează.

## Documente de referință

- `DECISIONS.md` D01 (workspace Rust, crate comun + binare).
- `ENGINEERING_RULES.md` §1 (structură), §3 (dependențe), §4 (fără warning), §7 (secrete, `.gitignore`).

## Criterii de acceptare

1. Există `Cargo.toml` la rădăcină cu `[workspace]` și membrii `crates/common`, `crates/server`, `crates/client`.
2. `crates/common` este o bibliotecă (`lib.rs`); `server` și `client` sunt binare cu `main.rs` care pornesc și ies curat.
3. `.gitignore` ignoră `target/`, fișiere `*.db`/`*.sqlite`, chei private și certificate de dezvoltare.
4. Toate verificările din §Verificări trec, fără erori și fără avertismente și fără suprimări de lint.
5. Niciun secret, cheie sau bază de date nu este adăugat în Git.

## Pași de implementare

1. `cargo new --lib crates/common`, `cargo new crates/server`, `cargo new crates/client` (sau echivalent manual).
2. Creează `Cargo.toml` de workspace cu lista de membri și, opțional, `[workspace.dependencies]`.
3. Denumește binarele `om-server` și `om-client` prin `[[bin]]` sau `name` în fiecare `Cargo.toml`.
4. Adaugă module goale, documentate, în `common` (de ex. `protocol`, `error`, `validation`) fără implementare încă.
5. Scrie `.gitignore`.
6. Rulează verificările.

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

- Branch-ul dedicat a fost creat: `feature/t01-project-skeleton`.
- Au fost adăugate workspace-ul Cargo, crate-urile `om-common`, `om-server` și `om-client`, modulele comune inițiale și `.gitignore`.
- `cargo fmt --all --check` — trecut.
- `cargo check --workspace --all-targets` — trecut fără avertismente.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings` — trecut fără avertismente.
- `cargo test --workspace` — trecut; toate testele unitare și doc-tests s-au executat cu succes (0 teste definite).
- Commit-ul `6035d7d` a fost integrat în baza comună (`main`); criteriile T01 sunt verificate.
