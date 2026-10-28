# Start Here — New Session Checklist

## Required first step before any work

```text
1. Read AGENTS.md
2. Read docs/last-session-notes.md (This file contains all context needed to continue seamlessly from the last session.)
```

---

## Quick reference

| File | Purpose |
|------|---------|
| `AGENTS.md` | Operating principles, skills, task conventions |
| `docs/last-session-notes.md` | Handoff — status, remaining issues, architecture, next steps |

## Frontend checks

```text
npx tsc --noEmit
npm test                 # Vitest pure unit tests (src/**/*.test.ts)
```
