import { Prisma } from "@prisma/client";
import moment from "moment-timezone";
import { z } from "zod";
import { prisma } from "src/config/prisma";
import { roundMoney } from "src/services/finance/pricing";
import { resolvePracticeTimeZone } from "src/services/finance/client-collections";

const DAY_MS = 24 * 60 * 60 * 1000;
const MAX_STATEMENT_ROWS = 10_000;
const INCLUDED_PAYMENT_STATUSES = [
  "SUCCEEDED",
  "PARTIALLY_REFUNDED",
  "REFUNDED",
] as const;
const TERMINAL_INVOICE_STATUSES = new Set(["CANCELLED", "REFUNDED"]);

export type ClientStatementEntry = {
  id: string;
  invoiceId: string;
  occurredAt: string;
  kind:
    | "INVOICE"
    | "PAYMENT"
    | "REFUND"
    | "CREDIT_NOTE"
    | "CREDIT_NOTE_VOID"
    | "RECEIPT"
    | "RECEIPT_REFUND"
    | "CREDIT_ALLOCATION"
    | "CREDIT_ALLOCATION_REFUND"
    | "DEPOSIT";
  direction: "DEBIT" | "CREDIT";
  amount: number;
};

export type ClientStatementAging = {
  current: number;
  days1To30: number;
  days31To60: number;
  days61To90: number;
  days91Plus: number;
  totalOutstanding: number;
};

export type ClientStatementCurrency = {
  currency: string;
  openingBalance: number;
  closingBalance: number;
  entries: ClientStatementEntry[];
  aging: ClientStatementAging;
};

export type ClientStatementSnapshot = {
  version: 1;
  client: {
    id: string;
    firstName: string;
    lastName: string | null;
    email: string;
  };
  period: { start: string; end: string };
  generatedAt: string;
  currencies: ClientStatementCurrency[];
};

type StatementPayment = {
  id: string;
  provider?: string;
  providerPaymentId?: string | null;
  receiptId?: string;
  amount: number;
  currency?: string;
  paidAt: Date | null;
  createdAt: Date;
  refunds: Array<{
    id: string;
    amount: number;
    currency?: string;
    createdAt: Date;
  }>;
};

type StatementDeposit = { id: string; amount: number; occurredAt: Date };

export type StatementReceipt = {
  id: string;
  invoiceId: string;
  currency: string;
  amount: number;
  allocatedAmount: number;
  refundedAmount: number;
  undatedRefundAmount?: number;
  capturedAt: Date;
  refunds: Array<{
    id: string;
    cumulativeAmount: number;
    amount?: number | null;
    currency: string;
    occurredAt: Date;
  }>;
};

export type StatementInvoice = {
  id: string;
  currency: string;
  totalAmount: number;
  depositCollectedAmount: number;
  finalizedAt: Date | null;
  dueAt: Date | null;
  paidAt: Date | null;
  createdAt: Date;
  statementOrganisationId?: string;
  statementParentId?: string;
  // The invoice was marked refunded after the statement period ended.
  refundClosesLater?: boolean;
  payments: StatementPayment[];
  deposits?: StatementDeposit[];
  revisions?: Array<{
    id: bigint;
    totalAmount: number;
    currency: string;
    status: string;
    finalizedAt: Date | null;
    organisationId: string | null;
    parentId: string | null;
    dueAt: Date | null;
    recordedAt: Date;
    baseline: boolean;
  }>;
  creditNotes: Array<{
    id: string;
    amount: number;
    createdAt: Date;
    voidedAt?: Date | null;
  }>;
};

type Revision = NonNullable<StatementInvoice["revisions"]>[number];
const chronological = (a: Revision, b: Revision) =>
  a.recordedAt.getTime() - b.recordedAt.getTime() || Number(a.id - b.id);

const invoiceOwnershipPredicate = (
  invoice: StatementInvoice,
): ((at: Date) => boolean) => {
  if (!invoice.statementOrganisationId || !invoice.statementParentId)
    return () => true;
  const revisions = [...(invoice.revisions ?? [])]
    .sort(chronological)
    .reverse();
  // Activity dated before the first recorded revision (cash received before
  // the invoice was entered, say) belongs to the invoice's first owner.
  const earliest = revisions.at(-1);
  return (at) => {
    const owner =
      revisions.find((revision) => revision.recordedAt <= at) ?? earliest;
    if (!owner) return false;
    return (
      owner.organisationId === (invoice.statementOrganisationId ?? null) &&
      owner.parentId === (invoice.statementParentId ?? null)
    );
  };
};

type Movement = ClientStatementEntry & {
  revisionId?: bigint;
  at: Date;
  currency: string;
  openingOnly: boolean;
  signedAmount: number;
};

type CurrencyAccumulator = {
  currency: string;
  movements: Movement[];
  invoices: Map<string, { dueAt: Date; balance: number }>;
};

const emptyCurrency = (currency: string): CurrencyAccumulator => ({
  currency,
  movements: [],
  invoices: new Map(),
});

export class ClientStatementError extends Error {
  constructor(
    message: string,
    public readonly statusCode: number,
  ) {
    super(message);
    this.name = "ClientStatementError";
  }
}

const compareMovementOrder = (left: Movement, right: Movement): number => {
  if (
    left.invoiceId !== right.invoiceId ||
    left.revisionId === undefined ||
    right.revisionId === undefined ||
    left.revisionId === right.revisionId
  ) {
    return left.id.localeCompare(right.id);
  }
  return left.revisionId < right.revisionId ? -1 : 1;
};

const currencyKey = (currency: string): string => currency.trim().toLowerCase();

const invoiceCurrencyAt = (invoice: StatementInvoice, at: Date): string => {
  const revision = invoice.revisions
    ?.filter((version) => version.recordedAt <= at)
    .sort(chronological)
    .reverse()[0];
  return currencyKey(revision?.currency ?? invoice.currency);
};

const quantize = (currency: string, value: number): number =>
  roundMoney(value, currency);

const add = (currency: string, left: number, right: number): number =>
  quantize(currency, left + right);

const toEntry = (entry: Movement): ClientStatementEntry => ({
  id: entry.id,
  invoiceId: entry.invoiceId,
  occurredAt: entry.occurredAt,
  kind: entry.kind,
  direction: entry.direction,
  amount: entry.amount,
});

const movement = (input: {
  revisionId?: bigint;
  id: string;
  invoiceId: string;
  at: Date;
  kind: ClientStatementEntry["kind"];
  direction: ClientStatementEntry["direction"];
  amount: number;
  currency: string;
  openingOnly?: boolean;
}): Movement => {
  const amount = quantize(input.currency, input.amount);
  return {
    id: input.id,
    revisionId: input.revisionId,
    invoiceId: input.invoiceId,
    occurredAt: input.at.toISOString(),
    kind: input.kind,
    direction: input.direction,
    amount,
    at: input.at,
    currency: currencyKey(input.currency),
    openingOnly: input.openingOnly ?? false,
    signedAmount: input.direction === "DEBIT" ? amount : -amount,
  };
};

