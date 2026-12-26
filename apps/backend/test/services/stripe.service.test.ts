// test/services/stripe.service.test.ts
import { StripeService } from "../../src/services/stripe.service";
import {
  FinancePaymentService,
  FinancePaymentError,
  assertInvoiceInScope,
  resolveStripeConnectedAccountId,
} from "../../src/services/finance/payment";
import { FinanceSubscriptionService } from "../../src/services/finance/subscription";
import { NotificationService } from "../../src/services/notification.service";
import { NotificationTemplates } from "../../src/utils/notificationTemplates";
import logger from "../../src/utils/logger";
import { recomputeOrganizationVerification } from "../../src/services/organization-verification.service";
import { ProviderReceiptService } from "../../src/services/finance/provider-receipt";
import { prisma } from "src/config/prisma";

// --- MOCKING SETUP ---

const mStripe = {
  accounts: { create: jest.fn() },
  accountSessions: { create: jest.fn() },
  customers: { create: jest.fn() },
  checkout: { sessions: { create: jest.fn(), retrieve: jest.fn() } },
  billingPortal: { sessions: { create: jest.fn() } },
  subscriptionItems: { update: jest.fn() },
  paymentIntents: { create: jest.fn(), retrieve: jest.fn() },
  refunds: {
    create: jest.fn(),
    list: jest.fn().mockResolvedValue({ data: [], has_more: false }),
  },
  webhooks: { constructEvent: jest.fn() },
  charges: { retrieve: jest.fn() },
  subscriptions: { retrieve: jest.fn() },
};

jest.mock("stripe", () => jest.fn(() => mStripe));

jest.mock("../../src/utils/logger", () => ({
  __esModule: true,
  default: {
    info: jest.fn(),
    error: jest.fn(),
    warn: jest.fn(),
  },
}));

jest.mock("../../src/services/invoice.service", () => ({
  InvoiceService: { attachStripeDetails: jest.fn(), markRefunded: jest.fn() },
}));

jest.mock("../../src/services/finance/payment", () => ({
  __esModule: true,
  resolveStripeConnectedAccountId: jest.fn().mockResolvedValue(null),
  assertInvoiceInScope: jest.fn(),
  FinancePaymentError: class FinancePaymentError extends Error {
    constructor(
      message: string,
      public readonly statusCode: number,
    ) {
      super(message);
      this.name = "FinancePaymentError";
    }
  },
  FinancePaymentService: {
    createPaymentIntentForInvoice: jest.fn(),
    createCheckoutSessionForInvoice: jest.fn(),
    refundInvoicePayment: jest.fn(),
    handleInvoicePaymentIntentSucceeded: jest.fn(),
    handleInvoiceCheckoutSessionCompleted: jest.fn(),
    markInvoiceRefundedFromWebhook: jest.fn(),
    handleInvoicePaymentFailed: jest.fn(),
    refundPaymentIntent: jest.fn(),
  },
}));

jest.mock("../../src/services/finance/subscription", () => ({
  __esModule: true,
  FinanceSubscriptionService: {
    prepareBusinessCheckoutSession: jest.fn(),
    resolveSubscriptionSeatSyncPlan: jest.fn(),
    recordBusinessCheckoutCustomer: jest.fn(),
    resolveBillingCustomerId: jest.fn(),
    recordSeatUsage: jest.fn(),
    recordBusinessCheckoutCompleted: jest.fn(),
    recordStripeSubscriptionUpdated: jest.fn(),
    recordStripeSubscriptionCheckoutCompleted: jest.fn(),
    recordSubscriptionUpdated: jest.fn(),
    recordSubscriptionDeleted: jest.fn(),
    recordSubscriptionInvoicePaid: jest.fn(),
    recordSubscriptionInvoiceFailed: jest.fn(),
  },
}));

jest.mock("../../src/services/notification.service", () => ({
  NotificationService: { sendToUser: jest.fn() },
}));

jest.mock("../../src/services/finance/provider-receipt", () => ({
  __esModule: true,
  ProviderReceiptService: {
    journalCapture: jest.fn(),
    recordRefund: jest.fn(),
  },
}));

jest.mock("../../src/services/organization-verification.service", () => ({
  recomputeOrganizationVerification: jest.fn(),
}));

jest.mock("../../src/utils/notificationTemplates", () => ({
  NotificationTemplates: {
    Payment: {
      REFUND_ISSUED: jest.fn().mockReturnValue("mock-refund-payload"),
      PAYMENT_SUCCESS: jest.fn().mockReturnValue("mock-success-payload"),
    },
  },
}));

jest.mock("src/config/prisma", () => ({
  prisma: {
    organization: {
      findUnique: jest.fn(),
      update: jest.fn(),
      updateMany: jest.fn(),
    },
    organizationAddress: {
      findUnique: jest.fn(),
    },
    organizationBilling: {
      upsert: jest.fn(),
      findUnique: jest.fn(),
      findMany: jest.fn(),
      update: jest.fn(),
      updateMany: jest.fn(),
    },
    organizationUsageCounter: {
      findUnique: jest.fn(),
      upsert: jest.fn(),
      updateMany: jest.fn(),
    },
    appointment: {
      findUnique: jest.fn(),
      updateMany: jest.fn(),
    },
    service: {
      findUnique: jest.fn(),
    },
    invoice: {
      findUnique: jest.fn(),
      findFirst: jest.fn(),
      create: jest.fn(),
      updateMany: jest.fn(),
    },
    paymentAttempt: {
      findFirst: jest.fn(),
    },
    userOrganization: {
      count: jest.fn(),
    },
  },
}));

// --- TESTS ---

