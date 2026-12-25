# T04 — Mesagerie online

- **Status:** todo
- **Depinde de:** T02, T03
- **Branch:** `feature/t04-online-messaging`

## Scop

Implementează protocolul de aplicație peste TLS: autentificare pe conexiune (`register`/`login`), sesiune legată de un utilizator, `send_message` cu persistare, livrarea către un destinatar conectat prin eveniment `message_delivery` și `ack_message`. Plus limitarea de rată și limitele de cereri în zbor.

Nu intră în scope: livrarea offline la reconectare și istoricul (T05), reply-urile (T06).

## Documente de referință

- `DECISIONS.md` D04, D05, D07, D10.
- `CONTRACTS.md` §1 (tipuri mesaj, request_id/event_id), §2 (auth), §3 (modelul mesajului), §4 (trimitere/livrare/ACK), §8 (coduri eroare), §10 (câmpuri comune, 128 cereri în zbor), §11.1–§11.5, §12 (stări pending/delivered), §17 (rate limiting).

## Criterii de acceptare

1. `register`/`login` conform §11.1/§11.2: permise doar înainte de autentificare; după succes sesiunea e legată de un singur user; `AUTH_FAILED` nediferențiat; al doilea `register`/`login` pe aceeași conexiune → `INVALID_REQUEST`.
2. O conexiune neautentificată poate cere doar register/login; altceva → `AUTH_REQUIRED`.
3. `send_message` validează destinatar, corp (1–8.192 octeți), persistă mesajul atomic înainte de a răspunde, apoi returnează `message_id`, `sent_at`, `delivery_state="pending"`.
4. `client_message_id` este cheie de idempotency per expeditor: retry cu aceleași date → același rezultat, fără al doilea mesaj; reuse cu date diferite → `REQUEST_ID_CONFLICT`.
5. Dacă destinatarul e conectat, primește eveniment `message_delivery` cu schema din §3.
6. `ack_message` marchează `pending → delivered` atomic și idempotent; ACK pentru mesaj inexistent → `MESSAGE_NOT_FOUND`; pentru mesajul altui user → `NOT_ALLOWED`.
7. Limita de 128 cereri în zbor per conexiune: depășire → `TOO_MANY_REQUESTS`; ID activ duplicat → `INVALID_REQUEST`.
8. Token bucket-uri §17 cu consum atomic în două faze; depășire → `RATE_LIMITED` fără efect de domeniu.
9. Erorile și logurile nu conțin parole, chei, SQL, căi sau corpuri complete de mesaj.

## Pași de implementare

1. Definește în `common` tipurile de cereri/răspunsuri/evenimente și codurile de eroare (serde).
2. Pe server: loop de citire cadre, dispecer pe `type`, gestionarea setului de `request_id` active (max 128).
3. Implementează autentificarea și legarea sesiunii de user.
4. Schema SQLite pentru mesaje (din §3) + tranzacție de persistare + tabel idempotency pe `client_message_id`.
5. Registru de conexiuni online pentru rutarea `message_delivery` către destinatarul conectat.
6. Implementează `ack_message` cu tranziția atomică de stare.
7. Implementează limiterele token bucket (§17) cu consum atomic.
8. Teste: fluxul online complet, idempotență send/ack, erori, limite de cereri și rate limiting.

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

(Se completează pe parcurs.)