const incompleteInvoiceHistory = () =>
  new ClientStatementError(
    "An invoice is missing its dated charge history.",
    409,
  );

const invoiceRevisionsThrough = (
  versions: NonNullable<StatementInvoice["revisions"]>,
  createdAt: Date,
  periodStart: Date,
  periodEnd: Date,
) => {
  const revisions = [...versions].sort(chronological);
  const first = revisions[0];
  if (
    !first ||
    (first.baseline && periodStart < first.recordedAt) ||
    (createdAt <= periodEnd && first.recordedAt > periodEnd)
  ) {
    throw incompleteInvoiceHistory();
  }
  return revisions.filter((revision) => revision.recordedAt <= periodEnd);
};

const fundingThrough = (invoice: StatementInvoice, direct: Movement[]) => {
  const events = invoice.payments.map((payment) => ({
    at: payment.paidAt ?? payment.createdAt,
    currency: currencyKey(payment.currency ?? invoice.currency),
    amount: payment.amount,
  }));
  const paymentIds = new Set(invoice.payments.map((payment) => payment.id));
  for (const deposit of invoice.deposits ?? []) {
    if (!paymentIds.has(deposit.id))
      events.push({
        at: deposit.occurredAt,
        currency: invoiceCurrencyAt(invoice, deposit.occurredAt),
        amount: deposit.amount,
      });
  }
  for (const entry of direct) {
    if (entry.kind === "RECEIPT") events.push(entry);
  }
  for (const note of invoice.creditNotes) {
    const currency = invoiceCurrencyAt(invoice, note.createdAt);
    events.push({ at: note.createdAt, currency, amount: note.amount });
    if (note.voidedAt)
      events.push({ at: note.voidedAt, currency, amount: -note.amount });
  }
  events.sort((a, b) => a.at.getTime() - b.at.getTime());
  const balances = new Map<string, number>();
  let index = 0;
  return (at: Date, currency: string) => {
    while (index < events.length && events[index].at <= at) {
      const event = events[index++];
      balances.set(
        event.currency,
        add(event.currency, balances.get(event.currency) ?? 0, event.amount),
      );
    }
    return balances.get(currency) ?? 0;
  };
};

type ChargeRevision = Revision & { refundId?: string };

// One refunded status can cover multiple refunds with different statement dates.
const chargeRevisions = (
  invoice: StatementInvoice,
  revisions: Revision[],
  periodEnd: Date,
  directEntries: Movement[],
): ChargeRevision[] => {
  const refunds = invoice.payments
    .flatMap((payment) =>
      payment.refunds.map((refund) => ({
        ...refund,
        currency: currencyKey(
          refund.currency ?? payment.currency ?? invoice.currency,
        ),
      })),
    )
    .concat(
      directEntries
        .filter((entry) => entry.kind === "RECEIPT_REFUND")
        .map((entry) => ({
          id: entry.id,
          amount: entry.amount,
          currency: entry.currency,
          createdAt: entry.at,
        })),
    )
    .filter((refund) => refund.createdAt <= periodEnd)
    .sort((a, b) => a.createdAt.getTime() - b.createdAt.getTime());
  if (!refunds.length) return revisions;
  const fundedAt = fundingThrough(invoice, directEntries);
  const totals = new Map<string, number>();
  const result: ChargeRevision[] = [];
  let index = 0;
  const applyRefund = (refund: (typeof refunds)[number]) => {
    totals.set(
      refund.currency,
      add(refund.currency, totals.get(refund.currency) ?? 0, refund.amount),
    );
  };
  // Money returned before the invoice was marked refunded stops being owed on
  // the day it was returned, not on the day the refunded status was recorded.
  const closes = revisions
    .filter((revision) => revision.status === "REFUNDED")
    .map((revision) => revision.recordedAt);
  const early = new Map<string, number>();
  let current: Revision | undefined;
  const lessEarly = (revision: Revision): Revision => {
    const currency = currencyKey(revision.currency);
    const returned = early.get(currency);
    return returned
      ? {
          ...revision,
          totalAmount: Math.max(
            add(currency, revision.totalAmount, -returned),
            0,
          ),
        }
      : revision;
  };
  const returnEarly = (refund: (typeof refunds)[number]) => {
    if (
      !invoice.refundClosesLater &&
      !closes.some((closedAt) => closedAt > refund.createdAt)
    )
      return;
    early.set(
      refund.currency,
      add(refund.currency, early.get(refund.currency) ?? 0, refund.amount),
    );
    // Before the invoice has a charge there is nothing to reduce yet: the
    // returned amount comes off the first charge instead.
    if (current === undefined) return;
    result.push({
      ...lessEarly(current),
      recordedAt: refund.createdAt,
      baseline: false,
      refundId: refund.id,
    });
  };
  for (const [position, revision] of revisions.entries()) {
    while (
      index < refunds.length &&
      refunds[index].createdAt <= revision.recordedAt
    ) {
      const refund = refunds[index++];
      applyRefund(refund);
      returnEarly(refund);
    }
    if (revision.status !== "REFUNDED") {
      result.push(lessEarly(revision));
      current = revision;
      continue;
    }
    early.clear();
    current = undefined;
    const currency = currencyKey(revision.currency);
    // Closing a refunded invoice also releases any balance that was never paid.
    const fundedRevision = {
      ...revision,
      totalAmount: Math.min(
        revision.totalAmount,
        fundedAt(revision.recordedAt, currency),
      ),
    };
    result.push(refundedCharge(fundedRevision, totals.get(currency)));
    const next = revisions[position + 1]?.recordedAt;
    while (
      index < refunds.length &&
      (!next || refunds[index].createdAt < next)
    ) {
      const refund = refunds[index++];
      applyRefund(refund);
      if (refund.currency === currency)
        result.push({
          ...refundedCharge(fundedRevision, totals.get(currency)),
          recordedAt: refund.createdAt,
          baseline: false,
          refundId: refund.id,
        });
    }
  }
  while (index < refunds.length) {
    const refund = refunds[index++];
    applyRefund(refund);
    returnEarly(refund);
  }
  return result;
};

const refundedCharge = (
  revision: Revision,
  refunded: number | undefined,
): Revision => {
  if (refunded === undefined) return revision;
  const remaining = add(
    currencyKey(revision.currency),
    revision.totalAmount,
    -refunded,
  );
  return remaining > 0
    ? { ...revision, totalAmount: remaining, status: "PARTIALLY_REFUNDED" }
    : revision;
};