describe("StripeService", () => {
  const originalEnv = process.env;

  beforeEach(() => {
    jest.clearAllMocks();
    jest.restoreAllMocks(); // CRITICAL: Fixes the blackhole coverage bug caused by mockImplementation(jest.fn())

    // `account.updated` now recomputes org verification, which lists the orgs on
    // the Connect account. Prisma always returns an array here, so default to
    // one; without it every unrelated account.updated test throws "not iterable".
    (prisma.organizationBilling.findMany as jest.Mock).mockResolvedValue([]);

    // mockReset, not just the clearAllMocks above: clearAllMocks drops recorded
    // calls but NOT queued mockResolvedValueOnce values, so a test that queues
    // more responses than it consumes leaves them for whichever later test calls
    // the same mock next. That was survivable while every booking test made the
    // same number of invoice reads; it stops being survivable now that the
    // handler's read pattern differs per branch.
    (prisma.invoice.findUnique as jest.Mock).mockReset();
    (prisma.invoice.findFirst as jest.Mock).mockReset();
    (prisma.invoice.create as jest.Mock).mockReset();
    (prisma.invoice.updateMany as jest.Mock).mockReset();
    // Same reason, and this one had already bitten: a booking test that queued a
    // charge it never retrieved handed that charge to the next test that did,
    // which is how an unrelated invoice-payment test started reporting the wrong
    // receipt url and captured amount.
    mStripe.charges.retrieve.mockReset();

    // The appointment-booking handler now opens with a replay lookup and a claim
    // before it decides anything, so both need a shape by default: no invoice is
    // yet bound to this intent, and no open invoice was claimed. That is the
    // first-delivery-with-nothing-to-reuse case, which is what most of these
    // tests are about. Tests that exercise a replay or a claim override them.
    (prisma.invoice.findUnique as jest.Mock).mockResolvedValue(null);
    (prisma.invoice.updateMany as jest.Mock).mockResolvedValue({ count: 0 });

    process.env = {
      ...originalEnv,
      STRIPE_SECRET_KEY: "sk_test_mock",
      APP_URL: "http://localhost:3000",
      STRIPE_PRICE_BUSINESS_MONTH: "price_month_mock",
      STRIPE_PRICE_BUSINESS_YEAR: "price_year_mock",
      STRIPE_WEBHOOK_SECRET: "whsec_mock",
      STRIPE_CONNECT_WEBHOOK_SECRET: "whsec_connect_mock",
    };
  });

  afterAll(() => {
    process.env = originalEnv;
  });

  describe("Initialization & Environment", () => {
    // Keep this test FIRST so StripeService evaluates the missing key before the singleton caches it
    it("throws if API key missing", async () => {
      const apiKey = process.env.STRIPE_SECRET_KEY;
      delete process.env.STRIPE_SECRET_KEY;
      await expect(
        StripeService.createOrGetConnectedAccount("org_1"),
      ).rejects.toThrow("STRIPE_SECRET_KEY is not configured");
      process.env.STRIPE_SECRET_KEY = apiKey;
    });
  });

  describe("Webhook verification", () => {
    it("uses the platform webhook secret for platform events", () => {
      StripeService.verifyWebhook(Buffer.from("payload"), "sig_1");

      expect(mStripe.webhooks.constructEvent).toHaveBeenCalledWith(
        Buffer.from("payload"),
        "sig_1",
        "whsec_mock",
      );
    });

    it("uses the connect webhook secret for direct-charge events", () => {
      StripeService.verifyConnectWebhook(Buffer.from("payload"), "sig_2");

      expect(mStripe.webhooks.constructEvent).toHaveBeenCalledWith(
        Buffer.from("payload"),
        "sig_2",
        "whsec_connect_mock",
      );
    });
  });

  describe("createOrGetConnectedAccount (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should throw if organisation missing", async () => {
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await expect(
        StripeService.createOrGetConnectedAccount("org_1"),
      ).rejects.toThrow("Organisation not found");
    });

    it("should return existing account id", async () => {
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "org_1",
        stripeAccountId: "acct_existing",
      });

      const result = await StripeService.createOrGetConnectedAccount("org_1");
      expect(result).toEqual({ accountId: "acct_existing" });
    });

    it("should create account and persist to postgres", async () => {
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "org_1",
        stripeAccountId: null,
      });
      mStripe.accounts.create.mockResolvedValueOnce({ id: "acct_new" });
      (prisma.organization.update as jest.Mock).mockResolvedValueOnce({});
      (prisma.organizationBilling.upsert as jest.Mock).mockResolvedValueOnce(
        {},
      );

      const result = await StripeService.createOrGetConnectedAccount("org_1");
      expect(result).toEqual({ accountId: "acct_new" });
      expect(prisma.organization.update).toHaveBeenCalled();
      expect(prisma.organizationBilling.upsert).toHaveBeenCalled();
    });
  });

  describe("getAccountStatus (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    const statusFor = async (
      billing: Record<string, unknown> | null,
      country: string | null,
    ) => {
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "org_1",
        address: country === null ? null : { country },
      });
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce(billing);
      (
        prisma.organizationUsageCounter.findUnique as jest.Mock
      ).mockResolvedValueOnce({ orgId: "org_1" });
      return StripeService.getAccountStatus("org_1");
    };

    it("should return billing and usage rows", async () => {
      const result = await statusFor(
        { orgId: "org_1", currency: "usd", connectChargesEnabled: false },
        null,
      );

      expect(result).toEqual({
        orgBilling: {
          orgId: "org_1",
          currency: "usd",
          connectChargesEnabled: false,
        },
        orgUsage: { orgId: "org_1" },
      });
      expect(prisma.organization.findUnique).toHaveBeenCalledWith({
        where: { id: "org_1" },
        select: { id: true, address: { select: { country: true } } },
      });
    });

    it("returns no billing row when the organisation has none", async () => {
      const result = await statusFor(null, "United Kingdom");

      expect(result.orgBilling).toBeNull();
    });

    // #3607: the column holds its "usd" default until the Connect account can
    // take charges, so the raw row told a UK clinic it billed in dollars.
    it("hands back the resolved currency until Connect can take charges", async () => {
      const result = await statusFor(
        { orgId: "org_1", currency: "usd", connectChargesEnabled: false },
        "United Kingdom",
      );

      expect(result.orgBilling?.currency).toBe("gbp");
    });

    it("hands back the Connect currency once the account can take charges", async () => {
      const result = await statusFor(
        { orgId: "org_1", currency: "eur", connectChargesEnabled: true },
        "United Kingdom",
      );

      expect(result.orgBilling?.currency).toBe("eur");
    });
  });

  describe("createOnboardingLink (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should throw if connect account missing", async () => {
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce(null);

      await expect(StripeService.createOnboardingLink("org_1")).rejects.toThrow(
        "Organisation does not have a Stripe account",
      );
    });

    it("should return client_secret", async () => {
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce({ connectAccountId: "acct_1" });
      mStripe.accountSessions.create.mockResolvedValueOnce({
        client_secret: "cs_test",
      });

      const result = await StripeService.createOnboardingLink("org_1");
      expect(result).toEqual({ client_secret: "cs_test" });
    });
  });

  describe("createPaymentIntentForAppointment (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should create payment intent", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        companion: { id: "comp_1", parent: { id: "parent_1" } },
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_1",
        cost: 120,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: "acct_1",
      });
      mStripe.paymentIntents.create.mockResolvedValueOnce({
        id: "pi_1",
        client_secret: "cs_1",
      });

      const result =
        await StripeService.createPaymentIntentForAppointment("appt_1");

      expect(result).toEqual({
        paymentIntentId: "pi_1",
        clientSecret: "cs_1",
        amount: 120,
        currency: "usd",
      });
      expect(mStripe.paymentIntents.create).toHaveBeenCalledWith(
        expect.not.objectContaining({
          transfer_data: expect.anything(),
        }),
        {
          stripeAccount: "acct_1",
        },
      );
    });

    // The appointment path converted with a currency-blind x100 while resolving
    // the org's currency on the very next line. A zero-decimal org was charged a
    // hundred times the service cost, and nothing asserted the amount reaching
    // Stripe - the test above pins only the absence of transfer_data.
    it("submits a zero-decimal appointment cost unscaled", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_jpy",
        status: "REQUESTED",
        organisationId: "org_jpy",
        appointmentType: { id: "service_jpy" },
        companion: { id: "comp_1", parent: { id: "parent_1" } },
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_jpy",
        cost: 1000,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: "acct_jpy",
      });
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce({
        currency: "jpy",
        connectChargesEnabled: true,
      });
      mStripe.paymentIntents.create.mockResolvedValueOnce({
        id: "pi_jpy",
        client_secret: "cs_jpy",
      });

      await StripeService.createPaymentIntentForAppointment("appt_jpy");

      expect(mStripe.paymentIntents.create).toHaveBeenCalledWith(
        expect.objectContaining({ amount: 1000, currency: "jpy" }),
        { stripeAccount: "acct_jpy" },
      );
    });

    it("should throw if appointment not found", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce(null);
      await expect(
        StripeService.createPaymentIntentForAppointment("appt_404"),
      ).rejects.toThrow("Appointment not found");
    });

    it("should throw if appointmentType is missing", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: null,
        companion: { id: "comp_1", parent: { id: "parent_1" } },
      });

      await expect(
        StripeService.createPaymentIntentForAppointment("appt_1"),
      ).rejects.toThrow("Service not found");
    });

    it("should throw if appointmentType id is invalid", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: 123 },
        companion: { id: "comp_1", parent: { id: "parent_1" } },
      });

      await expect(
        StripeService.createPaymentIntentForAppointment("appt_1"),
      ).rejects.toThrow("Service not found");
    });

    it("creates payment intent even if companion refs are missing", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        companion: "invalid",
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_1",
        cost: 100,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: "acct_1",
      });
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce({ currency: "usd" });
      mStripe.paymentIntents.create.mockResolvedValueOnce({
        id: "pi_123",
        client_secret: "sec_123",
      });

      await StripeService.createPaymentIntentForAppointment("appt_1");

      expect(mStripe.paymentIntents.create).toHaveBeenCalledWith(
        expect.objectContaining({
          metadata: expect.objectContaining({
            parentId: "",
            companionId: "",
          }),
        }),
        {
          stripeAccount: "acct_1",
        },
      );
    });

    it("creates payment intent when companion ids are not strings", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        companion: { id: 123, parent: { id: 456 } },
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_1",
        cost: 100,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: "acct_1",
      });
      (
        prisma.organizationBilling.findUnique as jest.Mock
      ).mockResolvedValueOnce({ currency: "usd" });
      mStripe.paymentIntents.create.mockResolvedValueOnce({
        id: "pi_124",
        client_secret: "sec_124",
      });

      await StripeService.createPaymentIntentForAppointment("appt_1");

      expect(mStripe.paymentIntents.create).toHaveBeenCalledWith(
        expect.objectContaining({
          metadata: expect.objectContaining({
            parentId: "",
            companionId: "",
          }),
        }),
        {
          stripeAccount: "acct_1",
        },
      );
    });
  });

  describe("createPaymentIntentForInvoice (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should create payment intent for payable invoice", async () => {
      (
        FinancePaymentService.createPaymentIntentForInvoice as jest.Mock
      ).mockResolvedValueOnce({
        paymentIntentId: "pi_inv",
        clientSecret: "cs_inv",
        amount: 50,
        currency: "usd",
      });

      const result = await StripeService.createPaymentIntentForInvoice(
        "inv_1",
        {
          organisationId: "org_1",
        },
      );

      expect(
        FinancePaymentService.createPaymentIntentForInvoice,
      ).toHaveBeenCalledWith("inv_1", { organisationId: "org_1" });

      expect(result).toEqual({
        paymentIntentId: "pi_inv",
        clientSecret: "cs_inv",
        amount: 50,
        currency: "usd",
      });
    });

    it("should throw if invoice is not payable", async () => {
      (
        FinancePaymentService.createPaymentIntentForInvoice as jest.Mock
      ).mockRejectedValueOnce(new Error("Invoice is not payable"));
      await expect(
        StripeService.createPaymentIntentForInvoice("inv_1", {
          organisationId: "org_1",
        }),
      ).rejects.toThrow("Invoice is not payable");
    });
  });

  describe("createCheckoutSessionForInvoice (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should return existing checkout session", async () => {
      (
        FinancePaymentService.createCheckoutSessionForInvoice as jest.Mock
      ).mockResolvedValueOnce({
        sessionId: "sess_1",
        url: "http://checkout",
        paymentAttemptId: null,
      });

      const result =
        await StripeService.createCheckoutSessionForInvoice("inv_1");
      expect(result).toEqual({
        sessionId: "sess_1",
        url: "http://checkout",
        paymentAttemptId: null,
      });
    });

    it("should create checkout session for invoice", async () => {
      (
        FinancePaymentService.createCheckoutSessionForInvoice as jest.Mock
      ).mockResolvedValueOnce({
        sessionId: "sess_new",
        url: "http://checkout.new",
        paymentAttemptId: "pa_1",
      });

      const result =
        await StripeService.createCheckoutSessionForInvoice("inv_2");

      expect(
        FinancePaymentService.createCheckoutSessionForInvoice,
      ).toHaveBeenCalledWith("inv_2");
      expect(result).toEqual({
        sessionId: "sess_new",
        url: "http://checkout.new",
        paymentAttemptId: "pa_1",
      });
    });
  });

  describe("retrieveCheckoutSession", () => {
    it("should normalize checkout session totals", async () => {
      mStripe.checkout.sessions.retrieve.mockResolvedValueOnce({
        payment_status: "paid",
        amount_total: 12300,
      });

      const result = await StripeService.retrieveCheckoutSession("sess_1");
      expect(result).toEqual({ status: "paid", total: 123 });
    });

    it("keeps zero-decimal checkout session totals unscaled", async () => {
      mStripe.checkout.sessions.retrieve.mockResolvedValueOnce({
        payment_status: "paid",
        amount_total: 12300,
        currency: "jpy",
      });

      const result = await StripeService.retrieveCheckoutSession("sess_jpy");

      expect(result).toEqual({ status: "paid", total: 12300 });
    });

    it("retrieves the session on the connected account it was created on", async () => {
      (resolveStripeConnectedAccountId as jest.Mock).mockResolvedValueOnce(
        "acct_session",
      );
      mStripe.checkout.sessions.retrieve.mockResolvedValueOnce({
        payment_status: "paid",
        amount_total: 5000,
      });

      await StripeService.retrieveCheckoutSession("sess_2");

      expect(mStripe.checkout.sessions.retrieve).toHaveBeenCalledWith(
        "sess_2",
        {},
        { stripeAccount: "acct_session" },
      );
    });

    it("projects only status and total, never the raw session", async () => {
      // This route is public for the success/cancel pages.
      mStripe.checkout.sessions.retrieve.mockResolvedValueOnce({
        payment_status: "paid",
        amount_total: 999,
        customer_details: { email: "owner@example.com" },
        payment_intent: { id: "pi_secret", client_secret: "cs_secret" },
        metadata: { invoiceId: "inv_1" },
      });

      const result = await StripeService.retrieveCheckoutSession("sess_3");

      expect(Object.keys(result).sort()).toEqual(["status", "total"]);
    });
  });

  describe("retrievePaymentIntent scoping", () => {
    it("hides a payment intent belonging to another parent", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        invoice: {
          id: "inv_1",
          organisationId: "org_1",
          parentId: "parent_owner",
        },
      });
      (assertInvoiceInScope as jest.Mock).mockImplementationOnce(() => {
        throw new FinancePaymentError("Invoice not found", 404);
      });

      await expect(
        StripeService.retrievePaymentIntent("pi_1", {
          parentId: "parent_attacker",
        }),
      ).rejects.toThrow("Invoice not found");
      expect(mStripe.paymentIntents.retrieve).not.toHaveBeenCalled();
    });

    it("throws when no local attempt binds the payment intent", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce(
        null,
      );

      await expect(
        StripeService.retrievePaymentIntent("pi_unknown", {
          organisationId: "org_1",
        }),
      ).rejects.toMatchObject({
        name: "FinancePaymentError",
        message: "Payment intent not found",
        statusCode: 404,
      });
      expect(mStripe.paymentIntents.retrieve).not.toHaveBeenCalled();
    });

    it("retrieves the payment intent on its connected account", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        invoice: { id: "inv_1", organisationId: "org_1", parentId: "parent_1" },
      });
      (resolveStripeConnectedAccountId as jest.Mock).mockResolvedValueOnce(
        "acct_pi",
      );
      mStripe.paymentIntents.retrieve.mockResolvedValueOnce({ id: "pi_1" });

      await StripeService.retrievePaymentIntent("pi_1", {
        organisationId: "org_1",
      });

      expect(mStripe.paymentIntents.retrieve).toHaveBeenCalledWith(
        "pi_1",
        {},
        { stripeAccount: "acct_pi" },
      );
    });
  });

  describe("createBusinessCheckoutSession readiness gate", () => {
    it("refuses checkout while the connected account cannot accept payments", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockResolvedValueOnce({
        orgName: "Test Org",
        connectAccountId: "acct_1",
        externalCustomerId: "cus_1",
        priceId: "price_month_mock",
        seats: 2,
        canAcceptPayments: false,
      });

      await expect(
        StripeService.createBusinessCheckoutSession("org_1", "month"),
      ).rejects.toThrow("Organisation cannot accept payments yet");
      expect(mStripe.checkout.sessions.create).not.toHaveBeenCalled();
    });
  });

  describe("refundPaymentIntent (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should refund and mark invoice", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        id: "inv_1",
        invoiceId: "inv_1",
      });
      (
        FinancePaymentService.refundInvoicePayment as jest.Mock
      ).mockResolvedValueOnce({
        invoice: { id: "inv_1" },
        refund: {
          refundId: "re_1",
          status: "succeeded",
          amountRefunded: 50,
          paymentId: "pay_1",
        },
      });

      const result = await StripeService.refundPaymentIntent("pi_1");

      expect(FinancePaymentService.refundInvoicePayment).toHaveBeenCalledWith(
        "inv_1",
      );

      expect(result).toEqual({
        refundId: "re_1",
        status: "succeeded",
        amountRefunded: 50,
      });
    });
  });

  describe("createBusinessCheckoutSession (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should surface finance helper errors", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockRejectedValueOnce(new Error("Organisation not found"));
      await expect(
        StripeService.createBusinessCheckoutSession("org_1", "month"),
      ).rejects.toThrow("Organisation not found");
    });

    it("should create customer and checkout session when no customer exists", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockResolvedValueOnce({
        orgName: "Test Org",
        connectAccountId: "acct_1",
        externalCustomerId: null,
        priceId: "price_month_mock",
        seats: 3,
        canAcceptPayments: true,
      });
      mStripe.customers.create.mockResolvedValueOnce({ id: "cus_1" });
      mStripe.checkout.sessions.create.mockResolvedValueOnce({
        url: "http://checkout.url",
      });

      const result = await StripeService.createBusinessCheckoutSession(
        "org_1",
        "month",
      );

      expect(result).toEqual({ url: "http://checkout.url" });
      expect(
        FinanceSubscriptionService.prepareBusinessCheckoutSession,
      ).toHaveBeenCalledWith("org_1", "month");
      expect(mStripe.customers.create).toHaveBeenCalledWith({
        name: "Test Org",
        metadata: {
          orgId: "org_1",
          connectAccountId: "acct_1",
        },
      });
      expect(
        FinanceSubscriptionService.recordBusinessCheckoutCustomer,
      ).toHaveBeenCalledWith({
        orgId: "org_1",
        externalCustomerId: "cus_1",
      });
      expect(mStripe.checkout.sessions.create).toHaveBeenCalledWith(
        expect.objectContaining({
          mode: "subscription",
          customer: "cus_1",
          line_items: [
            {
              price: "price_month_mock",
              quantity: 3,
            },
          ],
          automatic_tax: { enabled: true },
          tax_id_collection: { enabled: true },
          metadata: {
            orgId: "org_1",
            interval: "month",
            seats: "3",
          },
        }),
      );
    });

    it("should reuse an existing stripe customer", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockResolvedValueOnce({
        orgName: "Test Org",
        connectAccountId: "acct_1",
        externalCustomerId: "cus_existing",
        priceId: "price_year_mock",
        seats: 4,
        canAcceptPayments: true,
      });
      mStripe.checkout.sessions.create.mockResolvedValueOnce({
        url: "http://checkout.url",
      });

      const result = await StripeService.createBusinessCheckoutSession(
        "org_1",
        "year",
      );

      expect(result).toEqual({ url: "http://checkout.url" });
      expect(mStripe.customers.create).not.toHaveBeenCalled();
      expect(prisma.organizationBilling.update).not.toHaveBeenCalled();
      expect(mStripe.checkout.sessions.create).toHaveBeenCalledWith(
        expect.objectContaining({
          customer: "cus_existing",
          line_items: [
            {
              price: "price_year_mock",
              quantity: 4,
            },
          ],
          metadata: {
            orgId: "org_1",
            interval: "year",
            seats: "4",
          },
        }),
      );
    });

    it("omits the customer field when the created customer has no id", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockResolvedValueOnce({
        orgName: "Test Org",
        connectAccountId: "acct_1",
        externalCustomerId: null,
        priceId: "price_month_mock",
        seats: 2,
        canAcceptPayments: true,
      });
      // Stripe returns a customer object with no usable id: the `?? undefined`
      // fallback must keep `customer` off the checkout payload (never null).
      mStripe.customers.create.mockResolvedValueOnce({ id: null });
      mStripe.checkout.sessions.create.mockResolvedValueOnce({
        url: "http://checkout.url",
      });

      const result = await StripeService.createBusinessCheckoutSession(
        "org_1",
        "month",
      );

      expect(result).toEqual({ url: "http://checkout.url" });
      expect(mStripe.customers.create).toHaveBeenCalled();
      expect(
        FinanceSubscriptionService.recordBusinessCheckoutCustomer,
      ).toHaveBeenCalledWith({
        orgId: "org_1",
        externalCustomerId: null,
      });

      const checkoutArgs = mStripe.checkout.sessions.create.mock.calls[0][0];
      expect(checkoutArgs.customer).toBeUndefined();
      expect("customer" in checkoutArgs).toBe(true);
    });
  });

  describe("createCustomerPortalSession (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
      (prisma.userOrganization.count as jest.Mock).mockReset();
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should throw if no externalCustomerId", async () => {
      (
        FinanceSubscriptionService.resolveBillingCustomerId as jest.Mock
      ).mockResolvedValueOnce({ externalCustomerId: null });

      await expect(
        StripeService.createCustomerPortalSession("org_1"),
      ).rejects.toThrow(
        "No billing customer found. Upgrade to Business first.",
      );
    });

    it("should create portal session", async () => {
      (
        FinanceSubscriptionService.resolveBillingCustomerId as jest.Mock
      ).mockResolvedValueOnce({ externalCustomerId: "cus_123" });
      mStripe.billingPortal.sessions.create.mockResolvedValueOnce({
        url: "http://portal.url",
      });

      const result = await StripeService.createCustomerPortalSession("org_1");
      expect(result).toEqual({ url: "http://portal.url" });
      expect(
        FinanceSubscriptionService.resolveBillingCustomerId,
      ).toHaveBeenCalledWith("org_1");
    });
  });

  describe("syncSubscriptionSeats (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("should return no_change when seats match", async () => {
      (
        FinanceSubscriptionService.resolveSubscriptionSeatSyncPlan as jest.Mock
      ).mockResolvedValueOnce(null);

      const result = await StripeService.syncSubscriptionSeats("org_1");
      expect(result).toEqual({ updated: false, reason: "no_change" });
      expect(mStripe.subscriptionItems.update).not.toHaveBeenCalled();
    });

    it("should sync seats when increased", async () => {
      (
        FinanceSubscriptionService.resolveSubscriptionSeatSyncPlan as jest.Mock
      ).mockResolvedValueOnce({
        subscriptionItemId: "item_1",
        oldSeats: 2,
        newSeats: 5,
        prorationBehavior: "create_prorations",
      });

      const result = await StripeService.syncSubscriptionSeats("org_1");
      expect(result).toEqual({
        updated: true,
        oldSeats: 2,
        newSeats: 5,
        prorationBehavior: "create_prorations",
      });
      expect(mStripe.subscriptionItems.update).toHaveBeenCalledWith("item_1", {
        quantity: 5,
        proration_behavior: "create_prorations",
      });
      expect(FinanceSubscriptionService.recordSeatUsage).toHaveBeenCalledWith({
        orgId: "org_1",
        seats: 5,
      });
      expect(
        FinanceSubscriptionService.resolveSubscriptionSeatSyncPlan,
      ).toHaveBeenCalledWith("org_1");
    });
  });

  describe("Webhook Handlers (postgres)", () => {
    const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;

    beforeEach(() => {
      process.env.READ_FROM_POSTGRES = "true";
    });

    afterEach(() => {
      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("handles account/subscription/invoice updates", async () => {
      (
        FinanceSubscriptionService.recordStripeSubscriptionUpdated as jest.Mock
      ).mockResolvedValueOnce(undefined);
      (
        FinanceSubscriptionService.recordSubscriptionDeleted as jest.Mock
      ).mockResolvedValueOnce(undefined);
      (
        FinanceSubscriptionService.recordSubscriptionInvoicePaid as jest.Mock
      ).mockResolvedValueOnce(undefined);
      (
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed as jest.Mock
      ).mockResolvedValueOnce(undefined);
      (prisma.organizationBilling.findMany as jest.Mock).mockResolvedValueOnce([
        { orgId: "org_1" },
      ]);

      await StripeService._handleAccountUpdated({
        id: "acct_1",
        charges_enabled: true,
        payouts_enabled: true,
        default_currency: "usd",
        requirements: {
          currently_due: [],
          eventually_due: [],
          past_due: [],
          pending_verification: [],
          errors: [],
          disabled_reason: null,
        },
      } as any);

      await StripeService._handleSubscriptionUpdated({
        id: "sub_1",
        status: "active",
        cancel_at_period_end: false,
        canceled_at: null,
        items: {
          data: [
            {
              quantity: 2,
              current_period_start: 1,
              current_period_end: 2,
            },
          ],
        },
      } as any);

      await StripeService._handleSubscriptionDeleted({
        id: "sub_1",
      } as any);

      await StripeService._handleInvoicePaid({
        id: "in_1",
        lines: { data: [{ subscription: "sub_1" }] },
      } as any);

      await StripeService._handleInvoicePaymentFailed({
        id: "in_1",
        lines: { data: [{ subscription: "sub_1" }] },
      } as any);

      expect(
        FinanceSubscriptionService.recordStripeSubscriptionUpdated,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ id: "sub_1", status: "active" }),
      );
      expect(
        FinanceSubscriptionService.recordSubscriptionDeleted,
      ).toHaveBeenCalledWith("sub_1");
      expect(
        FinanceSubscriptionService.recordSubscriptionInvoicePaid,
      ).toHaveBeenCalledWith({
        subscriptionId: "sub_1",
        invoiceId: "in_1",
      });
      expect(
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed,
      ).toHaveBeenCalledWith({
        subscriptionId: "sub_1",
        invoiceId: "in_1",
      });
    });

    it("recomputes verification for every org on the connected account", async () => {
      (prisma.organizationBilling.findMany as jest.Mock).mockResolvedValueOnce([
        { orgId: "org_1" },
        { orgId: "org_2" },
      ]);

      await StripeService._handleAccountUpdated({
        id: "acct_multi",
        charges_enabled: true,
        payouts_enabled: true,
        default_currency: "usd",
        requirements: {
          currently_due: [],
          eventually_due: [],
          past_due: [],
          pending_verification: [],
          errors: [],
          disabled_reason: null,
        },
      } as any);

      expect(prisma.organizationBilling.updateMany).toHaveBeenCalledWith(
        expect.objectContaining({
          where: { connectAccountId: "acct_multi" },
          data: expect.objectContaining({ canAcceptPayments: true }),
        }),
      );
      expect(prisma.organizationBilling.findMany).toHaveBeenCalledWith({
        where: { connectAccountId: "acct_multi" },
        select: { orgId: true },
      });
      expect(recomputeOrganizationVerification).toHaveBeenCalledTimes(2);
      expect(recomputeOrganizationVerification).toHaveBeenNthCalledWith(
        1,
        "org_1",
      );
      expect(recomputeOrganizationVerification).toHaveBeenNthCalledWith(
        2,
        "org_2",
      );
    });

    it("recomputes one organisation at a time and stops at the first failure", async () => {
      (prisma.organizationBilling.findMany as jest.Mock).mockResolvedValueOnce([
        { orgId: "org_1" },
        { orgId: "org_2" },
        { orgId: "org_3" },
      ]);
      let inFlight = 0;
      let peak = 0;
      const recompute = async (orgId: string) => {
        inFlight += 1;
        peak = Math.max(peak, inFlight);
        await new Promise((resolve) => setImmediate(resolve));
        inFlight -= 1;
        if (orgId === "org_2") throw new Error("verification failed");
      };
      (recomputeOrganizationVerification as jest.Mock)
        .mockImplementationOnce(recompute)
        .mockImplementationOnce(recompute)
        .mockImplementationOnce(recompute);

      await expect(
        StripeService._handleAccountUpdated({
          id: "acct_multi",
          charges_enabled: true,
          payouts_enabled: true,
          requirements: {},
        } as any),
      ).rejects.toThrow("verification failed");

      expect(peak).toBe(1);
      expect(
        (recomputeOrganizationVerification as jest.Mock).mock.calls.map(
          ([orgId]) => orgId,
        ),
      ).toEqual(["org_1", "org_2"]);
      (recomputeOrganizationVerification as jest.Mock).mockReset();
    });

    it("handles appointment booking payment", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        companion: { id: "comp_1", parent: { id: "par_1" } },
      });
      (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
        id: "inv_new",
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "receipt",
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "svc_1",
        name: "Checkup",
        description: "desc",
        cost: 25,
      });

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: "ch_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(prisma.invoice.create).toHaveBeenCalled();
      expect(prisma.appointment.updateMany).toHaveBeenCalled();
      // A minted invoice is already status: "PAID" - dashboard.service.ts's
      // revenue queries filter on paidAt with no createdAt fallback, so a
      // missing paidAt here would silently drop this invoice from revenue
      // reporting forever.
      const createCall = (prisma.invoice.create as jest.Mock).mock.calls[0][0];
      expect(createCall.data.status).toBe("PAID");
      expect(createCall.data.paidAt).toBeInstanceOf(Date);
      // #3154 - this writer builds its line inline rather than through
      // InvoiceService, so it has to assign the id itself. A booking line is a
      // persisted line like any other and the edit, settlement and credit paths
      // all address a line by id.
      const [bookingLine] = createCall.data.items as Array<{ id?: unknown }>;
      expect(typeof bookingLine.id).toBe("string");
      expect((bookingLine.id as string).length).toBeGreaterThan(0);
    });

    it("settles open invoice for appointment booking payment", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        companion: { id: "comp_1", parent: { id: "par_1" } },
      });
      (prisma.invoice.updateMany as jest.Mock).mockResolvedValue({ count: 1 });
      (prisma.invoice.findUnique as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce({ id: "inv_open" });
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        id: "pa_open",
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "receipt",
      });

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: "ch_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(prisma.appointment.updateMany).toHaveBeenCalled();
      expect(prisma.invoice.create).not.toHaveBeenCalled();
      // The claim is the point: settling without stamping the intent would leave
      // a later redelivery with nothing bound and nothing open, and it would mint
      // a second invoice.
      expect(prisma.invoice.updateMany).toHaveBeenCalledWith({
        where: {
          appointmentId: "appt_1",
          status: { in: ["AWAITING_PAYMENT", "PENDING"] },
          providerPaymentIntentId: null,
        },
        data: { providerPaymentIntentId: "pi_1" },
      });
    });

    it("handles invoice payment and failure/refund flows", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: "par_1",
          totalAmount: 10,
          currency: "usd",
        },
      });
      (
        FinancePaymentService.handleInvoicePaymentFailed as jest.Mock
      ).mockResolvedValueOnce({
        action: "FAILED",
        invoice: { id: "inv_2" },
      });
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({
        action: "REFUNDED",
        invoice: { id: "inv_3", parentId: "par_1" },
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "receipt",
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        latest_charge: "ch_1",
        metadata: { invoiceId: "inv_1" },
      } as any);

      await StripeService._handlePaymentFailed({
        id: "pi_2",
        metadata: { appointmentId: "appt_1" },
      } as any);

      await StripeService._handleRefund({
        id: "ch_1",
        payment_intent: "pi_3",
        metadata: { invoiceId: "inv_3" },
        amount: 1000,
        amount_refunded: 1000,
        currency: "usd",
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_1",
          paymentIntentId: "pi_1",
          receiptUrl: "receipt",
        }),
      );
      expect(
        FinancePaymentService.handleInvoicePaymentFailed,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          appointmentId: "appt_1",
          paymentIntentId: "pi_2",
        }),
      );
      expect(
        FinancePaymentService.markInvoiceRefundedFromWebhook,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_3",
          paymentIntentId: "pi_3",
          chargeId: "ch_1",
        }),
      );
      expect(NotificationService.sendToUser).toHaveBeenCalled();
    });

    it("uses the connected account when settling direct-charge payment intents", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        patient: { id: "comp_1", parent: { id: "par_1" } },
      });
      (prisma.invoice.updateMany as jest.Mock).mockResolvedValue({ count: 1 });
      (prisma.invoice.findUnique as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce({ id: "inv_open" });
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        id: "pa_open",
        settlementChannel: "STRIPE",
        collectionMode: null,
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_connect",
        receipt_url: "receipt-connect",
      });
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: { id: "inv_open" },
        paymentAttempt: { id: "pa_open" },
        payment: { id: "pay_open" },
        balanceAfterPayment: 0,
        paidToDate: 10,
        appliedAmount: 10,
      });

      await StripeService.handleWebhookEvent({
        id: "evt_1",
        type: "payment_intent.succeeded",
        account: "acct_connect_1",
        data: {
          object: {
            id: "pi_connect_1",
            currency: "usd",
            latest_charge: "ch_connect",
            metadata: {
              type: "APPOINTMENT_BOOKING",
              appointmentId: "appt_1",
            },
          },
        },
      } as any);

      expect(mStripe.charges.retrieve).toHaveBeenCalledWith(
        "ch_connect",
        undefined,
        { stripeAccount: "acct_connect_1" },
      );
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_open",
          paymentIntentId: "pi_connect_1",
          chargeId: "ch_connect",
        }),
      );
    });

    it("ignores checkout-session invoice payment_intent events in postgres mode", async () => {
      const originalReadFromPostgres = process.env.READ_FROM_POSTGRES;
      process.env.READ_FROM_POSTGRES = "true";

      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "IGNORED",
        invoice: { id: "inv_checkout" },
      });

      await StripeService._handleInvoicePayment({
        id: "pi_checkout",
        metadata: { invoiceId: "inv_checkout" },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_checkout",
          paymentIntentId: "pi_checkout",
        }),
      );

      process.env.READ_FROM_POSTGRES = originalReadFromPostgres;
    });

    it("handles subscription and invoice checkout", async () => {
      mStripe.subscriptions.retrieve.mockResolvedValueOnce({
        id: "sub_1",
        status: "active",
        cancel_at_period_end: false,
        items: {
          data: [
            {
              id: "item_1",
              quantity: 2,
              current_period_start: 1,
              current_period_end: 2,
              price: {
                id: "price_1",
                recurring: { interval: "month" },
                product: "prod_1",
              },
            },
          ],
        },
      });

      await StripeService._handleSubscriptionCheckout({
        customer: "cus_1",
        subscription: "sub_1",
        livemode: false,
      } as any);

      (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "inv_1",
        status: "PENDING",
        paymentCollectionMethod: "PAYMENT_LINK",
        appointmentId: "appt_1",
        parentId: "par_1",
        totalAmount: 10,
        currency: "usd",
      });
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: "par_1",
          totalAmount: 10,
          currency: "usd",
        },
      });

      await StripeService._handleInvoiceCheckout({
        id: "cs_1",
        payment_status: "paid",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(
        FinanceSubscriptionService.recordStripeSubscriptionCheckoutCompleted,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          customerId: "cus_1",
          session: expect.objectContaining({
            customer: "cus_1",
            subscription: "sub_1",
          }),
          subscription: expect.objectContaining({
            id: "sub_1",
          }),
        }),
      );
      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_1",
          sessionId: "cs_1",
        }),
      );
      expect(NotificationService.sendToUser).toHaveBeenCalled();
    });

    it("does not notify the parent again when the checkout session is replayed", async () => {
      // Stripe redelivers whenever it does not receive a 2xx, including when the
      // response was simply lost. A replay settles nothing new, so telling the
      // pet parent their payment succeeded a second time is wrong.
      (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "inv_replay",
        paymentCollectionMethod: "PAYMENT_LINK",
        appointmentId: "appt_1",
        parentId: "par_1",
        totalAmount: 10,
        currency: "usd",
      });
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        replayed: true,
        invoice: {
          id: "inv_replay",
          parentId: "par_1",
          totalAmount: 10,
          currency: "usd",
        },
      });

      await StripeService._handleInvoiceCheckout({
        id: "cs_replay",
        payment_status: "paid",
        metadata: { invoiceId: "inv_replay" },
      } as any);

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalled();
      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });
  });

  describe("getAccountStatus missing organisation", () => {
    it("throws when the organisation row is missing", async () => {
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await expect(
        StripeService.getAccountStatus("org_missing"),
      ).rejects.toThrow("Organistaion not found");
    });
  });

  describe("createPaymentIntentForAppointment guards", () => {
    it("throws when the appointment status does not allow payment", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "CANCELLED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        patient: { id: "comp_1" },
      });

      await expect(
        StripeService.createPaymentIntentForAppointment("appt_1"),
      ).rejects.toThrow("Appointment does not allow payment");
    });

    it("throws when the service row is missing", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        patient: { id: "comp_1" },
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await expect(
        StripeService.createPaymentIntentForAppointment("appt_1"),
      ).rejects.toThrow("Service not found");
    });

    it("throws when the organisation has no Stripe account (UPCOMING status)", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "UPCOMING",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        patient: { id: "comp_1" },
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_1",
        cost: 50,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: null,
      });

      await expect(
        StripeService.createPaymentIntentForAppointment("appt_1"),
      ).rejects.toThrow("Organisation has no Stripe account");
    });
  });

  describe("handleWebhookEvent dispatch", () => {
    it("routes payment_intent.payment_failed to the failure handler", async () => {
      (
        FinancePaymentService.handleInvoicePaymentFailed as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED" });

      await StripeService.handleWebhookEvent({
        type: "payment_intent.payment_failed",
        data: { object: { id: "pi_x", metadata: {} } },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentFailed,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ paymentIntentId: "pi_x" }),
      );
    });

    it("routes charge.refunded to the refund handler", async () => {
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED", invoice: {} });

      await StripeService.handleWebhookEvent({
        type: "charge.refunded",
        data: {
          object: {
            id: "ch_x",
            amount: 500,
            currency: "usd",
            payment_intent: "pi_x",
            metadata: { invoiceId: "inv_x" },
          },
        },
      } as any);

      expect(
        FinancePaymentService.markInvoiceRefundedFromWebhook,
      ).toHaveBeenCalled();
    });

    it("routes account.updated to the connect handler", async () => {
      (
        prisma.organizationBilling.updateMany as jest.Mock
      ).mockResolvedValueOnce({});

      await StripeService.handleWebhookEvent({
        type: "account.updated",
        data: {
          object: {
            id: "acct_x",
            charges_enabled: false,
            payouts_enabled: false,
          },
        },
      } as any);

      expect(prisma.organizationBilling.updateMany).toHaveBeenCalled();
    });

    it("routes checkout.session.completed in subscription mode", async () => {
      mStripe.subscriptions.retrieve.mockResolvedValueOnce({ id: "sub_x" });

      await StripeService.handleWebhookEvent({
        type: "checkout.session.completed",
        data: {
          object: {
            mode: "subscription",
            customer: "cus_x",
            subscription: "sub_x",
          },
        },
      } as any);

      expect(
        FinanceSubscriptionService.recordStripeSubscriptionCheckoutCompleted,
      ).toHaveBeenCalled();
    });

    it("routes checkout.session.completed in payment mode with connected account", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED", invoice: {} });

      await StripeService.handleWebhookEvent({
        type: "checkout.session.completed",
        account: "acct_conn",
        data: {
          object: {
            id: "cs_x",
            mode: "payment",
            payment_status: "paid",
            metadata: { invoiceId: "inv_x" },
          },
        },
      } as any);

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_x",
          connectedAccountId: "acct_conn",
        }),
      );
    });

    it("ignores checkout.session.completed with an unhandled mode", async () => {
      await StripeService.handleWebhookEvent({
        type: "checkout.session.completed",
        data: { object: { mode: "setup" } },
      } as any);

      expect(
        FinanceSubscriptionService.recordStripeSubscriptionCheckoutCompleted,
      ).not.toHaveBeenCalled();
      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).not.toHaveBeenCalled();
    });

    it("routes customer.subscription.updated", async () => {
      await StripeService.handleWebhookEvent({
        type: "customer.subscription.updated",
        data: { object: { id: "sub_x" } },
      } as any);

      expect(
        FinanceSubscriptionService.recordStripeSubscriptionUpdated,
      ).toHaveBeenCalledWith(expect.objectContaining({ id: "sub_x" }));
    });

    it("routes customer.subscription.deleted and ignores non-string account fields", async () => {
      await StripeService.handleWebhookEvent({
        type: "customer.subscription.deleted",
        account: 123,
        data: { object: { id: "sub_x" } },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionDeleted,
      ).toHaveBeenCalledWith("sub_x");
    });

    it("routes invoice.paid", async () => {
      await StripeService.handleWebhookEvent({
        type: "invoice.paid",
        data: {
          object: { id: "in_x", lines: { data: [{ subscription: "sub_x" }] } },
        },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoicePaid,
      ).toHaveBeenCalledWith({ subscriptionId: "sub_x", invoiceId: "in_x" });
    });

    it("routes invoice.payment_failed", async () => {
      await StripeService.handleWebhookEvent({
        type: "invoice.payment_failed",
        data: {
          object: { id: "in_x", lines: { data: [{ subscription: "sub_x" }] } },
        },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed,
      ).toHaveBeenCalledWith({ subscriptionId: "sub_x", invoiceId: "in_x" });
    });

    it("logs unhandled Stripe event types without throwing", async () => {
      await StripeService.handleWebhookEvent({
        type: "customer.created",
        data: { object: {} },
      } as any);

      expect(logger.info).toHaveBeenCalledWith(
        "Unhandled Stripe event: customer.created",
      );
    });
  });

  describe("_handlePaymentSucceeded routing", () => {
    it("ignores events missing metadata.type", async () => {
      await StripeService._handlePaymentSucceeded({
        id: "pi_1",
        metadata: {},
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        "payment_intent.succeeded missing metadata.type",
      );
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).not.toHaveBeenCalled();
    });

    it("logs unknown payment types", async () => {
      await StripeService._handlePaymentSucceeded({
        id: "pi_1",
        metadata: { type: "MYSTERY" },
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        "Unknown payment type in metadata",
      );
    });

    it("routes INVOICE_PAYMENT to the invoice handler", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED", invoice: {} });

      await StripeService._handlePaymentSucceeded({
        id: "pi_1",
        latest_charge: null,
        metadata: { type: "INVOICE_PAYMENT", invoiceId: "inv_1" },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(expect.objectContaining({ invoiceId: "inv_1" }));
    });
  });

  describe("_handleInvoicePayment captured amount and result branches", () => {
    it("ignores payment intents without an invoiceId", async () => {
      await StripeService._handleInvoicePayment({
        id: "pi_1",
        metadata: {},
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).not.toHaveBeenCalled();
    });

    it("resolves the captured amount from the charge (positive path)", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: "p",
          totalAmount: 50,
          currency: "usd",
        },
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "r",
        amount_captured: 5000,
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: "ch_1",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ amount: 50, chargeId: "ch_1" }),
      );
      expect(logger.info).toHaveBeenCalledWith("Invoice inv_1 marked PAID");
    });

    it("keeps a zero-decimal captured amount unscaled", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_jpy",
          parentId: "p",
          totalAmount: 5000,
          currency: "jpy",
        },
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_jpy",
        receipt_url: "r",
        amount_captured: 5000,
        currency: "jpy",
      });

      await StripeService._handleInvoicePayment({
        id: "pi_jpy",
        currency: "jpy",
        latest_charge: "ch_jpy",
        metadata: { invoiceId: "inv_jpy" },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(expect.objectContaining({ amount: 5000 }));
    });

    it("falls back to amount_received when there is no charge", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: "p",
          totalAmount: 30,
          currency: "usd",
        },
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: null,
        amount_received: 3000,
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(mStripe.charges.retrieve).not.toHaveBeenCalled();
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ amount: 30, chargeId: null }),
      );
    });

    it("reports a null captured amount when a charge captured nothing", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({
        action: "MISSING_AMOUNT",
        invoice: { id: "inv_1" },
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
        amount_captured: 0,
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        latest_charge: "ch_1",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(expect.objectContaining({ amount: null }));
      expect(logger.error).toHaveBeenCalledWith(
        "Invoice inv_1 payment rejected: no captured amount reported",
      );
    });

    it("logs when the invoice was already refunded", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "REFUNDED", invoice: { id: "inv_1" } });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        latest_charge: "ch_1",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(logger.warn).toHaveBeenCalledWith(
        "Invoice inv_1 refunded from payment-intent webhook",
      );
    });

    it("logs when the event account does not match the invoice organisation", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "ACCOUNT_MISMATCH" });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });

      await StripeService._handleInvoicePayment({
        id: "pi_1",
        latest_charge: "ch_1",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        "Invoice inv_1 payment rejected: event account does not match the invoice organisation",
      );
    });
  });

  describe("_handlePaymentFailed", () => {
    it("does not warn when the failure was not applied", async () => {
      (
        FinancePaymentService.handleInvoicePaymentFailed as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED" });

      await StripeService._handlePaymentFailed({
        id: "pi_1",
        metadata: { invoiceId: "inv_1", appointmentId: "appt_1" },
      } as any);

      expect(logger.warn).not.toHaveBeenCalled();
    });
  });

  describe("_handleInvoicePayment NO_INVOICE", () => {
    it("logs when a captured intent names an invoice that cannot be found", async () => {
      /*
       * The charge is captured and nothing was marked paid, so the books show it
       * outstanding. ALREADY_PAID and IGNORED are replays; this is not.
       *
       * `metadata.invoiceId` must be set: the handler returns at
       * stripe.service.ts:918 without it, so NO_INVOICE is only reachable when
       * the intent names an invoice the lookup then fails to match.
       */
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "NO_INVOICE" });

      await StripeService._handleInvoicePayment({
        id: "pi_orphan",
        metadata: { invoiceId: "inv_missing" },
        currency: "usd",
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining("pi_orphan"),
      );
    });
  });

  describe("_handleRefund guards", () => {
    it("passes the provider refund occurrence to every invoice refund movement", async () => {
      const occurredAt = new Date("2026-09-15T10:30:00.000Z");
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({ action: "ALREADY_REFUNDED", invoice: {} });

      await StripeService._handleRefund({
        id: "ch_dated",
        payment_intent: "pi_dated",
        amount: 500,
        amount_refunded: 500,
        currency: "usd",
        metadata: { invoiceId: "inv_dated" },
        refunds: {
          data: [
            {
              id: "re_dated",
              charge: "ch_dated",
              amount: 500,
              currency: "usd",
              created: occurredAt.getTime() / 1000,
              status: "succeeded",
            },
          ],
          has_more: false,
        },
      } as any);

      expect(
        FinancePaymentService.markInvoiceRefundedFromWebhook,
      ).toHaveBeenCalledWith(expect.objectContaining({ occurredAt }));
    });

    it("keeps zero-decimal refund ledger and notification amounts unscaled", async () => {
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({
        action: "REFUNDED",
        invoice: { id: "inv_jpy", parentId: "par_jpy" },
      });

      await StripeService._handleRefund({
        id: "ch_jpy",
        payment_intent: "pi_jpy",
        amount: 1000,
        amount_refunded: 1000,
        currency: "jpy",
        metadata: { invoiceId: "inv_jpy" },
      } as any);

      expect(
        FinancePaymentService.markInvoiceRefundedFromWebhook,
      ).toHaveBeenCalledWith(expect.objectContaining({ amount: 1000 }));
      expect(NotificationTemplates.Payment.REFUND_ISSUED).toHaveBeenCalledWith(
        1000,
        "jpy",
      );
    });

    it("logs loudly when a refund matches no invoice", async () => {
      /*
       * The customer has their money back and no invoice moved to REFUNDED, so
       * the books still read PAID. This used to return in silence, and Stripe
       * was answered 200 either way.
       */
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({ action: "NO_INVOICE" });

      await StripeService._handleRefund({
        id: "ch_orphan",
        payment_intent: "pi_orphan",
        amount: 500,
        amount_refunded: 500,
        currency: "usd",
        metadata: {},
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining("ch_orphan"),
      );
      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });

    it("stays quiet on a replayed refund, which is a genuine idempotency case", async () => {
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({
        action: "ALREADY_REFUNDED",
        invoice: { id: "inv_1", parentId: "par_1" },
      });

      await StripeService._handleRefund({
        id: "ch_1",
        payment_intent: "pi_1",
        amount: 500,
        amount_refunded: 500,
        currency: "usd",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(logger.error).not.toHaveBeenCalled();
    });

    it("returns without notifying when the refund was not applied", async () => {
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({
        action: "IGNORED",
        invoice: { id: "inv_1", parentId: "par_1" },
      });

      await StripeService._handleRefund({
        id: "ch_1",
        payment_intent: "pi_1",
        amount: 500,
        amount_refunded: 500,
        currency: "usd",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });

    it("returns without notifying when the refunded invoice has no parent", async () => {
      (
        FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
      ).mockResolvedValueOnce({
        action: "REFUNDED",
        invoice: { id: "inv_1", parentId: null },
      });

      await StripeService._handleRefund({
        id: "ch_1",
        payment_intent: null,
        amount: 500,
        amount_refunded: 500,
        currency: "usd",
        refunded: true,
        metadata: {},
      } as any);

      expect(
        FinancePaymentService.markInvoiceRefundedFromWebhook,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          paymentIntentId: null,
          reason: "Refunded via Stripe",
        }),
      );
      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });
  });

  describe("_handleInvoicePaid / _handleInvoicePaymentFailed subscription resolution", () => {
    it("resolves the subscription id from an object and a null invoice id", async () => {
      await StripeService._handleInvoicePaid({
        id: null,
        lines: { data: [{ subscription: { id: "sub_obj" } }] },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoicePaid,
      ).toHaveBeenCalledWith({ subscriptionId: "sub_obj", invoiceId: null });
    });

    it("ignores paid invoices with no subscription", async () => {
      await StripeService._handleInvoicePaid({
        id: "in_1",
        lines: { data: [{}] },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoicePaid,
      ).not.toHaveBeenCalled();
    });

    it("resolves the subscription id from an object for failed invoices", async () => {
      await StripeService._handleInvoicePaymentFailed({
        id: "in_1",
        lines: { data: [{ subscription: { id: "sub_obj" } }] },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed,
      ).toHaveBeenCalledWith({ subscriptionId: "sub_obj", invoiceId: "in_1" });
    });

    it("ignores failed invoices with no subscription", async () => {
      await StripeService._handleInvoicePaymentFailed({
        id: "in_1",
        lines: { data: [] },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed,
      ).not.toHaveBeenCalled();
    });
  });

  describe("_handleAccountUpdated fallbacks", () => {
    it.each([
      ["id", { id: { not: null } }],
      ["currency", { default_currency: { set: "usd" } }],
      ["charges", { charges_enabled: { set: true } }],
      ["payouts", { payouts_enabled: { set: true } }],
      [
        "disabled reason",
        { requirements: { disabled_reason: { set: "other" } } },
      ],
      [
        "current requirements",
        { requirements: { currently_due: [{ not: null }] } },
      ],
      [
        "future requirements",
        { requirements: { eventually_due: [{ not: null }] } },
      ],
      ["past requirements", { requirements: { past_due: [{ not: null }] } }],
      [
        "pending requirements",
        { requirements: { pending_verification: [{ not: null }] } },
      ],
      ["error code", { requirements: { errors: [{ code: { not: null } }] } }],
      [
        "error reason",
        { requirements: { errors: [{ reason: { not: null } }] } },
      ],
      [
        "error requirement",
        { requirements: { errors: [{ requirement: { not: null } }] } },
      ],
    ])(
      "rejects malformed account %s before changing billing details",
      async (_name, changed) => {
        await expect(
          StripeService._handleAccountUpdated({
            id: "acct_valid",
            ...changed,
          } as unknown as Parameters<
            typeof StripeService._handleAccountUpdated
          >[0]),
        ).rejects.toThrow();
        expect(prisma.organizationBilling.updateMany).not.toHaveBeenCalled();
      },
    );

    it("replays account snapshots idempotently with absolute values", async () => {
      const account = {
        id: "acct_replay",
        charges_enabled: true,
        payouts_enabled: false,
        default_currency: "eur",
        requirements: {
          currently_due: ["bank_account"],
          eventually_due: [],
          past_due: [],
          pending_verification: [],
          errors: [],
        },
      } as any;

      await StripeService._handleAccountUpdated(account);
      await StripeService._handleAccountUpdated(account);

      const firstWrite = (prisma.organizationBilling.updateMany as jest.Mock)
        .mock.calls[0][0];
      const secondWrite = (prisma.organizationBilling.updateMany as jest.Mock)
        .mock.calls[1][0];

      expect(prisma.organizationBilling.updateMany).toHaveBeenCalledTimes(2);
      expect(secondWrite).toEqual(firstWrite);
      expect(firstWrite.data).toEqual(
        expect.objectContaining({
          canAcceptPayments: false,
          connectChargesEnabled: true,
          connectPayoutsEnabled: false,
          currency: "eur",
        }),
      );
    });

    it("defaults enablement fields when the account omits them", async () => {
      (
        prisma.organizationBilling.updateMany as jest.Mock
      ).mockResolvedValueOnce({});

      await StripeService._handleAccountUpdated({ id: "acct_x" } as any);

      expect(prisma.organizationBilling.updateMany).toHaveBeenCalledWith(
        expect.objectContaining({
          where: { connectAccountId: "acct_x" },
          data: expect.objectContaining({
            canAcceptPayments: false,
            connectChargesEnabled: false,
            connectPayoutsEnabled: false,
          }),
        }),
      );
    });

    it("stores the disabled reason and requirements when present", async () => {
      (
        prisma.organizationBilling.updateMany as jest.Mock
      ).mockResolvedValueOnce({});

      await StripeService._handleAccountUpdated({
        id: "acct_y",
        charges_enabled: true,
        payouts_enabled: false,
        default_currency: "eur",
        requirements: {
          disabled_reason: "requirements.past_due",
          currently_due: ["x"],
          eventually_due: ["y"],
          past_due: ["z"],
          pending_verification: ["w"],
          errors: [{ reason: "r" }],
        },
      } as any);

      expect(prisma.organizationBilling.updateMany).toHaveBeenCalledWith(
        expect.objectContaining({
          data: expect.objectContaining({
            canAcceptPayments: false,
            connectDisabledReason: "requirements.past_due",
            currency: "eur",
          }),
        }),
      );
    });
  });

  describe("_handleCheckoutCompleted subscription guard", () => {
    it("ignores subscription checkouts missing the customer or subscription", async () => {
      await StripeService._handleSubscriptionCheckout({
        customer: null,
        subscription: "sub_1",
      } as any);

      expect(mStripe.subscriptions.retrieve).not.toHaveBeenCalled();
      expect(
        FinanceSubscriptionService.recordStripeSubscriptionCheckoutCompleted,
      ).not.toHaveBeenCalled();
    });
  });

  describe("_handleInvoiceCheckout payment status gate", () => {
    // `checkout.session.completed` fires when the checkout finished, not when the
    // money arrived. A delayed payment method leaves payment_status `unpaid` and
    // settles later, so acting on the completion event alone marked the invoice
    // paid before any funds existed.
    it.each(["unpaid", undefined])(
      "ignores a session whose payment_status is %s",
      async (paymentStatus) => {
        await StripeService._handleInvoiceCheckout({
          id: "cs_pending",
          payment_status: paymentStatus,
          metadata: { invoiceId: "inv_1" },
        } as never);

        expect(
          FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
        ).not.toHaveBeenCalled();
      },
    );

    it("settles a zero-total session that needed no payment", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED", invoice: { id: "inv_1" } });

      await StripeService._handleInvoiceCheckout({
        id: "cs_free",
        payment_status: "no_payment_required",
        metadata: { invoiceId: "inv_1" },
      } as never);

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalled();
    });
  });

  describe("_handleInvoiceCheckout result branches", () => {
    it("ignores sessions without an invoiceId", async () => {
      await StripeService._handleInvoiceCheckout({
        id: "cs_1",
        metadata: {},
      } as any);

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).not.toHaveBeenCalled();
    });

    it("returns on a REFUNDED checkout result", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "REFUNDED",
        invoice: { id: "inv_1", parentId: "par_1" },
      });

      await StripeService._handleInvoiceCheckout({
        id: "cs_1",
        payment_status: "paid",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });

    it("returns when a paid checkout invoice has no parent", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: null,
          totalAmount: 10,
          currency: "usd",
        },
      });

      await StripeService._handleInvoiceCheckout({
        id: "cs_1",
        payment_status: "paid",
        metadata: { invoiceId: "inv_1" },
      } as any);

      expect(NotificationService.sendToUser).not.toHaveBeenCalled();
    });

    it("forwards computed amounts and notifies on a paid checkout", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "PAID",
        invoice: {
          id: "inv_1",
          parentId: "par_1",
          totalAmount: 100,
          currency: "usd",
        },
      });

      await StripeService._handleInvoiceCheckout(
        {
          id: "cs_1",
          payment_status: "paid",
          payment_intent: "pi_1",
          currency: "usd",
          amount_subtotal: 9000,
          amount_total: 10000,
          total_details: { amount_tax: 1000 },
          automatic_tax: { status: "complete" },
          metadata: { invoiceId: "inv_1" },
        } as any,
        "acct_conn",
      );

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          invoiceId: "inv_1",
          sessionId: "cs_1",
          connectedAccountId: "acct_conn",
          paymentIntentId: "pi_1",
          amountSubtotal: 90,
          amountTotal: 100,
          amountTax: 10,
          automaticTaxStatus: "complete",
        }),
      );
      expect(NotificationService.sendToUser).toHaveBeenCalledWith(
        "par_1",
        "mock-success-payload",
      );
    });

    it("keeps zero-decimal checkout subtotal, total, and tax unscaled", async () => {
      (
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted as jest.Mock
      ).mockResolvedValueOnce({
        action: "IGNORED",
        invoice: { id: "inv_jpy" },
      });

      await StripeService._handleInvoiceCheckout({
        id: "cs_jpy",
        payment_status: "paid",
        currency: "jpy",
        amount_subtotal: 9000,
        amount_total: 10000,
        total_details: { amount_tax: 1000 },
        metadata: { invoiceId: "inv_jpy" },
      } as any);

      expect(
        FinancePaymentService.handleInvoiceCheckoutSessionCompleted,
      ).toHaveBeenCalledWith(
        expect.objectContaining({
          amountSubtotal: 9000,
          amountTotal: 10000,
          amountTax: 1000,
        }),
      );
    });
  });

  describe("_handleAppointmentBookingPayment guards", () => {
    it("ignores events without an appointmentId", async () => {
      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        metadata: {},
      } as any);

      expect(prisma.appointment.findUnique).not.toHaveBeenCalled();
    });

    it("ignores events when the appointment is gone, and says so", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(prisma.invoice.findUnique).not.toHaveBeenCalled();
      // The charge is captured either way; a silent return loses it.
      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining("no longer exists"),
      );
    });

    it("logs when the service behind the appointment has been deleted", async () => {
      /*
       * Reachable in production: deleting a speciality hard-deletes its
       * services, and a booking payment can be in flight across that (3DS, a
       * resumed checkout, a delayed payment method). Stripe captures the money,
       * no invoice can be minted, and this used to return in silence.
       */
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "service_gone" },
        organisationId: "org_1",
        patient: {},
      });
      (prisma.invoice.findFirst as jest.Mock).mockResolvedValue(null);
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining("service_gone"),
      );
      expect(prisma.invoice.create).not.toHaveBeenCalled();
    });

    const bookingAppointment = () =>
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        patient: { id: "c" },
      });

    const bookingService = () =>
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "svc_1",
        name: "Checkup",
        description: "desc",
        cost: 25,
      });

    const bookingEvent = {
      id: "pi_1",
      currency: "usd",
      latest_charge: "ch_1",
      metadata: { appointmentId: "appt_1" },
    };

    it.each(["appointment", "payment"])(
      "rejects non-string booking %s details",
      async (field) => {
        bookingAppointment();
        (prisma.invoice.findUnique as jest.Mock).mockResolvedValue(null);
        (prisma.invoice.updateMany as jest.Mock).mockResolvedValue({
          count: 0,
        });
        const event =
          field === "appointment"
            ? { ...bookingEvent, metadata: { appointmentId: { not: null } } }
            : { ...bookingEvent, id: { not: null } };
        await expect(
          StripeService._handleAppointmentBookingPayment(
            event as unknown as Parameters<
              typeof StripeService._handleAppointmentBookingPayment
            >[0],
          ),
        ).rejects.toThrow();
        expect(prisma.invoice.updateMany).not.toHaveBeenCalled();
      },
    );

    it("no-ops when an invoice is already bound to this payment intent", async () => {
      // The replay case. Stripe redelivers on any non-2xx and nothing upstream
      // deduplicates by event id, so this is the ordinary path for a retry, not
      // an edge case.
      bookingAppointment();
      (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "inv_bound",
      });

      await StripeService._handleAppointmentBookingPayment(bookingEvent as any);

      expect(prisma.invoice.findUnique).toHaveBeenCalledWith({
        where: { providerPaymentIntentId: "pi_1" },
        select: { id: true },
      });
      expect(prisma.invoice.updateMany).not.toHaveBeenCalled();
      expect(prisma.invoice.create).not.toHaveBeenCalled();
      expect(mStripe.charges.retrieve).not.toHaveBeenCalled();
    });

    it("stamps the payment intent on the invoice it mints", async () => {
      // Without this assertion the whole guarantee can be deleted by removing one
      // line: a unique index over a column nothing ever writes enforces nothing,
      // and every other test here would stay green.
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
        id: "inv_new",
      });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "receipt",
      });

      await StripeService._handleAppointmentBookingPayment(bookingEvent as any);

      expect(prisma.invoice.create).toHaveBeenCalledWith(
        expect.objectContaining({
          data: expect.objectContaining({ providerPaymentIntentId: "pi_1" }),
        }),
      );
    });

    it("settles nothing when it loses the race for the payment intent", async () => {
      // Postgres raises 23505 only after the winner commits, so this re-read
      // cannot miss it. The winner settles; this delivery must not.
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockRejectedValueOnce({
        code: "P2002",
      });
      (prisma.invoice.findUnique as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce({ id: "inv_winner" });

      await StripeService._handleAppointmentBookingPayment(bookingEvent as any);

      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).not.toHaveBeenCalled();
      expect(mStripe.charges.retrieve).not.toHaveBeenCalled();
    });

    it("logs and returns when the appointment key blocks a second intent", async () => {
      // A collision that is NOT on the intent means the appointment already has
      // an invoice. Throwing would answer non-2xx and buy an endless Stripe retry
      // of an event that cannot succeed while that index stands.
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockRejectedValueOnce({
        code: "P2002",
      });

      await expect(
        StripeService._handleAppointmentBookingPayment(bookingEvent as any),
      ).resolves.toBeUndefined();

      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining("could not be recorded"),
        expect.anything(),
      );
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).not.toHaveBeenCalled();
    });

    it("rethrows a create failure that is not a unique violation", async () => {
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockRejectedValueOnce(
        new Error("connection reset"),
      );

      await expect(
        StripeService._handleAppointmentBookingPayment(bookingEvent as any),
      ).rejects.toThrow("connection reset");
    });

    it("settles from an expanded charge without a second round trip", async () => {
      // latest_charge is string | Charge | null. When the intent was expanded it
      // IS the charge, so treating anything non-string as absent skipped
      // settlement on a payment that had already been captured.
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
        id: "inv_new",
      });

      const handling = StripeService._handleAppointmentBookingPayment({
        ...bookingEvent,
        latest_charge: { id: "ch_expanded", receipt_url: "receipt" },
      } as any);
      expect(handling).toBeInstanceOf(Promise);
      await handling;

      expect(mStripe.charges.retrieve).not.toHaveBeenCalled();
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ chargeId: "ch_expanded" }),
      );
    });

    it("does not settle when the intent carries no usable charge id", async () => {
      bookingAppointment();
      bookingService();
      (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
        id: "inv_new",
      });

      await StripeService._handleAppointmentBookingPayment({
        ...bookingEvent,
        latest_charge: null,
      } as any);

      expect(mStripe.charges.retrieve).not.toHaveBeenCalled();
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).not.toHaveBeenCalled();
    });

    it("stops when the appointment service ref is unusable", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: null,
        organisationId: "org_1",
        patient: { id: "c" },
      });
      (prisma.invoice.findFirst as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce(null);
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: "ch_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(prisma.invoice.create).not.toHaveBeenCalled();
    });

    it("stops when the service row is missing", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        patient: { id: "c" },
      });
      (prisma.invoice.findFirst as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce(null);
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce(null);

      await StripeService._handleAppointmentBookingPayment({
        id: "pi_1",
        currency: "usd",
        latest_charge: "ch_1",
        metadata: { appointmentId: "appt_1" },
      } as any);

      expect(prisma.invoice.create).not.toHaveBeenCalled();
    });
  });

  describe("_refundByPaymentIntentId", () => {
    it("delegates to the finance refund helper", async () => {
      (
        FinancePaymentService.refundPaymentIntent as jest.Mock
      ).mockResolvedValueOnce(undefined);

      await StripeService._refundByPaymentIntentId("pi_1");

      expect(FinancePaymentService.refundPaymentIntent).toHaveBeenCalledWith(
        "pi_1",
      );
    });

    it("swallows and logs errors from the refund helper", async () => {
      const boom = new Error("boom");
      (
        FinancePaymentService.refundPaymentIntent as jest.Mock
      ).mockRejectedValueOnce(boom);

      await expect(
        StripeService._refundByPaymentIntentId("pi_1"),
      ).resolves.toBeUndefined();

      expect(logger.error).toHaveBeenCalledWith(
        "Failed to auto-refund payment intent",
        "pi_1",
        boom,
      );
    });
  });

  describe("verifyWebhookWithSecret guards", () => {
    it("throws when the signature header is missing", () => {
      expect(() =>
        StripeService.verifyWebhookWithSecret(
          Buffer.from("p"),
          undefined,
          "whsec",
        ),
      ).toThrow("Missing Stripe signature header");
    });

    it("rejects array signature headers", () => {
      expect(() =>
        StripeService.verifyWebhookWithSecret(
          Buffer.from("p"),
          ["a", "b"],
          "whsec",
        ),
      ).toThrow("Invalid Stripe signature header format");
    });

    it("throws when the webhook secret is not configured", () => {
      expect(() =>
        StripeService.verifyWebhookWithSecret(
          Buffer.from("p"),
          "sig",
          undefined,
        ),
      ).toThrow("Stripe webhook secret is not configured");
    });
  });

  describe("refundPaymentIntent guard", () => {
    it("throws when no attempt binds the payment intent", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockReset();
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce(
        null,
      );

      await expect(StripeService.refundPaymentIntent("pi_x")).rejects.toThrow(
        "Invoice not found",
      );
    });
  });

  describe("connected-account and fallback branches", () => {
    it("retrieves a payment intent without a connected account", async () => {
      (prisma.paymentAttempt.findFirst as jest.Mock).mockReset();
      (prisma.paymentAttempt.findFirst as jest.Mock).mockResolvedValueOnce({
        invoice: { id: "inv_1", organisationId: "org_1", parentId: "p" },
      });
      (resolveStripeConnectedAccountId as jest.Mock).mockResolvedValueOnce(
        null,
      );
      mStripe.paymentIntents.retrieve.mockResolvedValueOnce({ id: "pi_1" });

      await StripeService.retrievePaymentIntent("pi_1", {
        organisationId: "org_1",
      });

      expect(mStripe.paymentIntents.retrieve).toHaveBeenCalledWith(
        "pi_1",
        {},
        {},
      );
    });

    it("returns a zero total when the checkout session has no amount", async () => {
      mStripe.checkout.sessions.retrieve.mockResolvedValueOnce({
        payment_status: "unpaid",
        amount_total: null,
      });

      const result = await StripeService.retrieveCheckoutSession("sess_z");
      expect(result).toEqual({ status: "unpaid", total: 0 });
    });

    it("defaults the connect account id to empty string when it is null", async () => {
      (
        FinanceSubscriptionService.prepareBusinessCheckoutSession as jest.Mock
      ).mockResolvedValueOnce({
        orgName: "Org",
        connectAccountId: null,
        externalCustomerId: null,
        priceId: "price_month_mock",
        seats: 1,
        canAcceptPayments: true,
      });
      mStripe.customers.create.mockResolvedValueOnce({ id: "cus_null" });
      mStripe.checkout.sessions.create.mockResolvedValueOnce({
        url: "http://x",
      });

      const result = await StripeService.createBusinessCheckoutSession(
        "org_1",
        "month",
      );

      expect(result).toEqual({ url: "http://x" });
      expect(mStripe.customers.create).toHaveBeenCalledWith(
        expect.objectContaining({
          metadata: expect.objectContaining({ connectAccountId: "" }),
        }),
      );
      expect(mStripe.checkout.sessions.create).toHaveBeenCalledWith(
        expect.objectContaining({
          subscription_data: expect.objectContaining({
            metadata: expect.objectContaining({ connectAccountId: "" }),
          }),
        }),
      );
    });

    it("creates a payment intent when the appointment has no patient refs", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        status: "REQUESTED",
        organisationId: "org_1",
        appointmentType: { id: "service_1" },
        patient: null,
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "service_1",
        cost: 100,
      });
      (prisma.organization.findUnique as jest.Mock).mockResolvedValueOnce({
        stripeAccountId: "acct_1",
      });
      mStripe.paymentIntents.create.mockResolvedValueOnce({
        id: "pi_np",
        client_secret: "cs_np",
      });

      await StripeService.createPaymentIntentForAppointment("appt_1");

      expect(mStripe.paymentIntents.create).toHaveBeenCalledWith(
        expect.objectContaining({
          metadata: expect.objectContaining({ parentId: "", patientId: "" }),
        }),
        { stripeAccount: "acct_1" },
      );
    });

    it("retrieves the invoice charge on the connected account", async () => {
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "IGNORED", invoice: {} });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: "r",
        amount_captured: 100,
      });

      await StripeService._handleInvoicePayment(
        {
          id: "pi_1",
          currency: "usd",
          latest_charge: "ch_1",
          metadata: { invoiceId: "inv_1" },
        } as any,
        "acct_conn",
      );

      expect(mStripe.charges.retrieve).toHaveBeenCalledWith("ch_1", undefined, {
        stripeAccount: "acct_conn",
      });
    });

    it("passes a null invoice id when a failed subscription invoice has none", async () => {
      await StripeService._handleInvoicePaymentFailed({
        id: null,
        lines: { data: [{ subscription: "sub_x" }] },
      } as any);

      expect(
        FinanceSubscriptionService.recordSubscriptionInvoiceFailed,
      ).toHaveBeenCalledWith({ subscriptionId: "sub_x", invoiceId: null });
    });

    it("settles an open appointment invoice with null fallbacks on a connected account", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        companion: {},
      });
      (prisma.invoice.updateMany as jest.Mock).mockResolvedValue({ count: 1 });
      (prisma.invoice.findUnique as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce({ id: "inv_open" });
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "PAID", invoice: { id: "inv_open" } });

      await StripeService._handleAppointmentBookingPayment(
        {
          id: "pi_1",
          latest_charge: "ch_1",
          metadata: { appointmentId: "appt_1" },
        } as any,
        "acct_conn",
      );

      expect(mStripe.charges.retrieve).toHaveBeenCalledWith("ch_1", undefined, {
        stripeAccount: "acct_conn",
      });
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ receiptUrl: null, currency: null }),
      );
    });

    it("creates a paid appointment invoice with fallback fields on a connected account", async () => {
      (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "appt_1",
        appointmentType: { id: "svc_1" },
        organisationId: "org_1",
        companion: {},
      });
      (prisma.invoice.findFirst as jest.Mock)
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce(null);
      mStripe.charges.retrieve.mockResolvedValueOnce({
        id: "ch_1",
        receipt_url: null,
      });
      (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
        id: "svc_1",
        name: "Checkup",
        description: null,
        cost: 25,
      });
      (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
        id: "inv_new",
      });
      (
        FinancePaymentService.handleInvoicePaymentIntentSucceeded as jest.Mock
      ).mockResolvedValueOnce({ action: "PAID", invoice: { id: "inv_new" } });

      await StripeService._handleAppointmentBookingPayment(
        {
          id: "pi_1",
          latest_charge: "ch_1",
          metadata: { appointmentId: "appt_1" },
        } as any,
        "acct_conn",
      );

      expect(mStripe.charges.retrieve).toHaveBeenCalledWith("ch_1", undefined, {
        stripeAccount: "acct_conn",
      });
      expect(prisma.invoice.create).toHaveBeenCalledWith(
        expect.objectContaining({
          data: expect.objectContaining({
            currency: "usd",
            parentId: undefined,
            patientId: undefined,
          }),
        }),
      );
      expect(
        FinancePaymentService.handleInvoicePaymentIntentSucceeded,
      ).toHaveBeenCalledWith(
        expect.objectContaining({ receiptUrl: null, currency: null }),
      );
    });
  });
});

