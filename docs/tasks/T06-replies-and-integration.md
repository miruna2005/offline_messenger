# T06 — Reply-uri și integrare

- **Status:** todo
- **Depinde de:** T05
- **Branch:** `feature/t06-replies-and-integration`

## Scop

Implementează reply-ul (un mesaj cu `reply_to` setat), cu validarea și rutarea server-side a destinatarului, și finalizează integrarea: clientul CLI complet (register/login/send/reply/history/logout) și testele de integrare care acoperă criteriile din `CONTRACTS.md` §16.

## Documente de referință

- `DECISIONS.md` D08 (reply referă un mesaj persistent).
- `CONTRACTS.md` §5 (reguli reply), §11.3 (`reply_to`), §11.7 (`logout`), §16 criteriul 7, plus validarea tuturor criteriilor §16.

## Criterii de acceptare

1. Reply = `send_message` cu `reply_to` = `message_id` existent; mesajul reply are ID și `sent_at` proprii și urmează același ciclu de livrare/istoric.
2. Serverul validează că mesajul referit există și că autorul reply-ului este unul dintre cei doi participanți; destinatarul reply-ului este **celălalt** participant (rutare server-side).
3. Un user poate răspunde și la propriul mesaj; reply-ul nu poate fi direcționat către un terț.
4. `reply_to` invalid/inaccesibil/inexistent → `MESSAGE_NOT_FOUND` sau `NOT_ALLOWED`, fără a crea mesaj; serverul nu dezvăluie existența unui mesaj la care expeditorul nu are acces.
5. `logout` (§11.7): răspunde `result={}` și închide conexiunea; pe conexiune neautentificată → `AUTH_REQUIRED`.
6. Clientul CLI suportă fluxul complet și tratează corect evenimentele `message_delivery` sosite oricând (inclusiv înainte de răspunsul de login).
7. Teste de integrare care acoperă toate cele 10 criterii din `CONTRACTS.md` §16.

## Pași de implementare

1. Extinde `send_message` pentru a trata `reply_to`: validare existență, autorizare participant, derivarea destinatarului.
2. Implementează `logout`.
3. Finalizează clientul CLI: comenzi, afișarea istoricului cronologic, dedup local după `message_id`.
4. Scrie testele de integrare pentru §16 (sesiuni TLS distincte, offline+pending, retransmitere+dedup, idempotență, reply, izolare istoric, respingere intrări invalide, fără secrete în erori/loguri).
5. Rulează toate verificările pe întreg workspace-ul.

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

(Se completează pe parcurs.)