const isChargeRevision = (revision: Revision) =>
  revision.finalizedAt !== null ||
  revision.baseline ||
  revision.status === "PAID" ||
  revision.status === "PARTIALLY_REFUNDED" ||
  TERMINAL_INVOICE_STATUSES.has(revision.status);

const chargeEntryId = (invoiceId: string, revision: ChargeRevision) =>
  revision.refundId
    ? `invoice:${invoiceId}:refund:${revision.refundId}`
    : `invoice:${invoiceId}:revision:${revision.id}`;

const buildInvoiceCharges = (
  invoice: StatementInvoice,
  belongsAt: (at: Date) => boolean,
  revisions: ChargeRevision[],
): { movements: Movement[]; dueDates: Map<string, Date> } => {
  const currency = currencyKey(invoice.currency);
  const chargedAt = invoice.finalizedAt ?? invoice.createdAt;
  if (!invoice.revisions) {
    return {
      movements: [
        movement({
          id: `invoice:${invoice.id}`,
          invoiceId: invoice.id,
          at: chargedAt,
          kind: "INVOICE",
          direction: "DEBIT",
          amount: invoice.totalAmount,
          currency,
        }),
      ],
      dueDates: new Map([[currency, invoice.dueAt ?? chargedAt]]),
    };
  }
  const movements: Movement[] = [];
  const dueDates = new Map<string, Date>();
  let previousCurrency = currency;
  let previousAmount = 0;
  for (const revision of revisions) {
    if (!isChargeRevision(revision)) continue;
    const nextCurrency = currencyKey(revision.currency);
    if (nextCurrency !== previousCurrency && previousAmount !== 0) {
      movements.push(
        movement({
          id: `invoice:${invoice.id}:revision:${revision.id}:previous`,
          revisionId: revision.id,
          invoiceId: invoice.id,
          at: revision.recordedAt,
          kind: "INVOICE",
          direction: "CREDIT",
          amount: previousAmount,
          currency: previousCurrency,
        }),
      );
      previousAmount = 0;
    }
    const amount =
      TERMINAL_INVOICE_STATUSES.has(revision.status) ||
      !belongsAt(revision.recordedAt)
        ? 0
        : quantize(nextCurrency, revision.totalAmount);
    const difference = add(nextCurrency, amount, -previousAmount);
    if (difference !== 0) {
      movements.push(
        movement({
          id: chargeEntryId(invoice.id, revision),
          revisionId: revision.id,
          invoiceId: invoice.id,
          at: revision.recordedAt,
          kind: "INVOICE",
          direction: difference < 0 ? "CREDIT" : "DEBIT",
          amount: Math.abs(difference),
          currency: nextCurrency,
          openingOnly: revision.baseline,
        }),
      );
    }
    dueDates.set(nextCurrency, revision.dueAt ?? revision.recordedAt);
    previousAmount = amount;
    previousCurrency = nextCurrency;
  }
  return { movements, dueDates };
};

const buildInvoiceMovements = (
  invoice: StatementInvoice,
  periodStart: Date,
  periodEnd: Date,
  directEntries: Movement[],
): { movements: Movement[]; dueDates: Map<string, Date> } => {
  const currency = currencyKey(invoice.currency);
  const belongsAt = invoiceOwnershipPredicate(invoice);
  const revisions = invoice.revisions
    ? chargeRevisions(
        invoice,
        invoiceRevisionsThrough(
          invoice.revisions,
          invoice.createdAt,
          periodStart,
          periodEnd,
        ),
        periodEnd,
        directEntries,
      )
    : [];
  const { movements, dueDates } = buildInvoiceCharges(
    invoice,
    belongsAt,
    revisions,
  );
  const ownedPayments = invoice.payments.filter((payment) =>
    belongsAt(payment.paidAt ?? payment.createdAt),
  );
  for (const payment of ownedPayments) {
    const paymentAt = payment.paidAt ?? payment.createdAt;
    const paymentCurrency = payment.currency ?? currency;
    movements.push(
      movement({
        id: `payment:${payment.id}`,
        invoiceId: invoice.id,
        at: paymentAt,
        kind: "PAYMENT",
        direction: "CREDIT",
        amount: payment.amount,
        currency: paymentCurrency,
      }),
    );
    // A refund reverses the original payer's movement even after reassignment.
    for (const refund of payment.refunds) {
      movements.push(
        movement({
          id: `refund:${refund.id}`,
          invoiceId: invoice.id,
          at: refund.createdAt,
          kind: "REFUND",
          direction: "DEBIT",
          amount: refund.amount,
          currency: refund.currency ?? paymentCurrency,
        }),
      );
    }
  }

  const deposits = invoice.deposits ?? [];
  const recordedTotal = deposits.reduce(
    (total, deposit) => add(currency, total, deposit.amount),
    0,
  );
  if (quantize(currency, invoice.depositCollectedAmount - recordedTotal) > 0) {
    throw incompleteDepositHistory();
  }
  const paymentIds = new Set(invoice.payments.map((payment) => payment.id));
  for (const deposit of deposits.filter(
    (candidate) =>
      !paymentIds.has(candidate.id) && belongsAt(candidate.occurredAt),
  )) {
    movements.push(
      movement({
        id: `payment:${deposit.id}`,
        invoiceId: invoice.id,
        at: deposit.occurredAt,
        kind: "PAYMENT",
        direction: "CREDIT",
        amount: deposit.amount,
        currency: invoiceCurrencyAt(invoice, deposit.occurredAt),
      }),
    );
  }

  const terminalDates = revisions
    .filter((revision) => TERMINAL_INVOICE_STATUSES.has(revision.status))
    .map((revision) => revision.recordedAt)
    .sort((left, right) => left.getTime() - right.getTime());
  for (const note of invoice.creditNotes.filter((candidate) =>
    belongsAt(candidate.createdAt),
  )) {
    const noteCurrency = invoiceCurrencyAt(invoice, note.createdAt);
    movements.push(
      movement({
        id: `credit-note:${note.id}`,
        invoiceId: invoice.id,
        at: note.createdAt,
        kind: "CREDIT_NOTE",
        direction: "CREDIT",
        amount: note.amount,
        currency: noteCurrency,
      }),
    );
    const terminatedAt = terminalDates.find((at) => at >= note.createdAt);
    const reversedAt =
      terminatedAt && (!note.voidedAt || terminatedAt < note.voidedAt)
        ? terminatedAt
        : note.voidedAt;
    if (reversedAt) {
      movements.push(
        movement({
          id: `credit-note-void:${note.id}`,
          invoiceId: invoice.id,
          at: reversedAt,
          kind: "CREDIT_NOTE_VOID",
          direction: "DEBIT",
          amount: note.amount,
          currency: noteCurrency,
        }),
      );
    }
  }

  return {
    movements,
    dueDates,
  };
};

