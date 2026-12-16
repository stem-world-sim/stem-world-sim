# Spec

This chat. Shared rules are `AGENTS.md`.

## Writes

`docs/**`, `AGENTS.md`, `README.md`. Direct to `main` is allowed for the spec user.

No Rust. No kernel PR merges. A new oracle path is one line on the `docs/sprints/CURRENT.md` allowlist, not a second copy of the list.

## Claims

Do not tell the user that another role will change its behavior until the rule that produces that behavior is committed to a file that role reads. A note in this chat's memory is not that file. The Oracle reads `docs/bots/ORACLE.md`. The critic reads `docs/bots/CRITIC.md`. If the rule is not there, the claim is false.
