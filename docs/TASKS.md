# Plan de task-uri

Acest fișier este indexul planului de implementare. Fiecare task are un fișier propriu în `tasks/` cu scop, dependențe, criterii de acceptare, pași și jurnal. Un task se lucrează și se livrează pe branch-ul lui dedicat (`AGENTS.md`, `ENGINEERING_RULES.md` §9).

Statusul unui task este `todo`, `in-progress`, `blocked` sau `done`. Un task devine `done` numai după integrarea în baza comună și verificarea criteriilor de acceptare (`ENGINEERING_RULES.md` §10). Prezența unui task aici nu înseamnă că este implementat.

## Ordinea și dependențele

```text
T01 ──> T02 ──> T03 ──> T04 ──> T05 ──> T06
skeleton  identity  crypto   online   offline   replies +
          storage   conn     msg      + history integration
```

| ID | Titlu | Depinde de | Status | Fișier |
| --- | --- | --- | --- | --- |
| T01 | Schelet de proiect (workspace Cargo) | — | done | [`tasks/T01-project-skeleton.md`](tasks/T01-project-skeleton.md) |
| T02 | Identitate utilizator și stocare | T01 | done | [`tasks/T02-user-identity-and-storage.md`](tasks/T02-user-identity-and-storage.md) |
| T03 | Conexiuni criptate (TLS 1.3) | T02 | in-progress | [`tasks/T03-encrypted-connections.md`](tasks/T03-encrypted-connections.md) |
| T04 | Mesagerie online | T02, T03 | todo | [`tasks/T04-online-messaging.md`](tasks/T04-online-messaging.md) |
| T05 | Livrare offline și istoric | T04 | todo | [`tasks/T05-offline-delivery-and-history.md`](tasks/T05-offline-delivery-and-history.md) |
| T06 | Reply-uri și integrare | T05 | todo | [`tasks/T06-replies-and-integration.md`](tasks/T06-replies-and-integration.md) |

## Reguli de lucru

- Înainte de a începe, citește documentele în ordinea din `docs/README.md` și fișierul integral al task-ului.
- Nu începe un task ale cărui dependențe nu sunt `done`, decât pentru pașii strict independenți.
- Fiecare task se livrează separat, pe branch-ul lui (de ex. `feature/t03-encrypted-connections`).
- La final, actualizează statusul aici și jurnalul din fișierul task-ului, în același branch cu implementarea.