const emptyAging = (): ClientStatementAging => ({
  current: 0,
  days1To30: 0,
  days31To60: 0,
  days61To90: 0,
  days91Plus: 0,
  totalOutstanding: 0,
});

const incompleteReceiptHistory = () =>
  new ClientStatementError(
    "A receipt is missing its dated payment history.",
    409,
  );

const receiptRefundMovements = (receipt: StatementReceipt): Movement[] => {
  const currency = currencyKey(receipt.currency);
  const entries: Movement[] = [];
  let refunded = 0;
  for (const refund of [...receipt.refunds].sort(
    (a, b) =>
      a.occurredAt.getTime() - b.occurredAt.getTime() ||
      a.cumulativeAmount - b.cumulativeAmount,
  )) {
    if (refund.amount == null) continue;
    if (
      currencyKey(refund.currency) !== currency ||
      refund.occurredAt < receipt.capturedAt ||
      !Number.isFinite(refund.amount) ||
      refund.amount <= 0
    )
      throw incompleteReceiptHistory();
    const amount = quantize(currency, refund.amount);
    if (amount > 0)
      entries.push(
        movement({
          id: `receipt-refund:${refund.id}`,
          invoiceId: receipt.invoiceId,
          at: refund.occurredAt,
          kind: "RECEIPT_REFUND",
          direction: "DEBIT",
          amount,
          currency,
        }),
      );
    refunded = add(currency, refunded, amount);
  }
  if (
    refunded > receipt.amount ||
    quantize(currency, refunded) !== quantize(currency, receipt.refundedAmount)
  )
    throw incompleteReceiptHistory();
  return entries;
};

const isDirectlyAllocated = (
  receipt: StatementReceipt,
  paymentCount: number,
): boolean =>
  paymentCount === 0 &&
  quantize(receipt.currency, receipt.allocatedAmount) ===
    quantize(receipt.currency, receipt.amount);

const receiptMovements = (
  receipt: StatementReceipt,
  payments: readonly {
    invoiceId: string;
    currency: string;
    payment: StatementPayment;
  }[],
): Movement[] => {
  const currency = currencyKey(receipt.currency);
  const entries = [
    movement({
      id: `receipt:${receipt.id}`,
      invoiceId: receipt.invoiceId,
      at: receipt.capturedAt,
      kind: "RECEIPT",
      direction: "CREDIT",
      amount: receipt.amount,
      currency,
    }),
    ...receiptRefundMovements(receipt),
  ];
  let allocated = 0;
  for (const { invoiceId, currency: invoiceCurrency, payment } of payments) {
    const at = payment.paidAt ?? payment.createdAt;
    if (
      currencyKey(payment.currency ?? invoiceCurrency) !== currency ||
      at < receipt.capturedAt
    )
      throw incompleteReceiptHistory();
    allocated = add(currency, allocated, payment.amount);
    entries.push(
      movement({
        id: `credit-allocation:${payment.id}`,
        invoiceId,
        at,
        kind: "CREDIT_ALLOCATION",
        direction: "DEBIT",
        amount: payment.amount,
        currency,
      }),
    );
    for (const refund of payment.refunds) {
      if (currencyKey(refund.currency ?? currency) !== currency)
        throw incompleteReceiptHistory();
      entries.push(
        movement({
          id: `credit-allocation-refund:${refund.id}`,
          invoiceId,
          at: refund.createdAt,
          kind: "CREDIT_ALLOCATION_REFUND",
          direction: "CREDIT",
          amount: refund.amount,
          currency,
        }),
      );
    }
  }
  if (
    !isDirectlyAllocated(receipt, payments.length) &&
    allocated !== quantize(currency, receipt.allocatedAmount)
  )
    throw incompleteReceiptHistory();
  return entries;
};

const addAgedBalance = (
  aging: ClientStatementAging,
  currency: string,
  dueAt: Date,
  periodEnd: Date,
  balance: number,
  timeZone: string,
): void => {
  if (balance <= 0) return;
  const days = Math.max(
    0,
    moment
      .tz(periodEnd, timeZone)
      .startOf("day")
      .diff(moment.tz(dueAt, timeZone).startOf("day"), "days"),
  );
  if (days === 0) aging.current = add(currency, aging.current, balance);
  else if (days <= 30)
    aging.days1To30 = add(currency, aging.days1To30, balance);
  else if (days <= 60)
    aging.days31To60 = add(currency, aging.days31To60, balance);
  else if (days <= 90)
    aging.days61To90 = add(currency, aging.days61To90, balance);
  else aging.days91Plus = add(currency, aging.days91Plus, balance);
  aging.totalOutstanding = add(currency, aging.totalOutstanding, balance);
};

type ReceiptSummary = {
  receipt: StatementReceipt;
  entries: Movement[];
  direct: boolean;
};
const indexReceiptPayments = (invoices: readonly StatementInvoice[]) => {
  const receiptPayments = new Map<
    string,
    Array<{ invoiceId: string; currency: string; payment: StatementPayment }>
  >();
  for (const invoice of invoices) {
    for (const payment of invoice.payments) {
      if (!payment.receiptId) continue;
      const payments = receiptPayments.get(payment.receiptId) ?? [];
      payments.push({
        invoiceId: invoice.id,
        currency: invoice.currency,
        payment,
      });
      receiptPayments.set(payment.receiptId, payments);
    }
  }
  return receiptPayments;
};

const prepareReceipts = (input: {
  invoices: readonly StatementInvoice[];
  receipts?: readonly StatementReceipt[];
}) => {
  const summaries: ReceiptSummary[] = [];
  const directEntries = new Map<string, Movement[]>();
  const ownership = new Map(
    input.invoices.map((invoice) => [
      invoice.id,
      invoiceOwnershipPredicate(invoice),
    ]),
  );
  const receiptPayments = indexReceiptPayments(input.invoices);
  for (const receipt of input.receipts ?? []) {
    const belongs = ownership.get(receipt.invoiceId);
    if (belongs && !belongs(receipt.capturedAt)) continue;
    const payments = receiptPayments.get(receipt.id) ?? [];
    const direct = isDirectlyAllocated(receipt, payments.length);
    const entries = receiptMovements(receipt, payments);
    summaries.push({ receipt, entries, direct });
    if (!direct) continue;
    const movements = directEntries.get(receipt.invoiceId) ?? [];
    movements.push(...entries);
    directEntries.set(receipt.invoiceId, movements);
  }
  return { summaries, directEntries };
};

const appendReceiptMovements = (
  summaries: ReceiptSummary[],
  byCurrency: Map<string, CurrencyAccumulator>,
) => {
  for (const { receipt, entries, direct } of summaries) {
    const currency = currencyKey(receipt.currency);
    const bucket = byCurrency.get(currency) ?? emptyCurrency(currency);
    bucket.movements.push(...entries);
    if (direct) {
      const invoice = bucket.invoices.get(receipt.invoiceId);
      if (!invoice) throw incompleteReceiptHistory();
      invoice.balance = Math.max(
        0,
        add(currency, invoice.balance, -receipt.allocatedAmount),
      );
    }
    byCurrency.set(currency, bucket);
  }
};

