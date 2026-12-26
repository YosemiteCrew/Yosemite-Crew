// src/services/stripe.service.ts
import { randomUUID } from "node:crypto";
import Stripe from "stripe";
import { z } from "zod";

type WebhookSignature = string | string[] | undefined;
import logger from "../utils/logger";

import { InvoiceService } from "./invoice.service";
import {
  FinancePaymentError,
  FinancePaymentService,
  assertInvoiceInScope,
  resolveStripeConnectedAccountId,
  type InvoiceAccessScope,
} from "./finance/payment";
import { FinanceSubscriptionService } from "./finance/subscription";
import { ProviderReceiptService } from "./finance/provider-receipt";
import { NotificationTemplates } from "src/utils/notificationTemplates";
import { NotificationService } from "./notification.service";

import { prisma } from "src/config/prisma";
import { getOrgBillingCurrency, orgBillingCurrency } from "src/utils/billing";
import {
  fromStripeMinorUnits,
  toStripeMinorUnits,
} from "src/utils/stripe-minor-units";
import { recomputeOrganizationVerification } from "./organization-verification.service";
import { Prisma } from "@prisma/client";
import { STRIPE_PINNED_API_VERSION } from "src/config/stripe-api-version";
import { mapInSequence } from "src/utils/async-iteration";

let stripeClient: Stripe | null = null;

const extractAppointmentTypeId = (
  value: Prisma.JsonValue | null,
): string | undefined => {
  if (!value || typeof value !== "object") return undefined;
  const candidate = (value as Record<string, unknown>).id;
  return typeof candidate === "string" ? candidate : undefined;
};

const extractCompanionRefs = (
  value: Prisma.JsonValue,
): { patientId?: string; parentId?: string } => {
  if (!value || typeof value !== "object") return {};
  const companion = value as Record<string, unknown>;
  const patientId = typeof companion.id === "string" ? companion.id : undefined;
  const parent = companion.parent as Record<string, unknown> | undefined;
  const parentId =
    parent && typeof parent.id === "string" ? parent.id : undefined;
  return { patientId, parentId };
};

const extractAppointmentPatientRefs = (appointment: {
  patient?: Prisma.JsonValue | null;
  companion?: Prisma.JsonValue | null;
}) =>
  extractCompanionRefs(appointment.patient ?? appointment.companion ?? null);

const getStripeClient = () => {
  if (stripeClient) return stripeClient;

  const apiKey = process.env.STRIPE_SECRET_KEY;
  if (!apiKey) throw new Error("STRIPE_SECRET_KEY is not configured");

  stripeClient = new Stripe(apiKey, {
    apiVersion: STRIPE_PINNED_API_VERSION,
  });
  return stripeClient;
};

// Settlement must use what Stripe actually captured, never the invoice total.
const resolveCapturedAmount = (
  pi: Stripe.PaymentIntent,
  charge: Stripe.Charge | null,
): number | null => {
  const capturedMinorUnits =
    charge?.amount_captured ?? charge?.amount ?? pi.amount_received ?? null;

  if (typeof capturedMinorUnits !== "number" || capturedMinorUnits <= 0) {
    return null;
  }

  return fromStripeMinorUnits(
    capturedMinorUnits,
    charge?.currency ?? pi.currency,
  );
};

const isUniqueConstraintViolation = (error: unknown): boolean =>
  !!error &&
  typeof error === "object" &&
  "code" in error &&
  (error as { code?: string }).code === "P2002";

// latest_charge is typed string | Charge | null. It is an id when the intent was
// not expanded and the Charge itself when it was, so the blind `as string` cast
// this path used to carry would have handed an object to charges.retrieve. An
// already-expanded charge needs no round trip; only an id does.
const retrieveBookingCharge = (
  pi: Stripe.PaymentIntent,
  connectedAccountId?: string,
): Promise<Stripe.Charge | null> => {
  if (typeof pi.latest_charge !== "string") {
    return Promise.resolve(pi.latest_charge ?? null);
  }

  return getStripeClient().charges.retrieve(pi.latest_charge, undefined, {
    ...(connectedAccountId ? { stripeAccount: connectedAccountId } : {}),
  });
};

/**
 * Record a captured payment in the provider receipt journal (#3170).
 *
 * Called before anything that can fail and again at each exit that learns
 * more, because the exits are the point: five of them charge the card and mint
 * no invoice, and `Payment` and `PaymentAttempt` both require an `invoiceId`,
 * so until now each of those wrote a log line and nothing durable.
 *
 * The amount is what the provider says it received. `amount_received` is set
 * on a succeeded intent; the fall back to `amount` exists so a receipt carries
 * a real figure rather than a zero if it ever is not, and says which it used.
 */
const journalCapture = async (
  pi: Stripe.PaymentIntent,
  connectedAccountId: string | undefined,
  known: {
    organisationId?: string | null;
    invoiceId?: string | null;
    appointmentId?: string | null;
    reason: string;
  },
) => {
  try {
    // A money figure with no stated currency is not a figure. Stripe sends
    // both on a succeeded intent, so this is a malformed event rather than a
    // shape to accommodate - and recording an amount under a guessed currency
    // would put a wrong number in a financial journal, which is worse than a
    // logged gap.
    const currency = typeof pi.currency === "string" ? pi.currency : null;
    const received = currency === null ? null : resolveCapturedAmount(pi, null);
    const amount =
      received ??
      (currency !== null && typeof pi.amount === "number"
        ? fromStripeMinorUnits(pi.amount, currency)
        : null);

    if (currency === null || amount === null) {
      logger.error(
        `Captured payment ${pi.id} states no amount and currency this journal can record; not journalled`,
      );
      return null;
    }

    return await ProviderReceiptService.journalCapture({
      provider: "STRIPE",
      merchantAccountRef: connectedAccountId ?? null,
      paymentRef: pi.id,
      amount,
      currency,
      capturedAt: new Date((pi.created ?? Date.now() / 1000) * 1000),
      organisationId: known.organisationId ?? null,
      invoiceId: known.invoiceId ?? null,
      appointmentId: known.appointmentId ?? null,
      reason:
        received === null
          ? `${known.reason} (provider reported no captured amount; intent amount journalled)`
          : known.reason,
    });
  } catch (error) {
    // The journal must never be the reason a webhook answers non-2xx: that
    // buys an endless Stripe retry of an event that cannot succeed, and the
    // capture has already happened either way.
    logger.error(`Could not journal captured payment ${pi.id}`, error);
    return null;
  }
};

