INSERT INTO "UserProfile"(id,"userId","organizationId","personalDetails","createdAt","updatedAt") VALUES
('1','a','o','{"timezone":"UTC"}','2024-02-02',now()),
('2','b','o','{"timezone":" America/New_York "}','2024-02-01',now()),
('3','c','other','{"timezone":"Australia/Sydney"}','2024-01-01',now());
INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount",currency,"finalizedAt","createdAt","updatedAt") VALUES
('i','o','p','[]',50,50,'USD','2024-02-02','2024-02-02',now()),
('x','other','p','[]',70,70,'USD','2024-02-02','2024-02-02',now()),
('y','o','other','[]',70,70,'USD','2024-02-02','2024-02-02',now());
UPDATE "InvoiceRevision" SET "recordedAt"='2024-02-02';
UPDATE "InvoiceRevision" SET id=9007199254740995 WHERE "invoiceId"='i';
UPDATE "Invoice" SET status='REFUNDED' WHERE id='i';
INSERT INTO "Payment"(id,"invoiceId",provider,"providerPaymentId",amount,currency,status,"paidAt","createdAt") VALUES
('p1','i','STRIPE','ref',10.123456789012345,'USD','PARTIALLY_REFUNDED','2024-02-03','2024-02-06'),
('p2','i','STRIPE','ignore',6,'USD','FAILED','2024-02-03','2024-02-06');
INSERT INTO "Refund"(id,"paymentId",provider,amount,currency,status,"createdAt") VALUES
('r1','p1','STRIPE',3,'USD','SUCCEEDED','2024-02-05'),
('r2','p1','STRIPE',1,'USD','PENDING','2024-02-05');
INSERT INTO "CreditNote"(id,"invoiceId","creditNoteNumber",amount,status,"createdAt","updatedAt",metadata) VALUES
('v','i','v',2,'VOIDED','2024-02-09',now(),'{"voidedAt":"2024-02-09T19:00:00-05:00"}'),
('n','i','n',5,'ISSUED','2024-02-11',now(),null),
('d','i','d',8,'DRAFT','2024-02-11',now(),null);