export const buildClientStatementSnapshot = (input: {
  client: ClientStatementSnapshot["client"];
  periodStart: Date;
  periodEnd: Date;
  generatedAt: Date;
  timeZone?: string;
  invoices: readonly StatementInvoice[];
  receipts?: readonly StatementReceipt[];
}): ClientStatementSnapshot => {
  const byCurrency = new Map<string, CurrencyAccumulator>();
  const { summaries, directEntries } = prepareReceipts(input);
  for (const invoice of input.invoices) {
    const invoiceSummary = buildInvoiceMovements(
      invoice,
      input.periodStart,
      input.periodEnd,
      directEntries.get(invoice.id) ?? [],
    );
    const currencies = new Set([
      ...invoiceSummary.dueDates.keys(),
      ...invoiceSummary.movements.map((entry) => entry.currency),
    ]);
    for (const currency of currencies) {
      const movements = invoiceSummary.movements.filter(
        (entry) => entry.currency === currency,
      );
      const bucket = byCurrency.get(currency) ?? emptyCurrency(currency);
      bucket.movements.push(...movements);
      const balanceAtPeriodEnd = movements
        .filter((entry) => entry.at <= input.periodEnd)
        .reduce(
          (balance, entry) => add(currency, balance, entry.signedAmount),
          0,
        );
      bucket.invoices.set(invoice.id, {
        dueAt: invoiceSummary.dueDates.get(currency) ?? input.periodEnd,
        balance: Math.max(0, balanceAtPeriodEnd),
      });
      byCurrency.set(currency, bucket);
    }
  }

  appendReceiptMovements(summaries, byCurrency);
  const currencies = [...byCurrency.values()]
    .map((bucket): ClientStatementCurrency => {
      const included = bucket.movements
        .filter((entry) => entry.at <= input.periodEnd)
        .sort(
          (left, right) =>
            left.at.getTime() - right.at.getTime() ||
            compareMovementOrder(left, right),
        );
      let openingBalance = 0;
      let closingBalance = 0;
      for (const entry of included) {
        closingBalance = add(
          bucket.currency,
          closingBalance,
          entry.signedAmount,
        );
        if (entry.at < input.periodStart || entry.openingOnly) {
          openingBalance = add(
            bucket.currency,
            openingBalance,
            entry.signedAmount,
          );
        }
      }

      const aging = emptyAging();
      for (const invoice of bucket.invoices.values()) {
        addAgedBalance(
          aging,
          bucket.currency,
          invoice.dueAt,
          input.periodEnd,
          invoice.balance,
          input.timeZone ?? "UTC",
        );
      }

      return {
        currency: bucket.currency,
        openingBalance,
        closingBalance,
        entries: included
          .filter(
            (entry) => entry.at >= input.periodStart && !entry.openingOnly,
          )
          .map(toEntry),
        aging,
      };
    })
    .sort((left, right) => left.currency.localeCompare(right.currency));

  return {
    version: 1,
    client: input.client,
    period: {
      start: input.periodStart.toISOString(),
      end: input.periodEnd.toISOString(),
    },
    generatedAt: input.generatedAt.toISOString(),
    currencies,
  };
};

type StoredStatement = {
  id: string;
  periodStart: Date;
  periodEnd: Date;
  snapshot: Prisma.JsonValue;
  createdAt: Date;
};

export type ClientStatementRecord = {
  id: string;
  createdAt: Date;
  snapshot: ClientStatementSnapshot;
};

const toRecord = (statement: StoredStatement): ClientStatementRecord => ({
  id: statement.id,
  createdAt: statement.createdAt,
  snapshot: statement.snapshot as unknown as ClientStatementSnapshot,
});

const samePeriod = (
  statement: Pick<StoredStatement, "periodStart" | "periodEnd">,
  periodStart: Date,
  periodEnd: Date,
): boolean =>
  statement.periodStart.getTime() === periodStart.getTime() &&
  statement.periodEnd.getTime() === periodEnd.getTime();

const isUniqueConflict = (error: unknown): boolean =>
  (error as { code?: string } | null)?.code === "P2002";

const findIdempotentStatement = (input: {
  organisationId: string;
  parentId: string;
  idempotencyKey: string;
}) =>
  prisma.clientStatement.findUnique({
    where: {
      organisationId_parentId_idempotencyKey: {
        organisationId: input.organisationId,
        parentId: input.parentId,
        idempotencyKey: input.idempotencyKey,
      },
    },
  });

const assertSameRequest = (
  statement: StoredStatement,
  periodStart: Date,
  periodEnd: Date,
): ClientStatementRecord => {
  if (!samePeriod(statement, periodStart, periodEnd)) {
    throw new ClientStatementError(
      "This idempotency key was already used for a different statement period.",
      409,
    );
  }
  return toRecord(statement);
};

const creditNoteVoidDate = (note: {
  status: string;
  metadata: Prisma.JsonValue;
  createdAt: Date;
}): Date | null => {
  if (note.status !== "VOIDED") return null;
  const value =
    note.metadata &&
    typeof note.metadata === "object" &&
    !Array.isArray(note.metadata)
      ? note.metadata.voidedAt
      : null;
  const date =
    typeof value === "string" ? new Date(value) : new Date(Number.NaN);
  if (!Number.isFinite(date.getTime()) || date < note.createdAt) {
    throw new ClientStatementError(
      "A credit note is missing its reversal date.",
      409,
    );
  }
  return date;
};

const incompleteDepositHistory = () =>
  new ClientStatementError(
    "A deposit is missing its dated payment history.",
    409,
  );

const paymentEventSchema = z.object({
  entityId: z.string().min(1),
  occurredAt: z.date(),
  payload: z.object({
    invoiceId: z.string().min(1),
    paymentId: z.string().min(1),
    amount: z.number().positive(),
    currency: z.string().trim().min(1),
    settlementChannel: z.string().nullish(),
    depositAppliedAmount: z.number().nonnegative().optional(),
  }),
});

