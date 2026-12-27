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

### What counts as a verified result

List the required checks for each application and platform before running them. For each check, record the source and tested revisions, the package or source tree digest, the platform, the expected result, the observed result and the number of cases or files examined. Keep a link to the result. A missing result, a failed or cancelled run, an unexpected skip or a count of zero leaves the check open. Record a specific reason for any case that does not apply.

| Surface                               | Evidence to keep separately                                                                                                                                                   |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Practice website and developer portal | Compare rendered pages, keyboard and screen reader behavior, form errors and loading states in supported browsers.                                                            |
| Documentation                         | Open the published pages from direct links and compare search results, anchors and navigation.                                                                                |
| API, background work and MCP          | Exercise the packaged service and client together. Compare responses, ordering, repeated requests and the resulting records.                                                  |
| Records and attachments               | Exercise a fresh installation and an upgrade from an earlier version. Restore a backup and reopen the same records with both versions.                                        |
| iOS and Android                       | Record simulator or emulator checks separately from physical device checks. Verify each distributed build after installation and upgrade, including offline use and recovery. |
| Desktop                               | Test the installed package on each supported operating system. Reopen pending work after an update, an interrupted update and a rollback.                                     |
| Shared packages and commands          | Install the published format in a clean project. Compare the output, error messages and exit status using the same inputs.                                                    |

A summary cannot stand in for the individual platform results. Keep the existing checks until the Rust checks for that application are required and both have run on the same revision. Passing these checks does not authorize distribution. Carry the tested package forward and verify its identity again after signing or repackaging.

## Consequences

### Benefits

Each behavior can be checked against the same examples across platforms. The previous application remains available while its replacement is evaluated.

### Trade-offs

Both implementations and their tests must stay current during the transition. A replacement needs the existing workflow, accessibility, visual and performance checks before adoption. Verify upgrades and recovery with mixed versions before retiring the previous implementation.

## Alternatives considered

Replacing all applications at once would make it difficult to isolate a discrepancy or restore a single affected application. Keeping separate implementations of shared rules would allow the clients to drift apart.
