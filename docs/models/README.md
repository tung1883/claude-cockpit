# Models

Models of processes whose steps can interleave or fail, written in
[Quint](https://quint-lang.org). A model is not the code: it is checked against
what the code is believed to do, so it needs updating when that changes.

| Model | What it checks |
|---|---|
| `handoff.qnt` | Handing a session to another account, with two hand-offs at once and any step failing: nothing the account held before is lost, a session that is there is whole, and failed hand-offs leave no trace |

In the desktop app: Processes, the page that names the model, the Model tab,
**Check model**. A page names a model in a comment:

```
<!-- cockpit:model docs/models/handoff.qnt main=locked invariant=safe -->
```

From a terminal, to check every reachable state (needs Node and Java 17 or
newer; Quint keeps its checker in `~/.quint`):

```
npx @informalsystems/quint@0.33.1 verify --backend=tlc --main=locked --invariant=safe docs/models/handoff.qnt
```

`--main=unlocked` checks the hand-off as it was before the lock, and finds the
fault the lock fixes. `quint run` instead of `verify` tries random runs, with
Node alone.