const loadDepositHistory = async (
  tx: Prisma.TransactionClient,
  organisationId: string,
  invoices: readonly StatementInvoice[],
  rowCount: number,
): Promise<Map<string, StatementDeposit[]>> => {
  const missing = new Map(
    invoices
      .filter((invoice) => invoice.depositCollectedAmount > 0)
      .map((invoice) => [
        invoice.id,
        {
          invoice,
          deposits: new Map<string, StatementDeposit>(),
        },
      ]),
  );
  if (missing.size === 0) return new Map();
  const where: Prisma.FinanceEventWhereInput = {
    organisationId,
    eventType: "PAYMENT_SUCCEEDED",
    entityType: "PAYMENT",
    OR: [...missing.keys()].map((id) => ({
      payload: { path: ["invoiceId"], equals: id },
    })),
  };
  if (
    rowCount + (await tx.financeEvent.count({ where })) >
    MAX_STATEMENT_ROWS
  ) {
    throw new ClientStatementError(
      "This client account exceeds the supported statement size.",
      422,
    );
  }
  const events = await tx.financeEvent.findMany({
    where,
    select: { entityId: true, occurredAt: true, payload: true },
  });
  for (const event of events) {
    const parsed = paymentEventSchema.safeParse(event);
    if (!parsed.success) throw incompleteDepositHistory();
    const { entityId, occurredAt, payload } = parsed.data;
    const amount =
      payload.depositAppliedAmount ??
      (payload.settlementChannel === "DEPOSIT" ? payload.amount : 0);
    if (!amount) continue;
    const account = missing.get(payload.invoiceId);
    if (
      !account ||
      amount > payload.amount ||
      entityId !== payload.paymentId ||
      currencyKey(payload.currency) !==
        invoiceCurrencyAt(account.invoice, occurredAt)
    ) {
      throw incompleteDepositHistory();
    }
    const deposit = { id: entityId, amount, occurredAt };
    const previous = account.deposits.get(entityId);
    if (
      previous &&
      (previous.amount !== deposit.amount ||
        previous.occurredAt.getTime() !== occurredAt.getTime())
    ) {
      throw incompleteDepositHistory();
    }
    account.deposits.set(entityId, deposit);
  }
  return new Map(
    [...missing].map(([id, account]) => [id, [...account.deposits.values()]]),
  );
};

// A reservation released because the invoice was already covered moved no
// money, so it has no payment or date to check.
const movedMoney = (allocation: {
  amount: number;
  paymentId: string | null;
  appliedAt: Date | null;
}) =>
  allocation.amount !== 0 || !!allocation.paymentId || !!allocation.appliedAt;

const matchReceiptPayments = (
  receipts: readonly {
    id: string;
    invoiceId: string | null;
    provider: string;
    paymentRef: string;
  }[],
  invoices: readonly StatementInvoice[],
  allocations: readonly { paymentId: string | null; receiptId: string }[],
) => {
  const matched = new Map<string, string>();
  const receiptIds = new Set(receipts.map((receipt) => receipt.id));
  const references = new Map<string, string[]>();
  for (const receipt of receipts) {
    const key = JSON.stringify([
      receipt.invoiceId,
      receipt.provider,
      receipt.paymentRef,
    ]);
    const ids = references.get(key) ?? [];
    ids.push(receipt.id);
    references.set(key, ids);
  }
  const allocated = new Map<string, string>();
  for (const allocation of allocations) {
    if (allocation.paymentId && receiptIds.has(allocation.receiptId))
      allocated.set(allocation.paymentId, allocation.receiptId);
  }
  const payments = invoices.flatMap((invoice) =>
    invoice.payments.map((payment) => ({ invoiceId: invoice.id, payment })),
  );
  for (const { invoiceId, payment } of payments) {
    const candidates = new Set(
      references.get(
        JSON.stringify([
          invoiceId,
          payment.provider,
          payment.providerPaymentId,
        ]),
      ) ?? [],
    );
    const appliedReceipt = allocated.get(payment.id);
    if (appliedReceipt) candidates.add(appliedReceipt);
    if (candidates.size > 1)
      throw new ClientStatementError(
        "A payment matches more than one receipt.",
        409,
      );
    for (const id of candidates) matched.set(payment.id, id);
  }
  return matched;
};

type StatementPeriodInput = {
  organisationId: string;
  parentId: string;
  periodEnd: Date;
};

// Cash can be dated before its invoice was entered. An invoice entered after
// the period still belongs on the statement when such a payment falls inside
// it and the invoice was first raised for this client.
const loadEarlyPaidInvoices = async (
  tx: Prisma.TransactionClient,
  input: StatementPeriodInput,
) => {
  const early: Prisma.PaymentWhereInput = {
    status: { in: [...INCLUDED_PAYMENT_STATUSES] },
    paidAt: { lte: input.periodEnd },
    invoice: {
      organisationId: input.organisationId,
      createdAt: { gt: input.periodEnd },
    },
  };
  const any = await tx.payment.findMany({
    where: early,
    select: { invoiceId: true },
    take: 1,
  });
  if (any.length === 0) return [];
  // Narrow to this client's own invoices before applying the size limit, so
  // other clients of the same practice never count towards it.
  const owned = await tx.invoiceRevision.findMany({
    where: {
      organisationId: input.organisationId,
      parentId: input.parentId,
      recordedAt: { gt: input.periodEnd },
    },
    select: { invoiceId: true },
    distinct: ["invoiceId"],
    take: MAX_STATEMENT_ROWS,
  });
  if (owned.length >= MAX_STATEMENT_ROWS)
    throw new ClientStatementError(
      "This client account exceeds the supported statement size.",
      422,
    );
  const paid = await tx.payment.findMany({
    where: {
      ...early,
      invoiceId: { in: owned.map(({ invoiceId }) => invoiceId) },
    },
    select: { invoiceId: true },
    distinct: ["invoiceId"],
  });
  if (paid.length === 0) return [];
  const first = await tx.invoiceRevision.findMany({
    where: { invoiceId: { in: paid.map(({ invoiceId }) => invoiceId) } },
    orderBy: { id: "asc" },
    distinct: ["invoiceId"],
  });
  return first.filter(
    (revision) =>
      revision.organisationId === input.organisationId &&
      revision.parentId === input.parentId,
  );
};

const statementInvoiceWhere = (
  input: StatementPeriodInput,
  historicalIds: string[],
  earlyPaidIds: string[],
): Prisma.InvoiceWhereInput => {
  const inPeriod: Prisma.InvoiceWhereInput = {
    OR: [
      { organisationId: input.organisationId, parentId: input.parentId },
      { id: { in: historicalIds } },
    ],
    createdAt: { lte: input.periodEnd },
  };
  return earlyPaidIds.length
    ? { OR: [inPeriod, { id: { in: earlyPaidIds } }] }
    : inPeriod;
};

