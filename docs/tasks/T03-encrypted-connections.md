# T03 — Conexiuni criptate (TLS 1.3)

- **Status:** in-progress
- **Depinde de:** T02
- **Branch:** `feature/t03-encrypted-connections`

## Scop

Implementează transportul: serverul ascultă pe TCP cu TLS 1.3, clientul se conectează cu verificarea certificatului, și stratul de cadre length-framed JSON peste TLS. Fiecare conexiune obține chei de sesiune distincte.

Nu intră în scope: autentificarea de aplicație (T04), persistența mesajelor (T05).

## Documente de referință

- `DECISIONS.md` D02 (TLS 1.3, chei efemere per conexiune, fără fallback în clar), D05 (cadru length-framed JSON).
- `CONTRACTS.md` §1 (transport și încadrare, limită 65.536 octeți), §14 (limite cadru, nesting), §16 criteriul 1 și 2.
- `ENGINEERING_RULES.md` §3 (rustls), §6 (certificate de test locale, nu reale).

## Criterii de acceptare

1. Serverul acceptă conexiuni TCP și negociază TLS 1.3; nu există fallback TCP în clar.
2. Clientul verifică certificatul serverului conform unei configurații explicite de încredere; un certificat invalid este refuzat.
3. Codec de cadre: prefix lungime u32 big-endian + payload JSON UTF-8; cadru > 65.536 octeți este respins și conexiunea închisă.
4. Codecul citește/scrie cadre complete corect chiar când TCP fragmentează sau combină datele; nu alocă buffer de dimensiunea declarată înainte de validarea limitei.
5. Două conexiuni succesive folosesc sesiuni/chei distincte; traficul de aplicație nu circulă în clar pe socket (verificabil prin test).
6. Cheile de sesiune nu se loghează și nu se persistă.

## Pași de implementare

1. Adaugă `rustls` (+ `tokio-rustls` dacă async) și generatorul de certificate de test.
2. Implementează acceptorul TLS pe server și conectorul TLS pe client, cu verificarea certificatului.
3. Implementează `read_frame`/`write_frame` (u32 BE + payload), cu validarea limitei înainte de alocare.
4. Scrie un helper de test care generează un certificat/cheie locale pentru teste (ne-versionate).
5. Teste: round-trip de cadre, respingerea cadrului prea mare, refuzul certificatului invalid, sesiuni distincte pe două conexiuni.

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

- 2026-12-25: Creat branch-ul dedicat `feature/t03-encrypted-connections` și bazat pe `main` după integrarea T02 (`bee7fc8`).
- 2026-12-25: Adăugat TLS 1.3 cu rustls, configurare explicită de certificate PEM pentru server și root-uri de încredere pentru client, fără fallback în clar. Dezactivată reluarea sesiunii pe server și emiterea de ticket-uri TLS 1.3.
- 2026-12-25: Adăugat codec JSON length-framed cu prefix u32 big-endian și limita contractuală de 65.536 octeți; lungimea este verificată înainte de alocarea payload-ului.
- 2026-12-25: Adăugate teste pentru cadre fragmentate/combinate și supradimensionate, certificat de server neîncrezut, octeți aplicație observați ca trafic TLS pe TCP și exporter TLS distinct pe două conexiuni.
- 2026-12-25: Eliminată excluderea documentației prin reguli versionate în `.gitignore`; setul SSD și `AGENTS.md` sunt vizibile pentru Git în branch.
- Verificări trecute după rebase (cu `$env:CARGO_INCREMENTAL = '0'` pentru a evita warning-urile de hardlink ale incremental cache-ului Windows): `cargo fmt --all --check`, `cargo check --workspace --all-targets --offline`, `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings` și `cargo test --offline --workspace`.
- Statusul rămâne `in-progress` până la integrarea în baza comună; criteriile de acceptare sunt acoperite de cod și teste pe acest branch.