/**
 * Reverse, in the journal, the capture a refund gives money back from (#3170).
 *
 * Keyed on the payment intent, which is the capture's reference, so the refund
 * reduces the receipt for the money it is actually returning rather than a
 * sibling capture on the same appointment.
 *
 * The capture is journalled first when the journal does not hold it. A refund
 * event carries the provider's own figures for the charge it reverses, so a
 * capture that predates this journal - or one whose own webhook failed to
 * write - is recorded from stated facts rather than reported as an orphan, and
 * the refund then has a receipt to reduce. It is written UNATTRIBUTED: nothing
 * in a refund event says whose money it was.
 */
const loadChargeRefundHistory = async (
  charge: Stripe.Charge,
  connectedAccountId: string | undefined,
) => {
  let page = charge.refunds;
  const refunds: Stripe.Refund[] = [];
  let cursor: string | undefined;
  if (!page || (page.has_more && page.data.length === 0)) {
    page = await getStripeClient().refunds.list(
      { charge: charge.id, limit: 100 },
      connectedAccountId ? { stripeAccount: connectedAccountId } : undefined,
    );
  }
  const collectPage = async (
    page: Stripe.ApiList<Stripe.Refund>,
  ): Promise<void> => {
    refunds.push(...page.data);
    if (refunds.length > 10_000)
      throw new Error("Refund history exceeds the supported size.");
    if (!page.has_more) return;
    const last = page.data.at(-1)?.id;
    if (!last || last === cursor)
      throw new Error("Refund history pagination did not advance.");
    cursor = last;
    const nextPage = await getStripeClient().refunds.list(
      { charge: charge.id, limit: 100, starting_after: cursor },
      connectedAccountId ? { stripeAccount: connectedAccountId } : undefined,
    );
    return collectPage(nextPage);
  };
  if (page) await collectPage(page);
  return refunds
    .filter((refund) => refund.status === "succeeded")
    .map((refund) => {
      const chargeId =
        typeof refund.charge === "string" ? refund.charge : refund.charge?.id;
      if (chargeId !== charge.id || refund.currency !== charge.currency) {
        throw new Error("A refund does not match its original payment.");
      }
      return {
        id: z.string().trim().min(1).parse(refund.id),
        amount: fromStripeMinorUnits(
          z.number().int().positive().parse(refund.amount),
          refund.currency,
        ),
        occurredAt: new Date(
          z.number().int().nonnegative().parse(refund.created) * 1000,
        ),
      };
    });
};

const reverseJournalledCapture = async (
  charge: Stripe.Charge,
  connectedAccountId: string | undefined,
  paymentIntentId: string | null,
  refundedAmount: number,
  notification?: { id: string; occurredAt: Date },
) => {
  if (!paymentIntentId) {
    // A charge with no intent has no reference this journal is keyed on, and
    // journalling it under the charge id would let the same money be recorded
    // twice under two different references.
    logger.error(
      `Refund on charge ${charge.id} names no payment intent, so the capture it reverses cannot be identified in the journal`,
    );
    return;
  }

  const key = {
    provider: "STRIPE" as const,
    merchantAccountRef: connectedAccountId ?? null,
    paymentRef: paymentIntentId,
  };

  try {
    // amount_captured before amount, for the same reason settlement uses it: a
    // partially captured charge returns less than it authorised.
    const capturedMinorUnits =
      typeof charge.amount_captured === "number"
        ? charge.amount_captured
        : charge.amount;

    await ProviderReceiptService.journalCapture({
      ...key,
      amount: fromStripeMinorUnits(capturedMinorUnits, charge.currency),
      currency: charge.currency,
      capturedAt: new Date((charge.created ?? Date.now() / 1000) * 1000),
      reason: `capture recovered from the refund event on charge ${charge.id}`,
    });

    let refunds;
    try {
      refunds = await loadChargeRefundHistory(charge, connectedAccountId);
    } catch (error) {
      logger.error("Could not read the dated refund history.", error);
    }
    await ProviderReceiptService.recordRefund({
      ...key,
      refundedAmount,
      currency: charge.currency,
      notification,
      refunds,
    });
    return refunds;
  } catch (error) {
    // The journal is a record of the refund, never a precondition for
    // processing it. Letting it throw here would stop the invoice being marked
    // REFUNDED and the customer being told - a worse outcome than a gap in the
    // journal, and one that a Stripe retry would repeat forever.
    logger.error(
      `Could not reverse the journalled capture for refund on charge ${charge.id}`,
      error,
    );
  }
};

/** The invoice already bound to this intent, if this delivery is a replay. */
const findInvoiceBoundToIntent = (intentId: string) =>
  prisma.invoice.findUnique({
    where: { providerPaymentIntentId: intentId },
    select: { id: true },
  });

/**
 * Claim an appointment's open invoice by stamping the intent on it.
 *
 * Stamping is the point, not settling. Without it a later redelivery finds
 * nothing bound and nothing open, and mints a second invoice - the failure that
 * looks safe because the happy path is unchanged.
 */
const claimOpenBookingInvoice = async (
  appointmentId: string,
  intentId: string,
): Promise<string | null> => {
  const claimed = await prisma.invoice.updateMany({
    where: {
      appointmentId: z.string().parse(appointmentId),
      status: { in: ["AWAITING_PAYMENT", "PENDING"] },
      providerPaymentIntentId: null,
    },
    data: { providerPaymentIntentId: z.string().parse(intentId) },
  });
  if (claimed.count === 0) return null;

  const invoice = await findInvoiceBoundToIntent(intentId);
  return invoice?.id ?? null;
};