/*
 * #3170. Payment and PaymentAttempt both require an invoiceId, so a captured
 * payment that cannot be matched to an invoice had nowhere to go: the exits
 * below charge the card, mint no invoice, and used to write a log line and
 * nothing durable. These assert the journal is reached, and reached with the
 * facts each exit actually knows.
 */
describe("provider receipt journal", () => {
  const journalled = () =>
    (ProviderReceiptService.journalCapture as jest.Mock).mock.calls.map(
      ([input]) => input,
    );

  // A realistic succeeded intent. The fixtures elsewhere in this file are
  // minimal stubs with no amount or currency, which is a shape Stripe never
  // sends for payment_intent.succeeded.
  const succeededIntent = (overrides: Record<string, unknown> = {}) =>
    ({
      id: "pi_journal",
      amount: 5000,
      amount_received: 5000,
      currency: "gbp",
      created: 1789718400,
      metadata: { type: "APPOINTMENT_BOOKING", appointmentId: "appt_1" },
      ...overrides,
    }) as any;

  beforeEach(() => {
    // This describe sits outside the suite-level beforeEach above, so it has
    // to clear for itself - without this, a call from the previous test is
    // still on the mock and every "was it journalled once" reading is wrong.
    jest.clearAllMocks();
    (ProviderReceiptService.journalCapture as jest.Mock).mockResolvedValue({
      id: "receipt-1",
      status: "UNATTRIBUTED",
      created: true,
    });
  });

  it("journals the capture before it decides how to route it", async () => {
    // Written first, so a lookup that throws or a branch that returns early
    // cannot be the reason the money is not recorded.
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce(null);

    await StripeService._handlePaymentSucceeded(succeededIntent(), "acct_1");

    expect(journalled()[0]).toMatchObject({
      provider: "STRIPE",
      merchantAccountRef: "acct_1",
      paymentRef: "pi_journal",
      amount: 50,
      currency: "gbp",
      capturedAt: new Date(1789718400 * 1000),
      organisationId: null,
    });
  });

  it("journals an intent it cannot route at all", async () => {
    // No metadata.type: previously one logger.error and the capture was gone.
    await StripeService._handlePaymentSucceeded(
      succeededIntent({ metadata: {} }),
      undefined,
    );

    expect(journalled()).toHaveLength(1);
    expect(journalled()[0]).toMatchObject({
      merchantAccountRef: null,
      reason: expect.stringContaining("cannot be routed"),
    });
  });

  it("journals the organisation and appointment when the service is gone", async () => {
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "appt_1",
      appointmentType: { id: "service_gone" },
      organisationId: "org_1",
      patient: {},
    });
    (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce(null);
    (prisma.invoice.findFirst as jest.Mock).mockResolvedValue(null);
    (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce(null);

    await StripeService._handlePaymentSucceeded(succeededIntent(), "acct_1");

    const last = journalled().at(-1);
    expect(last).toMatchObject({
      organisationId: "org_1",
      appointmentId: "appt_1",
      invoiceId: null,
      reason: expect.stringContaining("service_gone"),
    });
  });

  it("journals a second intent that no invoice can be minted for", async () => {
    // The representational gap the issue names: the one-invoice-per-appointment
    // index refuses a second legitimate intent, so the card is charged and no
    // invoice of its own can hold it.
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "appt_1",
      appointmentType: { id: "svc_1" },
      organisationId: "org_1",
      patient: {},
    });
    (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce(null);
    (prisma.invoice.findFirst as jest.Mock).mockResolvedValue(null);
    (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "svc_1",
      name: "Checkup",
      description: null,
      cost: 50,
    });
    (prisma.invoice.create as jest.Mock).mockRejectedValueOnce(
      Object.assign(new Error("unique"), { code: "P2002" }),
    );
    (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce(null);

    await StripeService._handlePaymentSucceeded(succeededIntent(), "acct_1");

    expect(journalled().at(-1)).toMatchObject({
      organisationId: "org_1",
      appointmentId: "appt_1",
      invoiceId: null,
      reason: expect.stringContaining("no invoice could be minted"),
    });
  });

  it("journals the invoice when one was minted for the intent", async () => {
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "appt_1",
      appointmentType: { id: "svc_1" },
      organisationId: "org_1",
      patient: {},
    });
    (prisma.invoice.findUnique as jest.Mock).mockResolvedValueOnce(null);
    (prisma.invoice.findFirst as jest.Mock).mockResolvedValue(null);
    (prisma.service.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "svc_1",
      name: "Checkup",
      description: null,
      cost: 50,
    });
    (prisma.invoice.create as jest.Mock).mockResolvedValueOnce({
      id: "inv_new",
    });
    mStripe.charges.retrieve.mockResolvedValueOnce({
      id: "ch_1",
      receipt_url: null,
      amount_captured: 5000,
      currency: "gbp",
    });

    await StripeService._handlePaymentSucceeded(
      succeededIntent({ latest_charge: "ch_1" }),
      "acct_1",
    );

    expect(journalled().at(-1)).toMatchObject({
      organisationId: "org_1",
      appointmentId: "appt_1",
      invoiceId: "inv_new",
      reason: expect.stringContaining("minted for this intent"),
    });
  });

  it("journals the invoice when the appointment's open one was claimed", async () => {
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce({
      id: "appt_1",
      appointmentType: { id: "svc_1" },
      organisationId: "org_1",
      patient: {},
    });
    // findUnique answers the replay check first, then the read that turns the
    // claimed row back into an id.
    (prisma.invoice.findUnique as jest.Mock)
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ id: "inv_open" });
    (prisma.invoice.updateMany as jest.Mock).mockResolvedValueOnce({
      count: 1,
    });
    mStripe.charges.retrieve.mockResolvedValueOnce({
      id: "ch_1",
      receipt_url: null,
      amount_captured: 5000,
      currency: "gbp",
    });

    await StripeService._handlePaymentSucceeded(
      succeededIntent({ latest_charge: "ch_1" }),
      "acct_1",
    );

    expect(journalled().at(-1)).toMatchObject({
      organisationId: "org_1",
      appointmentId: "appt_1",
      invoiceId: "inv_open",
      reason: expect.stringContaining("open invoice"),
    });
  });

  it("does not record a money figure it cannot state a currency for", async () => {
    // Guessing a currency would put a wrong number in a financial journal,
    // which is worse than a logged gap. The handler still completes.
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce(null);

    await StripeService._handlePaymentSucceeded(
      succeededIntent({ currency: undefined }),
      "acct_1",
    );

    expect(ProviderReceiptService.journalCapture).not.toHaveBeenCalled();
    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("not journalled"),
    );
  });

  it("never lets the journal be the reason the webhook fails", async () => {
    // A non-2xx buys an endless Stripe retry of an event that cannot succeed,
    // and the capture has already happened either way.
    (ProviderReceiptService.journalCapture as jest.Mock).mockRejectedValue(
      new Error("journal unavailable"),
    );
    (prisma.appointment.findUnique as jest.Mock).mockResolvedValueOnce(null);

    await expect(
      StripeService._handlePaymentSucceeded(succeededIntent(), "acct_1"),
    ).resolves.toBeUndefined();
    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("Could not journal captured payment pi_journal"),
      expect.any(Error),
    );
  });
});

