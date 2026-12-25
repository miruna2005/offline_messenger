# T05 — Livrare offline și istoric

- **Status:** todo
- **Depinde de:** T04
- **Branch:** `feature/t05-offline-delivery-and-history`

## Scop

Implementează livrarea mesajelor către destinatari offline (păstrare până la ACK, retransmitere la reconectare, deduplicare după `message_id`) și `get_history` cu paginare stabilă și izolare per cont.

Nu intră în scope: reply-urile (T06).

## Documente de referință

- `DECISIONS.md` D07 (livrare durabilă confirmată de client), D09 (istoric autorizat server-side).
- `CONTRACTS.md` §4 (retransmitere, deduplicare), §6 (istoric), §11.6 (`get_history`), §12 (pending/delivered, reconectare), §13 (ordine `(sent_at, message_id)`), §15 (retenție), §16 criteriile 4, 5, 8.

## Criterii de acceptare

1. Un mesaj către un destinatar offline rămâne `pending` și este livrat ca `message_delivery` la următoarea autentificare a destinatarului.
2. După reconectare, serverul retransmite mesajele încă `pending`; clientul deduplică după `message_id` și trimite ACK idempotent, inclusiv pentru duplicate.
3. Deconectarea după eveniment dar înainte de ACK duce la retransmitere cu același `message_id`; ACK duplicat nu are efect secundar.
4. `get_history` (§11.6): `with_user` username valid sau `null`; `before` UUID sau `null`; `limit` 1–100 (implicit 50).
5. Rezultatele sunt ordonate descrescător după `(sent_at, message_id)`, max `limit`, cu `next_before` corect (ID-ul ultimului returnat dacă mai există pagină, altfel `null`).
6. Izolare: un user vede doar mesajele unde e expeditor sau destinatar; nu poate obține istoricul altui cont schimbând un ID; cursor necunoscut → `INVALID_REQUEST`; username necunoscut → `RECIPIENT_NOT_FOUND`.
7. După restart, serverul reia livrarea mesajelor `pending`; conturile și mesajele persistă.

## Pași de implementare

1. La autentificare, interoghează mesajele `pending` pentru user și trimite-le ca evenimente.
2. Asigură retransmiterea pe reconectare pentru tot ce e `pending`.
3. Implementează `get_history` cu query ordonat `(sent_at, message_id)` și paginare pe cursor `before`.
4. Aplică autorizarea: filtrul pe `sender_id`/`recipient_id` = userul autentificat.
5. Teste: livrare offline end-to-end, retransmitere + dedup, paginare stabilă, izolare între conturi, reluare după restart (fișier temporar reutilizat).

## Verificări

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

(Se completează pe parcurs.)