// Invoices with money returned inside the period that were only marked
// refunded after it ended.
const loadLaterRefundCloses = async (
  tx: Prisma.TransactionClient,
  invoices: readonly {
    id: string;
    payments: readonly { refunds: readonly { createdAt: Date }[] }[];
  }[],
  receiptRefunds: number,
  periodEnd: Date,
): Promise<Set<string>> => {
  const returned = invoices.some((invoice) =>
    invoice.payments.some((payment) =>
      payment.refunds.some((refund) => refund.createdAt <= periodEnd),
    ),
  );
  if (!returned && receiptRefunds === 0) return new Set();
  const closes = await tx.invoiceRevision.findMany({
    where: {
      invoiceId: { in: invoices.map((invoice) => invoice.id) },
      status: "REFUNDED",
      recordedAt: { gt: periodEnd },
    },
    select: { invoiceId: true, status: true, recordedAt: true },
    distinct: ["invoiceId"],
  });
  return new Set(
    closes
      .filter(
        (revision) =>
          revision.status === "REFUNDED" && revision.recordedAt > periodEnd,
      )
      .map((revision) => revision.invoiceId),
  );
};

export const ClientStatementService = {
  async generate(input: {
    organisationId: string;
    parentId: string;
    generatedById: string;
    idempotencyKey: string;
    periodStart: Date;
    periodEnd: Date;
    now?: Date;
  }): Promise<ClientStatementRecord> {
    const now = input.now ?? new Date();
    if (
      !Number.isFinite(input.periodStart.getTime()) ||
      !Number.isFinite(input.periodEnd.getTime())
    ) {
      throw new ClientStatementError(
        "Statement period must contain valid dates.",
        400,
      );
    }
    if (input.periodStart >= input.periodEnd) {
      throw new ClientStatementError(
        "Statement period start must be before its end.",
        400,
      );
    }
    if (input.periodEnd > now) {
      throw new ClientStatementError(
        "Statement period cannot end in the future.",
        400,
      );
    }
    if (
      input.periodEnd.getTime() - input.periodStart.getTime() >
      366 * DAY_MS
    ) {
      throw new ClientStatementError(
        "Statement period must be 366 days or less.",
        400,
      );
    }

    const existing = await findIdempotentStatement(input);
    if (existing) {
      return assertSameRequest(existing, input.periodStart, input.periodEnd);
    }

    const account = await prisma.$transaction(
      async (tx) => {
        const ownershipWhere: Prisma.InvoiceRevisionWhereInput = {
          organisationId: input.organisationId,
          parentId: input.parentId,
          recordedAt: { lte: input.periodEnd },
        };
        if (
          (await tx.invoiceRevision.count({ where: ownershipWhere })) >=
          MAX_STATEMENT_ROWS
        ) {
          throw new ClientStatementError(
            "This client account exceeds the supported statement size.",
            422,
          );
        }
        const historicalInvoices = await tx.invoiceRevision.findMany({
          where: ownershipWhere,
          select: { invoiceId: true },
          distinct: ["invoiceId"],
          take: MAX_STATEMENT_ROWS,
        });
        const earlyPaid = await loadEarlyPaidInvoices(tx, input);
        const where = statementInvoiceWhere(
          input,
          historicalInvoices.map(({ invoiceId }) => invoiceId),
          earlyPaid.map(({ invoiceId }) => invoiceId),
        );
        const paymentWhere: Prisma.PaymentWhereInput = {
          invoice: where,
          status: { in: [...INCLUDED_PAYMENT_STATUSES] },
        };
        const rowCounts = await Promise.all([
          tx.invoice.count({ where }),
          tx.payment.count({ where: paymentWhere }),
          tx.refund.count({
            where: { payment: paymentWhere, status: "SUCCEEDED" },
          }),
          tx.creditNote.count({
            where: { invoice: where, status: { in: ["ISSUED", "VOIDED"] } },
          }),
        ]);
        if (
          rowCounts.reduce((total, count) => total + count, 0) >
          MAX_STATEMENT_ROWS
        ) {
          throw new ClientStatementError(
            "This client account exceeds the supported statement size.",
            422,
          );
        }
        const rows = await tx.invoice.findMany({
          where,
          select: {
            id: true,
            currency: true,
            totalAmount: true,
            depositCollectedAmount: true,
            finalizedAt: true,
            dueAt: true,
            paidAt: true,
            createdAt: true,
            payments: {
              where: { status: { in: [...INCLUDED_PAYMENT_STATUSES] } },
              select: {
                id: true,
                provider: true,
                providerPaymentId: true,
                amount: true,
                currency: true,
                paidAt: true,
                createdAt: true,
                refunds: {
                  where: { status: "SUCCEEDED" },
                  select: {
                    id: true,
                    amount: true,
                    currency: true,
                    createdAt: true,
                  },
                },
              },
            },
            creditNotes: {
              where: { status: { in: ["ISSUED", "VOIDED"] } },
              select: {
                id: true,
                amount: true,
                createdAt: true,
                status: true,
                metadata: true,
              },
            },
          },
        });
        const revisionWhere: Prisma.InvoiceRevisionWhereInput = {
          invoiceId: {
            in: [
              ...new Set([
                ...rows.map((row) => row.id),
                ...historicalInvoices.map((row) => row.invoiceId),
              ]),
            ],
          },
          recordedAt: { lte: input.periodEnd },
        };
        let rowCount =
          rowCounts.reduce((total, count) => total + count, 0) +
          (await tx.invoiceRevision.count({ where: revisionWhere }));
        if (rowCount > MAX_STATEMENT_ROWS) {
          throw new ClientStatementError(
            "This client account exceeds the supported statement size.",
            422,
          );
        }
        const history = [
          ...(await tx.invoiceRevision.findMany({
            where: revisionWhere,
            orderBy: { id: "desc" },
          })),
          ...earlyPaid,
        ];
        const revisions = new Map<string, typeof history>();
        for (const revision of history) {
          const versions = revisions.get(revision.invoiceId) ?? [];
          versions.push(revision);
          revisions.set(revision.invoiceId, versions);
        }
        const currentIds = new Set(rows.map((row) => row.id));
        for (const [id, versions] of revisions) {
          versions.sort((a, b) => chronological(b, a));
          if (currentIds.has(id)) continue;
          const latest = versions[0];
          rows.push({
            id,
            currency: latest.currency,
            totalAmount: latest.totalAmount,
            finalizedAt: latest.finalizedAt,
            dueAt: latest.dueAt,
            createdAt: versions[versions.length - 1].recordedAt,
            paidAt: null,
            depositCollectedAmount: 0,
            payments: [],
            creditNotes: [],
          });
        }
        const allocationWhere: Prisma.ProviderReceiptAllocationWhereInput = {
          receipt: { organisationId: input.organisationId },
          invoiceId: { in: rows.map((invoice) => invoice.id) },
        };
        const receiptWhere: Prisma.ProviderReceiptWhereInput = {
          organisationId: input.organisationId,
          invoiceId: { in: rows.map((invoice) => invoice.id) },
          capturedAt: { lte: input.periodEnd },
        };
        rowCount +=
          (await tx.providerReceiptAllocation.count({
            where: allocationWhere,
          })) + (await tx.providerReceipt.count({ where: receiptWhere }));
        if (rowCount > MAX_STATEMENT_ROWS) {
          throw new ClientStatementError(
            "This client account exceeds the supported statement size.",
            422,
          );
        }
        const receiptRows = await tx.providerReceipt.findMany({
          where: receiptWhere,
          select: {
            id: true,
            invoiceId: true,
            provider: true,
            paymentRef: true,
            amount: true,
            currency: true,
            capturedAt: true,
            allocatedAmount: true,
            refundedAmount: true,
            undatedRefundAmount: true,
          },
        });
        const refundWhere = {
          receiptId: { in: receiptRows.map((receipt) => receipt.id) },
        };
        rowCount += await tx.providerReceiptRefund.count({
          where: refundWhere,
        });
        if (rowCount > MAX_STATEMENT_ROWS)
          throw new ClientStatementError(
            "This client account exceeds the supported statement size.",
            422,
          );
        const receiptRefunds = await tx.providerReceiptRefund.findMany({
          where: refundWhere,
        });
        const deposits = await loadDepositHistory(
          tx,
          input.organisationId,
          rows.map((invoice) => ({
            ...invoice,
            revisions: revisions.get(invoice.id),
          })),
          rowCount,
        );
        const allocations = await tx.providerReceiptAllocation.findMany({
          where: allocationWhere,
          select: {
            paymentId: true,
            receiptId: true,
            invoiceId: true,
            amount: true,
            appliedAt: true,
          },
        });
        const appliedPayments = new Map<string, Date>();
        const invoicePayments = new Map(
          rows.flatMap((invoice) =>
            invoice.payments.map(
              (payment) =>
                [JSON.stringify([invoice.id, payment.id]), payment] as const,
            ),
          ),
        );
        for (const allocation of allocations.filter(movedMoney)) {
          const payment = invoicePayments.get(
            JSON.stringify([allocation.invoiceId, allocation.paymentId]),
          );
          if (
            !payment ||
            !allocation.appliedAt ||
            allocation.amount !== payment.amount ||
            appliedPayments.has(payment.id)
          ) {
            throw new ClientStatementError(
              "A payment is missing its dated allocation history.",
              409,
            );
          }
          appliedPayments.set(payment.id, allocation.appliedAt);
        }
        const paymentReceipts = matchReceiptPayments(
          receiptRows,
          rows,
          allocations,
        );
        const laterCloses = await loadLaterRefundCloses(
          tx,
          rows,
          receiptRefunds.length,
          input.periodEnd,
        );
        const invoices = rows.map((invoice) => ({
          ...invoice,
          statementOrganisationId: input.organisationId,
          statementParentId: input.parentId,
          refundClosesLater: laterCloses.has(invoice.id),
          payments: invoice.payments.map((payment) => ({
            ...payment,
            paidAt: appliedPayments.get(payment.id) ?? payment.paidAt,
            receiptId: paymentReceipts.get(payment.id),
          })),
          deposits: deposits.get(invoice.id),
          revisions: revisions.get(invoice.id) ?? [],
        }));
        const refundsByReceipt = new Map<string, typeof receiptRefunds>();
        for (const refund of receiptRefunds) {
          const refunds = refundsByReceipt.get(refund.receiptId) ?? [];
          refunds.push(refund);
          refundsByReceipt.set(refund.receiptId, refunds);
        }
        const receipts = receiptRows.map((receipt) => {
          if (!receipt.invoiceId) throw incompleteReceiptHistory();
          return {
            ...receipt,
            invoiceId: receipt.invoiceId,
            refunds: refundsByReceipt.get(receipt.id) ?? [],
          };
        });
        const captures = new Map<string, Date[]>();
        for (const receipt of receipts) {
          const dates = captures.get(receipt.invoiceId) ?? [];
          dates.push(receipt.capturedAt);
          captures.set(receipt.invoiceId, dates);
        }
        const eligible = invoices.filter((invoice) => {
          const versions = revisions.get(invoice.id) ?? [];
          if (versions.length === 0) return true;
          const belongs = invoiceOwnershipPredicate(invoice);
          if (
            invoice.payments.some((payment) =>
              belongs(payment.paidAt ?? payment.createdAt),
            ) ||
            (captures.get(invoice.id) ?? []).some(belongs)
          )
            return true;
          const ownedAtStart = versions.find(
            (revision) => revision.recordedAt <= input.periodStart,
          );
          return (
            (ownedAtStart?.organisationId === input.organisationId &&
              ownedAtStart.parentId === input.parentId) ||
            versions.some(
              (revision) =>
                revision.recordedAt >= input.periodStart &&
                revision.recordedAt <= input.periodEnd &&
                revision.organisationId === input.organisationId &&
                revision.parentId === input.parentId,
            )
          );
        });
        const ids = new Set(eligible.map((row) => row.id));
        return {
          invoices: eligible,
          receipts: receipts.filter((receipt) => ids.has(receipt.invoiceId)),
        };
      },
      {
        isolationLevel: Prisma.TransactionIsolationLevel.RepeatableRead,
        timeout: 10_000,
      },
    );
    if (account.invoices.length === 0) {
      throw new ClientStatementError("Client account not found.", 404);
    }

    const client = await prisma.parent.findUnique({
      where: { id: input.parentId },
      select: { id: true, firstName: true, lastName: true, email: true },
    });
    if (!client) {
      throw new ClientStatementError("Client account not found.", 404);
    }

    const snapshot = buildClientStatementSnapshot({
      client,
      periodStart: input.periodStart,
      periodEnd: input.periodEnd,
      generatedAt: now,
      timeZone: await resolvePracticeTimeZone(input.organisationId),
      receipts: account.receipts,
      invoices: account.invoices.map((invoice) => ({
        ...invoice,
        creditNotes: invoice.creditNotes.map((note) => ({
          ...note,
          voidedAt: creditNoteVoidDate(note),
        })),
      })),
    });

    try {
      const created = await prisma.clientStatement.create({
        data: {
          organisationId: input.organisationId,
          parentId: input.parentId,
          generatedById: input.generatedById,
          idempotencyKey: input.idempotencyKey,
          periodStart: input.periodStart,
          periodEnd: input.periodEnd,
          snapshot,
        },
      });
      return toRecord(created);
    } catch (error) {
      if (!isUniqueConflict(error)) throw error;
      const raced = await findIdempotentStatement(input);
      if (!raced) throw error;
      return assertSameRequest(raced, input.periodStart, input.periodEnd);
    }
  },

  async getById(input: {
    organisationId: string;
    parentId: string;
    statementId: string;
  }): Promise<ClientStatementRecord | null> {
    const statement = await prisma.clientStatement.findFirst({
      where: {
        id: input.statementId,
        organisationId: input.organisationId,
        parentId: input.parentId,
      },
    });
    return statement ? toRecord(statement) : null;
  },
};