/*
 * #3170 delivery 2. A refund reached the invoice, the Payment row and the
 * customer, and everything EXCEPT the journal row for the capture it reverses -
 * so a receipt stayed at its full captured amount after the money had gone
 * back, and the issue's oracle (captured = applied + unapplied + refunded) had
 * no term to read for the last one.
 */
describe("provider receipt refund reversal", () => {
  const originalEnv = process.env;
  const journalled = () =>
    (ProviderReceiptService.journalCapture as jest.Mock).mock.calls.map(
      ([input]) => input,
    );
  const reversed = () =>
    (ProviderReceiptService.recordRefund as jest.Mock).mock.calls.map(
      ([input]) => input,
    );

  // A realistic refunded charge. Stripe states amount_refunded on every charge
  // and it is cumulative, so a 20.00 refund of a 100.00 capture looks like
  // this - the shape the old code read as a full refund.
  const refundedCharge = (overrides: Record<string, unknown> = {}) =>
    ({
      id: "ch_reversal",
      payment_intent: "pi_reversal",
      amount: 10000,
      amount_captured: 10000,
      amount_refunded: 2000,
      currency: "gbp",
      created: 1789718400,
      metadata: { invoiceId: "inv_reversal" },
      ...overrides,
    }) as any;

  beforeEach(() => {
    process.env = { ...originalEnv, STRIPE_SECRET_KEY: "sk_test_mock" };
    jest.clearAllMocks();
    mStripe.refunds.list
      .mockReset()
      .mockResolvedValue({ data: [], has_more: false });
    (ProviderReceiptService.journalCapture as jest.Mock).mockResolvedValue({
      id: "receipt-1",
      status: "UNATTRIBUTED",
      created: false,
    });
    (ProviderReceiptService.recordRefund as jest.Mock).mockResolvedValue({
      id: "receipt-1",
      status: "PARTIALLY_REFUNDED",
      refundedAmount: 20,
      applied: true,
    });
    (
      FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
    ).mockResolvedValue({
      action: "REFUNDED",
      invoice: { id: "inv_reversal", parentId: "par_1" },
    });
  });

  afterEach(() => {
    process.env = originalEnv;
  });

  it("reverses by what the provider gave back, not by what it captured", async () => {
    // The defect: `charge.amount` is the CAPTURE. Reading it as the refund
    // reported a 20.00 refund of a 100.00 charge as 100.00 - to the journal,
    // to the refund ledger, to the invoice metadata and to the customer.
    await StripeService._handleRefund(refundedCharge());

    expect(reversed()).toEqual([
      expect.objectContaining({ refundedAmount: 20, currency: "gbp" }),
    ]);
    expect(
      FinancePaymentService.markInvoiceRefundedFromWebhook,
    ).toHaveBeenCalledWith(expect.objectContaining({ amount: 20 }));
    expect(NotificationTemplates.Payment.REFUND_ISSUED).toHaveBeenCalledWith(
      20,
      "gbp",
    );
  });

  it("keys the reversal on the capture's own reference", async () => {
    // On the payment intent, so the refund reduces the receipt for the money
    // it is actually returning and never a sibling capture of the same
    // appointment - the reinterpretation the issue forbids.
    await StripeService._handleRefund(refundedCharge());

    expect(reversed()[0]).toMatchObject({
      provider: "STRIPE",
      paymentRef: "pi_reversal",
    });
  });

  it("preserves the refund notification date rather than the capture date", async () => {
    await StripeService.handleWebhookEvent({
      id: "evt_dated_refund",
      created: 1790000000,
      type: "charge.refunded",
      data: { object: refundedCharge() },
    } as Parameters<typeof StripeService.handleWebhookEvent>[0]);
    expect(reversed()[0]).toMatchObject({
      notification: {
        id: "evt_dated_refund",
        occurredAt: new Date(1790000000 * 1000),
      },
    });
  });

  const individualRefund = (id: string, amount: number, created: number) => ({
    id,
    amount,
    created,
    currency: "gbp",
    charge: "ch_reversal",
    status: "succeeded",
  });
  it("recovers earlier refund amounts and dates from a later notification", async () => {
    await StripeService._handleRefund(
      refundedCharge({
        amount_refunded: 5000,
        refunds: {
          has_more: false,
          data: [
            individualRefund("later", 3000, 1790000000),
            individualRefund("earlier", 2000, 1789900000),
          ],
        },
      }),
    );
    expect(
      FinancePaymentService.markInvoiceRefundedFromWebhook,
    ).toHaveBeenCalledWith(
      expect.objectContaining({
        occurredAt: new Date(1789900000 * 1000),
        refunds: [...reversed()[0].refunds].reverse(),
      }),
    );
    expect(reversed()[0].refunds).toEqual([
      { id: "later", amount: 30, occurredAt: new Date(1790000000 * 1000) },
      { id: "earlier", amount: 20, occurredAt: new Date(1789900000 * 1000) },
    ]);
  });
  it("loads all refund pages in the original connected account", async () => {
    mStripe.refunds.list.mockResolvedValueOnce({
      has_more: true,
      data: [individualRefund("later", 3000, 1790000000)],
    });
    mStripe.refunds.list.mockResolvedValueOnce({
      has_more: false,
      data: [individualRefund("earlier", 2000, 1789900000)],
    });
    await StripeService._handleRefund(
      refundedCharge({
        amount_refunded: 5000,
        refunds: { has_more: true, data: [] },
      }),
      "acct_1",
    );
    expect(mStripe.refunds.list.mock.calls).toEqual([
      [{ charge: "ch_reversal", limit: 100 }, { stripeAccount: "acct_1" }],
      [
        { charge: "ch_reversal", limit: 100, starting_after: "later" },
        { stripeAccount: "acct_1" },
      ],
    ]);
    expect(reversed()[0].refunds).toHaveLength(2);
  });
  it("continues from an already loaded refund page without fetching it again", async () => {
    mStripe.refunds.list.mockResolvedValueOnce({
      has_more: false,
      data: [individualRefund("earlier", 2000, 1789900000)],
    });
    await StripeService._handleRefund(
      refundedCharge({
        amount_refunded: 5000,
        refunds: {
          has_more: true,
          data: [individualRefund("later", 3000, 1790000000)],
        },
      }),
      "acct_1",
    );
    expect(mStripe.refunds.list.mock.calls).toEqual([
      [
        { charge: "ch_reversal", limit: 100, starting_after: "later" },
        { stripeAccount: "acct_1" },
      ],
    ]);
    expect(reversed()[0].refunds).toEqual([
      { id: "later", amount: 30, occurredAt: new Date(1790000000 * 1000) },
      { id: "earlier", amount: 20, occurredAt: new Date(1789900000 * 1000) },
    ]);
  });
  it("does not count failed or pending refunds as completed movements", async () => {
    const completed = individualRefund("done", 2000, 1790000000);
    await StripeService._handleRefund(
      refundedCharge({
        refunds: {
          has_more: false,
          data: [
            completed,
            { ...completed, id: "pending", status: "pending" },
            { ...completed, id: "failed", status: "failed" },
          ],
        },
      }),
    );
    expect(reversed()[0].refunds).toEqual([
      { id: "done", amount: 20, occurredAt: new Date(1790000000 * 1000) },
    ]);
  });
  it.each([
    { charge: "other" },
    { currency: "eur" },
    { created: Number.NaN },
    { amount: -1 },
  ])("leaves inconsistent refund history incomplete %j", async (changed) => {
    await StripeService._handleRefund(
      refundedCharge({
        refunds: {
          has_more: false,
          data: [
            { ...individualRefund("refund", 2000, 1790000000), ...changed },
          ],
        },
      }),
    );
    expect(reversed()[0].refunds).toBeUndefined();
    expect(reversed()[0].refundedAmount).toBe(20);
    expect(logger.error).toHaveBeenCalledWith(
      "Could not read the dated refund history.",
      expect.any(Error),
    );
  });
  it("stops repeated refund pages without assigning a replacement date", async () => {
    mStripe.refunds.list.mockResolvedValue({
      has_more: true,
      data: [individualRefund("same", 2000, 1790000000)],
    });
    await StripeService._handleRefund(
      refundedCharge({ refunds: { has_more: true, data: [] } }),
    );
    expect(mStripe.refunds.list).toHaveBeenCalledTimes(2);
    expect(reversed()[0].refunds).toBeUndefined();
  });

  it("leaves the notification date unknown when called without an event", async () => {
    await StripeService._handleRefund(refundedCharge());
    expect(reversed()[0].notification).toBeUndefined();
  });

  it("journals the capture it is reversing before reducing it", async () => {
    // A refund can arrive for a capture this journal never saw: one that
    // predates the table, or one whose own webhook failed to write. The refund
    // event carries the provider's figures for it, so it is recovered from
    // stated facts rather than reported as an orphan.
    await StripeService._handleRefund(refundedCharge());

    expect(journalled()).toEqual([
      expect.objectContaining({
        provider: "STRIPE",
        paymentRef: "pi_reversal",
        amount: 100,
        currency: "gbp",
        capturedAt: new Date(1789718400 * 1000),
      }),
    ]);
    expect(
      (ProviderReceiptService.journalCapture as jest.Mock).mock
        .invocationCallOrder[0],
    ).toBeLessThan(
      (ProviderReceiptService.recordRefund as jest.Mock).mock
        .invocationCallOrder[0],
    );
  });

  it("recovers the captured amount, not the authorised one", async () => {
    // A partially captured charge returns less than it authorised, and the
    // journal records what was taken.
    await StripeService._handleRefund(
      refundedCharge({ amount: 10000, amount_captured: 9000 }),
    );

    expect(journalled()[0]).toMatchObject({ amount: 90 });
  });

  it("attributes the recovered capture to nobody", async () => {
    // Nothing in a refund event says whose money it was, and a receipt that
    // claims an owner it guessed is worse than one a human has to resolve.
    expect(journalled()).toEqual([]);

    await StripeService._handleRefund(refundedCharge());

    expect(journalled()[0].organisationId).toBeUndefined();
    expect(journalled()[0].invoiceId).toBeUndefined();
  });

  it("carries the connected account the capture landed in", async () => {
    // Without it every connected-account refund would look for its capture on
    // the platform account and find nothing. The handler had no parameter for
    // the account at all, while every sibling handler already took one.
    await StripeService.handleWebhookEvent({
      type: "charge.refunded",
      account: "acct_connected",
      data: { object: refundedCharge() },
    } as any);

    expect(journalled()[0]).toMatchObject({
      merchantAccountRef: "acct_connected",
    });
    expect(reversed()[0]).toMatchObject({
      merchantAccountRef: "acct_connected",
    });
  });

  it("does not identify a capture for a charge that names no intent", async () => {
    // Journalling it under the charge id instead would let the same money be
    // recorded twice under two different references, which is the one thing
    // this table exists to prevent.
    await StripeService._handleRefund(
      refundedCharge({ payment_intent: null, metadata: {} }),
    );

    expect(journalled()).toEqual([]);
    expect(reversed()).toEqual([]);
    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("names no payment intent"),
    );
  });

  it("does not record a refund figure the provider did not state", async () => {
    // A guessed number subtracted from a captured total is worse than a
    // visible gap. The invoice path keeps the behaviour it has always had.
    await StripeService._handleRefund(
      refundedCharge({ amount_refunded: undefined }),
    );

    expect(journalled()).toEqual([]);
    expect(reversed()).toEqual([]);
    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("states no refunded amount"),
    );
    expect(
      FinancePaymentService.markInvoiceRefundedFromWebhook,
    ).toHaveBeenCalledWith(expect.objectContaining({ amount: 100 }));
  });

  it("names the missing intent when an unmatched refund is reported", async () => {
    // Both gaps at once: no intent to key the journal on and no invoice to
    // move. The log has to say which charge and that the intent is unknown,
    // because it is the only record a human gets.
    (
      FinancePaymentService.markInvoiceRefundedFromWebhook as jest.Mock
    ).mockResolvedValue({ action: "NO_INVOICE" });

    await StripeService._handleRefund(
      refundedCharge({ payment_intent: null, metadata: {} }),
    );

    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("intent unknown"),
    );
    expect(NotificationService.sendToUser).not.toHaveBeenCalled();
  });

  it("never lets the journal be the reason a refund is not processed", async () => {
    // The journal records the refund; it is not a precondition for handling
    // it. Throwing here would stop the invoice being marked REFUNDED and the
    // customer being told, and a Stripe retry would repeat that forever.
    (ProviderReceiptService.recordRefund as jest.Mock).mockRejectedValue(
      new Error("journal unavailable"),
    );

    await expect(
      StripeService._handleRefund(refundedCharge()),
    ).resolves.toBeUndefined();

    expect(logger.error).toHaveBeenCalledWith(
      expect.stringContaining("Could not reverse the journalled capture"),
      expect.any(Error),
    );
    expect(
      FinancePaymentService.markInvoiceRefundedFromWebhook,
    ).toHaveBeenCalled();
    expect(NotificationService.sendToUser).toHaveBeenCalled();
  });
});