/**
 * Mint the booking invoice, or absorb the unique violation that says we should
 * not have. Returns null when there is nothing left to settle.
 */
const mintBookingInvoice = async (params: {
  appointmentId: string;
  organisationId: string | null;
  parentId?: string | null;
  patientId?: string | null;
  service: { name: string; description: string | null; cost: number };
  pi: Stripe.PaymentIntent;
}): Promise<string | null> => {
  const { appointmentId, organisationId, parentId, patientId, service, pi } =
    params;

  try {
    const created = await prisma.invoice.create({
      data: {
        appointmentId,
        organisationId,
        parentId: parentId ?? undefined,
        patientId: patientId ?? undefined,
        currency: pi.currency ?? "usd",
        status: "PAID",
        // Every other path that marks an invoice PAID sets paidAt in the same
        // write (see updateInvoiceAfterPayment in finance/payment.ts) - this
        // is the one that minted the invoice already-PAID and skipped it,
        // which left paidAt-only queries like dashboard.service.ts's revenue
        // aggregation silently dropping these invoices forever.
        paidAt: new Date(),
        providerPaymentIntentId: pi.id,
        items: [
          {
            // This writer builds its line inline rather than through
            // InvoiceService, so it assigns the id itself. A booking invoice
            // is a persisted line like any other and has to be addressable by
            // the edit, settlement and credit paths.
            id: randomUUID(),
            name: service.name,
            description: service.description ?? undefined,
            quantity: 1,
            unitPrice: service.cost,
            total: service.cost,
          },
        ],
        subtotal: service.cost,
        discountTotal: 0,
        taxTotal: 0,
        totalAmount: service.cost,
      },
      select: { id: true },
    });
    return created.id;
  } catch (error) {
    if (!isUniqueConstraintViolation(error)) throw error;

    // Two shapes reach here and they need different answers.
    //
    // A racer that lost on providerPaymentIntentId: the winner committed before
    // Postgres raised, so this read cannot miss it. The winner settles.
    const winner = await findInvoiceBoundToIntent(pi.id);
    if (winner) {
      logger.info(
        `Appointment ${appointmentId} booking lost the race for ${pi.id}; invoice ${winner.id} won`,
      );
      return null;
    }

    // Or a collision on the appointment key, which still exists: a SECOND
    // legitimate intent for an appointment that already has an invoice. Log it
    // and stop, because throwing answers non-2xx and buys an endless Stripe
    // retry of an event that cannot succeed while that index stands.
    logger.error(
      `Appointment ${appointmentId} already carries an invoice, so intent ${pi.id} could not be recorded. Payment captured with no invoice of its own.`,
      error,
    );
    return null;
  }
};

const settleAppointmentBookingInvoice = async (params: {
  invoiceId: string;
  appointmentId: string;
  pi: Stripe.PaymentIntent;
  connectedAccountId?: string;
  origin: string;
}) => {
  const { invoiceId, appointmentId, pi, connectedAccountId, origin } = params;

  const charge = await retrieveBookingCharge(pi, connectedAccountId);
  if (!charge) {
    logger.error(
      `Appointment ${appointmentId} booking intent ${pi.id} carries no charge; invoice ${invoiceId} ${origin} but not settled.`,
    );
    return;
  }

  await FinancePaymentService.handleInvoicePaymentIntentSucceeded({
    invoiceId,
    paymentIntentId: pi.id,
    chargeId: charge.id,
    receiptUrl: charge.receipt_url ?? null,
    currency: pi.currency ?? null,
    amount: resolveCapturedAmount(pi, charge),
    connectedAccountId: connectedAccountId ?? null,
    allowUnboundAttempt: true,
    rawProviderPayload: {
      paymentIntentId: pi.id,
      chargeId: charge.id,
      source: "stripe._handleAppointmentBookingPayment",
    },
  });

  await prisma.appointment.updateMany({
    where: { id: z.string().parse(appointmentId) },
    data: {
      status: "REQUESTED",
      updatedAt: new Date(),
      expiresAt: null,
    },
  });

  logger.info(
    `Appointment ${appointmentId} booking PAID. Invoice ${invoiceId} ${origin}`,
  );
};

