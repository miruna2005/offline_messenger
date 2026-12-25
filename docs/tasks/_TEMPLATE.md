# Txx — Titlul task-ului

- **Status:** todo | in-progress | blocked | done
- **Depinde de:** lista de task-uri (sau „—”)
- **Branch:** `feature/txx-nume-scurt`

## Scop

Ce livrează task-ul, în 2–4 propoziții. Ce NU intră în scope.

## Documente de referință

Deciziile și secțiunile de contract relevante (de ex. `DECISIONS.md` Dxx, `CONTRACTS.md` §y).

## Criterii de acceptare

Liste verificabile. Fiecare criteriu trebuie demonstrabil prin cod și/sau test. Exemplu:

1. ...
2. ...

## Pași de implementare

Pași sugerați, în ordine. Nu sunt obligatorii literal, dar acoperă criteriile.

1. ...
2. ...

## Verificări

Comenzile din `ENGINEERING_RULES.md` §5 care trebuie să treacă, plus orice test specific task-ului.

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## Jurnal

Note de execuție: decizii, blocaje, rezultatele verificărilor. Se completează pe parcurs, în branch-ul task-ului.
