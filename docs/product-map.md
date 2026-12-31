# Yosemite Crew product map

One appointment can involve all four pillars. A family books a visit on mobile, the front desk manages it on the web or desktop, and the care team shares the visit record with the family. A developer with access to that practice can read the appointment details through the API.

The [product overview](../README.md#overview) groups this work into four pillars. The [roadmap categories](../scripts/roadmap/classify.mjs) identify where the work appears. One pillar can span several apps.

## How the pillars connect

```mermaid
flowchart LR
    accTitle: Yosemite Crew product pillars and shared capabilities
    accDescr: Practice operations and clinical workflows share the web and desktop practice system. Families use the mobile app. Developers use the portal and read-only integrations. The applications share records and interfaces. Dotted lines lead to proposals.
    Ops["Practice operations"] --> Practice["Web PMS and Desktop App"]
    Care["Clinical workflows"] --> Practice
    Family["Pet-owner experience"] --> Mobile["Mobile App"]
    Dev["Developer access"] --> Portal["Developer Platform"]
    Practice --> Shared["Shared records and interfaces"]
    Mobile --> Shared
    Portal --> Shared
    Ops -.-> History["Proposed decisions on dated statements"]
    Dev -.-> Draft["Proposed editing and draft tools"]
```

**Available** means the [current build](current-capabilities.md) includes the capability. **Limited** means the feature is a preview or depends on a connection or an import. **Proposed** means the idea or decision has no release commitment.

## What people can use

The existing applications still run these workflows. The Rust column shows candidate replacements and gaps. No application has switched over.

| Pillar               | Capability and dependency                                                                                                                                                                                                                                    | Availability                                      | Rust migration status                                                                                                                                                                                       |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Practice operations  | Staff [book and change visits](../apps/frontend/content/docs/apps/backend/routers/appointment.md), manage rooms and assign [tasks](../apps/frontend/content/docs/apps/backend/routers/task-schedule.fhir.md) in the web and desktop apps.                    | Available                                         | [Availability and booking](../crates/backend/src/availability_api.rs) and [room handling](../crates/backend/src/rooms.rs) have candidate implementations.                                                   |
| Practice operations  | Teams manage [stock](../apps/frontend/content/docs/apps/backend/routers/inventory.md), bill for visits and communicate with clients.                                                                                                                         | Available                                         | [Pricing](../crates/backend/src/pricing.rs) and [statement calculations](../crates/backend/src/statement.rs) cover part of billing. Stock and communications still use the existing apps.                   |
| Practice operations  | Staff open several charts, print and receive updates in the [desktop app](../apps/desktop/README.md).                                                                                                                                                        | Available                                         | [Tabs](../crates/desktop/src/tabs.rs) and [print handling](../crates/desktop/src/startup/printing.rs) still need verification in packaged apps.                                                             |
| Clinical workflows   | Care teams maintain patient records and use [forms](../apps/frontend/content/docs/apps/backend/routers/form.md), templates and consent documents.                                                                                                            | Available                                         | [Questionnaire conversion](../crates/shared/src/questionnaire.rs) covers part of the record workflow. Document and print compatibility remain open.                                                         |
| Clinical workflows   | Teams place [laboratory orders](../apps/frontend/content/docs/apps/backend/routers/lab-order.md) and review results through connected services. Medication lookup uses the [ATCvet vocabulary](guide/atcvet-rollout.md).                                     | Limited by lab connections and vocabulary imports | The existing integrations remain in use.                                                                                                                                                                    |
| Pet-owner experience | In the [mobile app](../apps/mobileAppYC/README.md), families find practices on a map, book visits, message staff, complete tasks and sign consent forms. They can view shared records, prescriptions and discharge instructions.                             | Available through participating practices         | [Companions](../crates/mobile/src/companions.rs), [visits](../crates/mobile/src/appointments.rs) and [forms](../crates/mobile/src/forms.rs) have candidate logic. Device behavior still needs verification. |
| Developer access     | Developers sign in, create and revoke access keys, review usage and billing, consult [API documentation](../apps/frontend/content/docs/apps/backend/index.md) and try requests in the playground.                                                            | Available                                         | [Playground](../crates/web/src/playground.rs), [billing views](../crates/web/src/billing.rs) and [documentation search](../crates/docs-search/src/lib.rs) have candidate implementations.                   |
| Developer access     | Integrations read organisations, usage, appointment lists and individual appointments through the [developer data API](../apps/frontend/content/docs/apps/backend/routers/developer-data.md) or the optional [MCP server](../packages/mcp-server/README.md). | Available for reads                               | The [API](../crates/backend/src/developer_data.rs) and [MCP command](../crates/mcp-server/src/main.rs) still need verification together in the installed product.                                           |
| Developer access     | The [portal](current-capabilities.md) previews websites and plugins and imports intake forms as drafts.                                                                                                                                                      | Limited to previews and drafts                    | The existing portal provides these features.                                                                                                                                                                |

## What is proposed

| Pillar              | Proposal                                                                                                                                                                         | Current behavior                                                                                                                             |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| Practice operations | [Dated invoice history](adr/0006-dated-invoice-history.md) and [dated refunds](adr/0007-dated-receipt-refunds.md) would preserve the amounts that applied at a statement cutoff. | Historical statements depend on the dated records available for the period. The two decision documents still list these changes as proposed. |
| Developer access    | [In-browser assisted editing and draft-only MCP configuration changes](current-capabilities.md#still-proposed) would help developers prepare edits.                              | The portal already supports previews and draft imports. The MCP tools provide reads only.                                                    |
| Developer access    | The proposed editor could use [Yosemite-managed inference access](current-capabilities.md#still-proposed).                                                                       | The [optional runtime package](../packages/agent-runtime/README.md) has no active application route.                                         |

## Shared dependencies and Rust adoption

The roadmap groups shared work under **Platform & Infra**. The [shared data model](adr/0001-postgres-prisma-source-of-truth.md) keeps visits, records and statements connected. The [API reference](../apps/frontend/content/docs/apps/backend/index.md) describes how clients exchange data. The [proposed Rust transition](adr/0008-rust-compatibility.md) calls for the same records, amounts, links, accessible controls and printed output across upgrades and rollback.

The roadmap tracks **Super Admin** separately. **Growth** covers adoption work and **Spike** covers exploration. Neither label promises a release.
