# 0008. Preserve application behavior during the Rust transition

**Status:** Proposed
**Date:** 2026-12-26

## Context

A practice can book an appointment on the web, open it on a desktop and share an update with a companion's family on mobile. Users can run different versions at the same time. Existing records, exported documents, links and integrations must work throughout an upgrade and after a rollback.

## Decision

Move one observable behavior at a time into a shared Rust workspace. Compare each replacement with the current implementation on the same synthetic examples before switching any caller.

| Surface                                        | Compatibility evidence before adoption                                                                                                      |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Shared types, clinical resources and utilities | Round trips preserve optional values, dates, units, identifiers, document layout and historical totals.                                     |
| Services, background work and integrations     | Existing clients receive the same responses. Repeated deliveries have the same effect. Older versions can still read new records.           |
| Web and developer documentation                | Server-rendered pages, links, search order, keyboard navigation and responsive layouts match in both themes.                                |
| Mobile                                         | Installed apps retain saved state. Navigation, notifications, accessibility, offline use and return from background work on both platforms. |
| Desktop                                        | Windows, tabs, printed documents and pending offline work survive restart, upgrade and rollback.                                            |
| Command-line tools and published packages      | Existing commands, arguments, result formats, errors and installation methods remain usable.                                                |

Rust owns application decisions. Keep browser bindings, operating system entry points and third-party interfaces narrow and review each remaining dependency explicitly. Test the packaged applications as well as their shared libraries.

### Acceptance scenarios

Run the same scenarios with the current release, its replacement and a mix of both versions. Record the expected result and the result observed on each platform.

- Use two practices and staff with different duties. Compare the records and actions available to each person after signing in, switching practices, returning after a session expires and signing out. Each person must see only the work available to them in the selected practice.
- Create, edit and cancel an appointment. Compare the activity history, including who made each change, which practice it belongs to and when it occurred.
- Retry a payment and a partial refund. Each takes effect once. Compare receipts, open balances and statements dated before and after each event. Reopening an earlier statement must preserve its original totals.
- Upgrade a copy of existing records, add a record with each version and restore the earlier application. Both versions must be able to open the records with their attachments, dates, amounts and relationships intact.
- Install and update signed mobile and desktop packages through each supported distribution channel in a test environment. Disconnect, make a supported offline change, restart and reconnect. Verify that pending changes survive the update and appear exactly once after reconnecting.

Keep all existing release requirements in force throughout the transition. A replacement must provide equivalent evidence for every check that applies to the current implementation.

## Consequences

### Benefits

Each behavior can be checked against the same examples across platforms. The previous application remains available while its replacement is evaluated.

### Trade-offs

Both implementations and their tests must stay current during the transition. A replacement needs the existing workflow, accessibility, visual and performance checks before adoption. Verify upgrades and recovery with mixed versions before retiring the previous implementation.

## Alternatives considered

Replacing all applications at once would make it difficult to isolate a discrepancy or restore a single affected application. Keeping separate implementations of shared rules would allow the clients to drift apart.
