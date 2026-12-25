# T02 — Identitate utilizator și stocare

- **Status:** done
- **Depinde de:** T01
- **Branch:** `feature/t02-user-identity-and-storage`

## Scop

Implementează modelul de cont și stratul de persistență SQLite pentru conturi: schema, crearea bazei, validarea username/parolă și hashing-ul parolei. Fără rețea încă; logica este testabilă direct.

Nu intră în scope: transportul TLS (T03), mesajele (T04).

## Documente de referință

- `DECISIONS.md` D04 (cont + parolă, hash, identitate de sesiune), D06 (SQLite sursă de adevăr).
- `CONTRACTS.md` §2 (reguli username/parolă), §11.1/§11.2 (register/login), §13 (UUID v4 criptografic).
- `ENGINEERING_RULES.md` §3 (argon2/bcrypt, rusqlite), §6 (teste cu SQLite izolat), §7 (fără secrete în loguri).

## Criterii de acceptare

1. Schema SQLite pentru conturi: `user_id` (UUID v4), `username` normalizat lowercase unic, hash de parolă, timestamp creare.
2. Username validat conform §2: 3–32 ASCII, începe cu literă, doar litere/cifre/`_`, unicitate case-insensitive.
3. Parolă validată conform §2: întâi ≤ 512 octeți UTF-8, apoi 12–128 caractere Unicode; peste 512 octeți se respinge fără hashing.
4. Parola se stochează doar ca hash (argon2/bcrypt). Hash-ul și parola nu apar niciodată în loguri.
5. Crearea unui cont cu nume existent (după normalizare) eșuează cu eroarea echivalentă `USERNAME_TAKEN`, fără rânduri noi.
6. Verificarea parolei nu dezvăluie dacă username-ul există (bază pentru `AUTH_FAILED` nediferențiat).
7. Testele folosesc SQLite în memorie sau fișier temporar izolat; sunt deterministe.

## Pași de implementare

1. Adaugă dependențele (`rusqlite`, `argon2`/`bcrypt`, `uuid`).
2. Definește tipul `User` și erorile de domeniu în `common` sau `server`.
3. Scrie migrarea/`CREATE TABLE` pentru conturi, cu index unic pe username normalizat.
4. Implementează `create_user`, `find_user_by_username`, `verify_password`.
5. Implementează normalizarea și validările username/parolă.
6. Scrie teste: validări, unicitate, hashing round-trip, respingere parolă prea mare fără hashing.

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

- Branch dedicat: `feature/t02-user-identity-and-storage`.
- `common::validation` aplică validarea username-ului și parolei conform CONTRACTS §2; username-urile sunt normalizate lowercase.
- `AccountStore` creează schema SQLite, stochează numai hash-uri Argon2id cu salt aleator, generează UUID v4 și oferă creare/căutare/verificare credentiale.
- Verificarea pentru username inexistent și parolă greșită returnează același rezultat. Parola peste 512 octeți este respinsă înainte de hashing.
- Dependențe T02: `rusqlite` cu SQLite bundled, `argon2`, `uuid` v4 și `rand_core` cu `getrandom` pentru săruri.
- `cargo fmt --all --check` — trecut în worktree-ul curat al commitului T02.
- `cargo check --workspace --all-targets` — trecut fără avertismente în worktree-ul curat al commitului T02.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings` — trecut în worktree-ul curat al commitului T02.
- `cargo test --workspace` — trecut în worktree-ul curat al commitului T02: 4 teste `common`, 4 teste `server`, toate celelalte targets și doc-tests fără eșec.
- Commit `bee7fc8` (`Add SQLite account storage and password verification`) este integrat în baza locală `main`.
