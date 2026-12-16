## Summary

<!-- What does this change do and why? -->

## Related Issue

<!-- Closes #123 -->

## Changes

<!-- Bullet list of the main changes. -->

## Verification

<!-- Commands you ran and their results. -->

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cd web && pnpm lint && pnpm build` (when `web/` changed)

## Checklist

- [ ] Code follows [AGENTS.md](AGENTS.md) and the rules under `agents/`
- [ ] Documentation updated when user-facing behavior changed
- [ ] No secrets, `.env` files, or local artifacts included