export const StripeService = {
  // ----------------------------
  // CONNECT (existing + improved)
  // ----------------------------
  async createOrGetConnectedAccount(organisationId: string) {
    const stripe = getStripeClient();

    const org = await prisma.organization.findUnique({
      where: { id: organisationId },
    });
    if (!org) throw new Error("Organisation not found");

    if (org.stripeAccountId) return { accountId: org.stripeAccountId };

    const account = await stripe.accounts.create({});

    await prisma.organization.update({
      where: { id: organisationId },
      data: { stripeAccountId: account.id },
    });

    await prisma.organizationBilling.upsert({
      where: { orgId: organisationId },
      create: { orgId: organisationId, connectAccountId: account.id },
      update: { connectAccountId: account.id },
    });

    return { accountId: account.id };
  },

  async getAccountStatus(organisationId: string) {
    const org = await prisma.organization.findUnique({
      where: { id: organisationId },
      select: { id: true, address: { select: { country: true } } },
    });
    if (!org) {
      throw new Error("Organistaion not found");
    }

    const [orgBilling, orgUsage] = await Promise.all([
      prisma.organizationBilling.findUnique({
        where: { orgId: org.id },
      }),
      prisma.organizationUsageCounter.findUnique({
        where: { orgId: org.id },
      }),
    ]);

    return {
      // The raw column is a schema default until the Connect account can take
      // charges, so the client gets the resolved currency, as it does from the
      // organisation mapping (#3607).
      orgBilling: orgBilling
        ? {
            ...orgBilling,
            currency: orgBillingCurrency(orgBilling, org.address?.country),
          }
        : null,
      orgUsage: orgUsage,
    };
  },

  async createOnboardingLink(organisationId: string) {
    const stripe = getStripeClient();
    const orgBilling = await prisma.organizationBilling.findUnique({
      where: { orgId: organisationId },
    });

    if (!orgBilling?.connectAccountId)
      throw new Error("Organisation does not have a Stripe account");

    const accountSession = await stripe.accountSessions.create({
      account: orgBilling.connectAccountId,
      components: {
        account_onboarding: { enabled: true },
        tax_settings: {
          enabled: true,
          features: {},
        },
        tax_registrations: {
          enabled: true,
        },
      },
    });

    return { client_secret: accountSession.client_secret };
  },

  // ----------------------------
  // SAAS SUBSCRIPTION (NEW)
  // ----------------------------

  async createBusinessCheckoutSession(
    orgId: string,
    interval: "month" | "year",
  ) {
    const stripe = getStripeClient();
    const checkoutContext =
      await FinanceSubscriptionService.prepareBusinessCheckoutSession(
        orgId,
        interval,
      );

    if (!checkoutContext.canAcceptPayments) {
      throw new Error(
        "Organisation cannot accept payments yet. Complete Stripe onboarding first.",
      );
    }

    if (!checkoutContext.externalCustomerId) {
      const customer = await stripe.customers.create({
        name: checkoutContext.orgName,
        metadata: {
          orgId: String(orgId),
          connectAccountId: String(checkoutContext.connectAccountId ?? ""),
        },
      });

      await FinanceSubscriptionService.recordBusinessCheckoutCustomer({
        orgId,
        externalCustomerId: customer.id,
      });
      checkoutContext.externalCustomerId = customer.id;
    }

    const successUrl = `${process.env.APP_URL}/success?session_id={CHECKOUT_SESSION_ID}`;
    const cancelUrl = `${process.env.APP_URL}/organization`;

    const session = await stripe.checkout.sessions.create({
      mode: "subscription",
      customer: checkoutContext.externalCustomerId ?? undefined,
      line_items: [
        {
          price: checkoutContext.priceId,
          quantity: checkoutContext.seats,
        },
      ],
      success_url: successUrl,
      cancel_url: cancelUrl,
      allow_promotion_codes: true,
      subscription_data: {
        metadata: {
          orgId: String(orgId),
          connectAccountId: String(checkoutContext.connectAccountId ?? ""),
        },
      },
      tax_id_collection: {
        enabled: true,
      },
      automatic_tax: {
        enabled: true,
      },
      billing_address_collection: "auto",
      metadata: {
        orgId: String(orgId),
        interval,
        seats: String(checkoutContext.seats),
      },
      customer_update: {
        name: "auto",
        address: "auto",
      },
    });

    return { url: session.url };
  },

  async createCustomerPortalSession(orgId: string) {
    const stripe = getStripeClient();
    const billing =
      await FinanceSubscriptionService.resolveBillingCustomerId(orgId);

    if (!billing.externalCustomerId) {
      throw new Error("No billing customer found. Upgrade to Business first.");
    }

    const session = await stripe.billingPortal.sessions.create({
      customer: billing.externalCustomerId,
      return_url: `${process.env.APP_URL}/organization`,
    });

    return { url: session.url };
  },

  async syncSubscriptionSeats(orgId: string) {
    const stripe = getStripeClient();
    const plan =
      await FinanceSubscriptionService.resolveSubscriptionSeatSyncPlan(orgId);
    if (!plan) {
      return { updated: false, reason: "no_change" };
    }

    await stripe.subscriptionItems.update(plan.subscriptionItemId, {
      quantity: plan.newSeats,
      proration_behavior: plan.prorationBehavior,
    });

    await FinanceSubscriptionService.recordSeatUsage({
      orgId,
      seats: plan.newSeats,
    });

    return {
      updated: true,
      oldSeats: plan.oldSeats,
      newSeats: plan.newSeats,
      prorationBehavior: plan.prorationBehavior,
    };
  },

  // ----------------------------
  // EXISTING PAYMENT INTENTS (keep)
  // ----------------------------

  async createPaymentIntentForAppointment(appointmentId: string) {
    const stripe = getStripeClient();
    const appointment = await prisma.appointment.findUnique({
      where: { id: appointmentId },
      select: {
        id: true,
        status: true,
        organisationId: true,
        appointmentType: true,
        patient: true,
      },
    });
    if (!appointment) throw new Error("Appointment not found");

    if (!["REQUESTED", "UPCOMING"].includes(appointment.status)) {
      throw new Error("Appointment does not allow payment");
    }

    const serviceId = extractAppointmentTypeId(appointment.appointmentType);
    if (!serviceId) throw new Error("Service not found");

    const service = await prisma.service.findUnique({
      where: { id: serviceId },
    });
    if (!service) throw new Error("Service not found");

    const organisation = await prisma.organization.findUnique({
      where: { id: appointment.organisationId },
      select: { stripeAccountId: true },
    });
    if (!organisation?.stripeAccountId)
      throw new Error("Organisation has no Stripe account");

    const currency = await getOrgBillingCurrency(appointment.organisationId);
    const amount = toStripeMinorUnits(service.cost, currency);

    const { parentId, patientId } = extractAppointmentPatientRefs(appointment);
    const companionId = patientId ?? "";

    const paymentIntent = await stripe.paymentIntents.create(
      {
        amount,
        currency,
        metadata: {
          type: "APPOINTMENT_BOOKING",
          appointmentId,
          organisationId: appointment.organisationId,
          parentId: parentId ?? "",
          patientId: companionId,
          companionId,
        },
      },
      {
        stripeAccount: organisation.stripeAccountId,
      },
    );

    return {
      paymentIntentId: paymentIntent.id,
      clientSecret: paymentIntent.client_secret,
      amount: service.cost,
      currency,
    };
  },

  async createPaymentIntentForInvoice(
    invoiceId: string,
    scope: InvoiceAccessScope,
  ) {
    return FinancePaymentService.createPaymentIntentForInvoice(
      invoiceId,
      scope,
    );
  },

  async createCheckoutSessionForInvoice(invoiceId: string) {
    return FinancePaymentService.createCheckoutSessionForInvoice(invoiceId);
  },

  async retrievePaymentIntent(
    paymentIntentId: string,
    scope: InvoiceAccessScope,
  ) {
    const attempt = await prisma.paymentAttempt.findFirst({
      where: { providerPaymentIntentId: paymentIntentId },
      orderBy: { createdAt: "desc" },
      select: {
        invoice: {
          select: { id: true, organisationId: true, parentId: true },
        },
      },
    });

    // 404, like an intent on someone else's invoice, so both callers answer
    // a stale or mistyped id as not found rather than 500 (mobile) or 400 (web).
    if (!attempt?.invoice) {
      throw new FinancePaymentError("Payment intent not found", 404);
    }

    assertInvoiceInScope(attempt.invoice, scope);

    const connectedAccountId = await resolveStripeConnectedAccountId({
      invoiceId: attempt.invoice.id,
      paymentIntentId,
    });

    const stripe = getStripeClient();
    return stripe.paymentIntents.retrieve(
      paymentIntentId,
      {},
      connectedAccountId ? { stripeAccount: connectedAccountId } : {},
    );
  },

  async retrieveCheckoutSession(sessionId: string) {
    const connectedAccountId = await resolveStripeConnectedAccountId({
      checkoutSessionId: sessionId,
    });

    const stripe = getStripeClient();
    const session = await stripe.checkout.sessions.retrieve(
      sessionId,
      {},
      connectedAccountId ? { stripeAccount: connectedAccountId } : {},
    );

    // Unauthenticated success/cancel pages read this, so only the two fields
    // they render are projected out - never the session object itself.
    return {
      status: session.payment_status,
      total: session.amount_total
        ? fromStripeMinorUnits(session.amount_total, session.currency ?? "usd")
        : 0,
    };
  },

  async refundPaymentIntent(paymentIntentId: string) {
    const invoice = await prisma.paymentAttempt.findFirst({
      where: { providerPaymentIntentId: paymentIntentId },
      select: { invoiceId: true },
    });
    if (!invoice) throw new Error("Invoice not found");

    const result = await FinancePaymentService.refundInvoicePayment(
      invoice.invoiceId,
    );
    await InvoiceService.markRefunded(invoice.invoiceId);

    return {
      refundId: result.refund.refundId,
      status: result.refund.status,
      amountRefunded: result.refund.amountRefunded,
    };
  },

  // ----------------------------
  // WEBHOOK VERIFICATION
  // ----------------------------
  verifyWebhook(body: Buffer, signature: WebhookSignature) {
    return this.verifyWebhookWithSecret(
      body,
      signature,
      process.env.STRIPE_WEBHOOK_SECRET,
    );
  },

  verifyConnectWebhook(body: Buffer, signature: WebhookSignature) {
    return this.verifyWebhookWithSecret(
      body,
      signature,
      process.env.STRIPE_CONNECT_WEBHOOK_SECRET,
    );
  },

  verifyWebhookWithSecret(
    body: Buffer,
    signature: string | string[] | undefined,
    secret: string | undefined,
  ) {
    const stripe = getStripeClient();
    if (!signature) throw new Error("Missing Stripe signature header");
    if (Array.isArray(signature))
      throw new Error("Invalid Stripe signature header format");

    if (!secret) throw new Error("Stripe webhook secret is not configured");

    return stripe.webhooks.constructEvent(body, signature, secret);
  },

  // ----------------------------
  // WEBHOOK HANDLER (UPGRADED)
  // ----------------------------
  async handleWebhookEvent(event: Stripe.Event) {
    logger.info("Stripe Webhook received:", event.type);
    const connectedAccountId =
      typeof event.account === "string" ? event.account : undefined;

    switch (event.type) {
      // marketplace flows (existing)
      case "payment_intent.succeeded":
        await this._handlePaymentSucceeded(
          event.data.object,
          connectedAccountId,
        );
        break;

      case "payment_intent.payment_failed":
        await this._handlePaymentFailed(event.data.object);
        break;

      case "charge.refunded":
        await this._handleRefund(event.data.object, connectedAccountId, {
          id: event.id,
          occurredAt: new Date(event.created * 1000),
        });
        break;

      // connect readiness
      case "account.updated":
        await this._handleAccountUpdated(event.data.object);
        break;

      // Subscription lifecycle, plus invoice checkout.
      //
      // `async_payment_succeeded` is handled alongside `completed` because
      // delayed payment methods (bank debits, bank transfers) finish the session
      // before the funds settle and report the outcome on that later event.
      // Without it, a genuinely-paid invoice using one of those methods would
      // never settle now that `_handleInvoiceCheckout` refuses to act on a
      // session whose payment_status is not yet `paid`.
      case "checkout.session.completed":
      case "checkout.session.async_payment_succeeded":
        await this._handleCheckoutCompleted(
          event.data.object,
          connectedAccountId,
        );
        break;

      case "customer.subscription.updated":
        await this._handleSubscriptionUpdated(event.data.object);
        break;

      case "customer.subscription.deleted":
        await this._handleSubscriptionDeleted(event.data.object);
        break;

      case "invoice.paid":
        await this._handleInvoicePaid(event.data.object);
        break;

      case "invoice.payment_failed":
        await this._handleInvoicePaymentFailed(event.data.object);
        break;

      default:
        logger.info(`Unhandled Stripe event: ${event.type}`);
        break;
    }
  },

  // ----------------------------
  // WEBHOOK: CONNECT
  // ----------------------------
  async _handleAccountUpdated(account: Stripe.Account) {
    // Stripe may replay this event, including concurrently. These fields are
    // absolute values from the account snapshot, so applying them repeatedly
    // converges on the same state; do not add a generic event-id dedup table.
    const canAccept =
      account.charges_enabled === true && account.payouts_enabled === true;

    await prisma.organizationBilling.updateMany({
      where: { connectAccountId: z.string().parse(account.id) },
      data: {
        currency: z
          .string()
          .optional()
          .parse(account.default_currency ?? undefined),
        connectChargesEnabled: z
          .boolean()
          .parse(account.charges_enabled ?? false),
        connectPayoutsEnabled: z
          .boolean()
          .parse(account.payouts_enabled ?? false),
        canAcceptPayments: z.boolean().parse(canAccept),
        connectDisabledReason: z
          .string()
          .optional()
          .parse(account.requirements?.disabled_reason ?? undefined),
        connectRequirements: z
          .object({
            currentlyDue: z.array(z.string()),
            eventuallyDue: z.array(z.string()),
            pastDue: z.array(z.string()),
            pendingVerification: z.array(z.string()),
            errors: z.array(
              z.object({
                code: z.string().optional(),
                reason: z.string().optional(),
                requirement: z.string().optional(),
              }),
            ),
          })
          .parse({
            currentlyDue: account.requirements?.currently_due ?? [],
            eventuallyDue: account.requirements?.eventually_due ?? [],
            pastDue: account.requirements?.past_due ?? [],
            pendingVerification:
              account.requirements?.pending_verification ?? [],
            errors: account.requirements?.errors ?? [],
          }),
      },
    });

    // Connect status affects verification: recompute isVerified for every org
    // on this account (honours a manual override inside the helper).
    const affected = await prisma.organizationBilling.findMany({
      where: { connectAccountId: account.id },
      select: { orgId: true },
    });
    await mapInSequence(affected, ({ orgId }) =>
      recomputeOrganizationVerification(orgId),
    );
  },

  // ----------------------------
  // WEBHOOK: SUBSCRIPTIONS
  // ----------------------------
  async _handleCheckoutCompleted(
    session: Stripe.Checkout.Session,
    connectedAccountId?: string,
  ) {
    if (session.mode === "subscription") {
      return this._handleSubscriptionCheckout(session);
    } else if (session.mode === "payment") {
      return this._handleInvoiceCheckout(session, connectedAccountId);
    }
  },

  async _handleSubscriptionUpdated(subscription: Stripe.Subscription) {
    await FinanceSubscriptionService.recordStripeSubscriptionUpdated(
      subscription,
    );
  },

  async _handleSubscriptionDeleted(subscription: Stripe.Subscription) {
    await FinanceSubscriptionService.recordSubscriptionDeleted(subscription.id);
  },

  async _handleInvoicePaid(invoice: Stripe.Invoice) {
    const subscriptionValue = invoice.lines.data[0]?.subscription;
    const subscriptionId =
      typeof subscriptionValue === "string"
        ? subscriptionValue
        : subscriptionValue?.id;
    if (!subscriptionId) return;

    await FinanceSubscriptionService.recordSubscriptionInvoicePaid({
      subscriptionId,
      invoiceId: invoice.id ?? null,
    });
  },

  async _handleInvoicePaymentFailed(invoice: Stripe.Invoice) {
    const subscriptionValue = invoice.lines.data[0]?.subscription;
    const subscriptionId =
      typeof subscriptionValue === "string"
        ? subscriptionValue
        : subscriptionValue?.id;
    if (!subscriptionId) return;

    await FinanceSubscriptionService.recordSubscriptionInvoiceFailed({
      subscriptionId,
      invoiceId: invoice.id ?? null,
    });
  },

  // ----------------------------
  // EXISTING HANDLERS (keep)
  // ----------------------------
  async _handlePaymentSucceeded(
    pi: Stripe.PaymentIntent,
    connectedAccountId?: string,
  ) {
    const type = pi.metadata?.type;

    // Journalled FIRST, before any lookup that can throw and before any
    // branch that can return early, so the money is recorded whatever the
    // rest of this handler does with it. The paths below call it again with
    // what they learn; it is keyed on the intent, so a second call attributes
    // the same row rather than writing another.
    await journalCapture(pi, connectedAccountId, {
      reason: type
        ? `captured for ${type}; attribution pending`
        : "captured with no metadata.type; cannot be routed",
    });

    if (!type) {
      logger.error("payment_intent.succeeded missing metadata.type");
      return;
    }
    if (type === "INVOICE_PAYMENT")
      return this._handleInvoicePayment(pi, connectedAccountId);
    if (type === "APPOINTMENT_BOOKING")
      return this._handleAppointmentBookingPayment(pi, connectedAccountId);
    logger.error("Unknown payment type in metadata");
  },

  async _handleAppointmentBookingPayment(
    pi: Stripe.PaymentIntent,
    connectedAccountId?: string,
  ) {
    const appointmentId = pi.metadata?.appointmentId;
    if (!appointmentId) return;

    const appointment = await prisma.appointment.findUnique({
      where: { id: appointmentId },
      select: {
        id: true,
        appointmentType: true,
        organisationId: true,
        patient: true,
      },
    });
    if (!appointment) {
      // The charge succeeded. Every other exit from this handler logs; these
      // used to be the only silent ones, so a captured payment could vanish
      // without a trace anywhere.
      logger.error(
        `Booking payment ${pi.id} succeeded for appointment ${appointmentId}, which no longer exists; no invoice can be minted`,
      );
      return;
    }

    // Replay check, and the reason this handler is safe at all. Stripe redelivers
    // on any non-2xx and nothing upstream deduplicates by event id, so the same
    // intent can arrive here more than once, including concurrently. An invoice
    // already bound to THIS intent means the work was done.
    const bound = await findInvoiceBoundToIntent(pi.id);
    if (bound) {
      logger.info(
        `Appointment ${appointmentId} booking replay for ${pi.id}; invoice ${bound.id} already bound`,
      );
      return;
    }

    const claimedInvoiceId = await claimOpenBookingInvoice(
      appointmentId,
      pi.id,
    );
    if (claimedInvoiceId) {
      await journalCapture(pi, connectedAccountId, {
        organisationId: appointment.organisationId,
        appointmentId,
        invoiceId: claimedInvoiceId,
        reason: "applied to the appointment's open invoice",
      });
      await settleAppointmentBookingInvoice({
        invoiceId: claimedInvoiceId,
        appointmentId,
        pi,
        connectedAccountId,
        origin: "claimed",
      });
      return;
    }

    const serviceId = extractAppointmentTypeId(appointment.appointmentType);
    if (!serviceId) {
      await journalCapture(pi, connectedAccountId, {
        organisationId: appointment.organisationId,
        appointmentId,
        reason:
          "captured; the appointment's appointmentType carries no service id, so no invoice was minted",
      });
      logger.error(
        `Booking payment ${pi.id} succeeded for appointment ${appointmentId}, whose appointmentType carries no service id; no invoice minted`,
      );
      return;
    }

    const service = await prisma.service.findUnique({
      where: { id: serviceId },
    });
    if (!service) {
      // Reachable: deleting a speciality hard-deletes its services, and a
      // payment can be in flight across that (3DS, a resumed checkout, a
      // delayed payment method). The card is charged either way.
      await journalCapture(pi, connectedAccountId, {
        organisationId: appointment.organisationId,
        appointmentId,
        reason: `captured; service ${serviceId} no longer exists, so no invoice was minted`,
      });
      logger.error(
        `Booking payment ${pi.id} succeeded for appointment ${appointmentId}, but service ${serviceId} no longer exists; no invoice minted`,
      );
      return;
    }

    const { parentId, patientId } = extractAppointmentPatientRefs(appointment);

    const mintedInvoiceId = await mintBookingInvoice({
      appointmentId,
      organisationId: appointment.organisationId,
      parentId,
      patientId,
      service,
      pi,
    });
    if (!mintedInvoiceId) {
      // Either this delivery lost a race and the winner settles, or a second
      // legitimate intent collided with the one-invoice-per-appointment index.
      // The second case is the representational gap this journal exists for:
      // the card is charged and no invoice of its own can hold it.
      await journalCapture(pi, connectedAccountId, {
        organisationId: appointment.organisationId,
        appointmentId,
        reason:
          "captured; no invoice could be minted for this intent (lost race, or a second intent on an appointment that already has an invoice)",
      });
      return;
    }

    await journalCapture(pi, connectedAccountId, {
      organisationId: appointment.organisationId,
      appointmentId,
      invoiceId: mintedInvoiceId,
      reason: "applied to the invoice minted for this intent",
    });

    await settleAppointmentBookingInvoice({
      invoiceId: mintedInvoiceId,
      appointmentId,
      pi,
      connectedAccountId,
      origin: "created",
    });
  },

  async _handleInvoicePayment(
    pi: Stripe.PaymentIntent,
    connectedAccountId?: string,
  ) {
    const invoiceId = pi.metadata?.invoiceId;
    if (!invoiceId) return;

    const chargeId =
      typeof pi.latest_charge === "string" ? pi.latest_charge : null;
    const charge = chargeId
      ? await getStripeClient().charges.retrieve(chargeId, undefined, {
          ...(connectedAccountId ? { stripeAccount: connectedAccountId } : {}),
        })
      : null;

    const result =
      await FinancePaymentService.handleInvoicePaymentIntentSucceeded({
        invoiceId,
        paymentIntentId: pi.id,
        chargeId,
        receiptUrl: charge?.receipt_url ?? null,
        currency: pi.currency ?? null,
        amount: resolveCapturedAmount(pi, charge),
        connectedAccountId: connectedAccountId ?? null,
        rawProviderPayload: {
          paymentIntentId: pi.id,
          invoiceId,
          metadata: pi.metadata,
        },
      });

    if (result.action === "REFUNDED") {
      logger.warn(`Invoice ${invoiceId} refunded from payment-intent webhook`);
      return;
    }

    if (result.action === "ACCOUNT_MISMATCH") {
      logger.error(
        `Invoice ${invoiceId} payment rejected: event account does not match the invoice organisation`,
      );
      return;
    }

    if (result.action === "MISSING_AMOUNT") {
      logger.error(
        `Invoice ${invoiceId} payment rejected: no captured amount reported`,
      );
      return;
    }

    if (result.action === "NO_INVOICE") {
      // The charge is captured and no invoice was found to mark PAID, so the
      // books show it outstanding. ALREADY_PAID and IGNORED below are genuine
      // replays; this is not one.
      await journalCapture(pi, connectedAccountId, {
        reason: `captured; invoice ${invoiceId} named in the intent metadata could not be found`,
      });
      logger.error(
        `Payment intent ${pi.id} succeeded but invoice ${invoiceId} from its metadata could not be found; the charge is captured and nothing was marked paid`,
      );
      return;
    }

    if (result.action === "IGNORED") {
      return;
    }

    if (result.action === "PAID") {
      logger.info(`Invoice ${invoiceId} marked PAID`);
    }
  },

  async _handlePaymentFailed(pi: Stripe.PaymentIntent) {
    const appointmentId = pi.metadata?.appointmentId;
    const invoiceId = pi.metadata?.invoiceId;
    const result = await FinancePaymentService.handleInvoicePaymentFailed({
      invoiceId,
      appointmentId,
      paymentIntentId: pi.id,
    });
    if (result.action === "FAILED") {
      logger.warn(`Invoice ${result.invoice.id} marked FAILED`);
    }
  },

  async _handleRefund(
    charge: Stripe.Charge,
    connectedAccountId?: string,
    notification?: { id: string; occurredAt: Date },
  ) {
    const invoiceId = charge.metadata?.invoiceId;
    const paymentIntentId =
      typeof charge.payment_intent === "string" ? charge.payment_intent : null;

    // What the provider says it has given back on this charge, cumulative over
    // every refund against it. `charge.amount` is what was CAPTURED, so the
    // figure this path used to read reported a partial refund as a full one -
    // to the refund ledger, to the invoice metadata and to the customer's
    // notification.
    const refundedMinorUnits =
      typeof charge.amount_refunded === "number"
        ? charge.amount_refunded
        : null;
    const amount = fromStripeMinorUnits(
      refundedMinorUnits ?? charge.amount,
      charge.currency,
    );
    let refunds: Awaited<ReturnType<typeof reverseJournalledCapture>>;

    if (refundedMinorUnits === null) {
      // Malformed for a refund event. The invoice path keeps the behaviour it
      // has always had, but a figure this uncertain does not go into the
      // journal, where it would be subtracted from a captured total.
      logger.error(
        `Refund on charge ${charge.id} states no refunded amount; no journal reversal was recorded`,
      );
    } else {
      refunds = await reverseJournalledCapture(
        charge,
        connectedAccountId,
        paymentIntentId,
        amount,
        notification,
      );
    }
    const history =
      refunds?.length &&
      refunds.reduce(
        (total, row) => total + toStripeMinorUnits(row.amount, charge.currency),
        0,
      ) === refundedMinorUnits
        ? refunds
            .slice()
            .sort((a, b) => a.occurredAt.getTime() - b.occurredAt.getTime())
        : undefined;

    const result = await FinancePaymentService.markInvoiceRefundedFromWebhook({
      invoiceId,
      paymentIntentId,
      chargeId: charge.id,
      amount,
      currency: charge.currency,
      reason: charge.refunded ? "Refunded via Stripe" : undefined,
      occurredAt: history?.[0]?.occurredAt,
      ...(history?.length ? { refunds: history } : {}),
    });

    if (result.action === "NO_INVOICE") {
      // The customer has their money back and no invoice moved to REFUNDED, so
      // the books still show it PAID. ALREADY_REFUNDED below is a genuine
      // replay and stays quiet; this one needs a human.
      logger.error(
        `Refund on charge ${charge.id} (intent ${paymentIntentId ?? "unknown"}) matched no invoice; the invoice it belongs to is still marked paid`,
      );
      return;
    }

    if (result.action !== "REFUNDED" || !result.invoice.parentId) {
      return;
    }

    const notificationPayload = NotificationTemplates.Payment.REFUND_ISSUED(
      amount,
      charge.currency,
    );
    await NotificationService.sendToUser(
      result.invoice.parentId,
      notificationPayload,
    );

    logger.warn(`Invoice ${result.invoice.id} marked REFUNDED`);
  },

  async _handleSubscriptionCheckout(session: Stripe.Checkout.Session) {
    const stripe = getStripeClient();

    const customerId = session.customer as string;
    const subscriptionId = session.subscription as string;
    if (!customerId || !subscriptionId) return;

    const subscription = await stripe.subscriptions.retrieve(subscriptionId, {
      expand: ["items.data.price"],
    });

    await FinanceSubscriptionService.recordStripeSubscriptionCheckoutCompleted({
      customerId,
      session,
      subscription,
    });
  },

  async _handleInvoiceCheckout(
    session: Stripe.Checkout.Session,
    connectedAccountId?: string,
  ) {
    const invoiceId = session.metadata?.invoiceId;
    if (!invoiceId) return;

    // `checkout.session.completed` fires when the CHECKOUT finished, not when the
    // money arrived: a delayed payment method leaves `payment_status` as
    // `unpaid` and settles (or fails) asynchronously afterwards. Recording
    // payment on the completion event alone marked such invoices paid before any
    // funds existed. `no_payment_required` is a genuinely settled zero-total
    // session and still counts.
    if (
      session.payment_status !== "paid" &&
      session.payment_status !== "no_payment_required"
    ) {
      logger.info(
        `Ignoring checkout session ${session.id} for invoice ${invoiceId}: payment_status=${session.payment_status}. Awaiting async settlement.`,
      );
      return;
    }

    const conversionCurrency = session.currency ?? "usd";
    const result =
      await FinancePaymentService.handleInvoiceCheckoutSessionCompleted({
        invoiceId,
        sessionId: session.id,
        connectedAccountId: connectedAccountId ?? null,
        paymentIntentId:
          typeof session.payment_intent === "string"
            ? session.payment_intent
            : null,
        currency: session.currency ?? null,
        amountSubtotal: session.amount_subtotal
          ? fromStripeMinorUnits(session.amount_subtotal, conversionCurrency)
          : null,
        amountTotal: session.amount_total
          ? fromStripeMinorUnits(session.amount_total, conversionCurrency)
          : null,
        amountTax: session.total_details?.amount_tax
          ? fromStripeMinorUnits(
              session.total_details.amount_tax,
              conversionCurrency,
            )
          : null,
        automaticTaxStatus: session.automatic_tax?.status ?? null,
        rawProviderPayload: {
          sessionId: session.id,
          invoiceId,
          amountSubtotal: session.amount_subtotal ?? null,
          amountTotal: session.amount_total ?? null,
          amountTax: session.total_details?.amount_tax ?? null,
          automaticTaxStatus: session.automatic_tax?.status ?? null,
        },
      });

    if (result.action === "REFUNDED") {
      return;
    }

    if (result.action !== "PAID" || !result.invoice.parentId) {
      return;
    }

    // A replay settles nothing new. Stripe redelivers whenever it does not get a
    // 2xx, including when the response was simply lost, so without this the pet
    // parent is told again that the same payment succeeded.
    if (result.replayed) {
      return;
    }

    await NotificationService.sendToUser(
      result.invoice.parentId,
      NotificationTemplates.Payment.PAYMENT_SUCCESS(
        result.invoice.totalAmount,
        result.invoice.currency,
      ),
    );
  },

  async _refundByPaymentIntentId(paymentIntentId: string) {
    try {
      await FinancePaymentService.refundPaymentIntent(paymentIntentId);
    } catch (err) {
      logger.error(
        "Failed to auto-refund payment intent",
        paymentIntentId,
        err,
      );
    }
  },
};
