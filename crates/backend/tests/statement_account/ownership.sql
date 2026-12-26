INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount",currency,"createdAt","updatedAt") VALUES
('early','o','next','[]',30,30,'USD','2024-03-02',now()),
('wrong','o','p','[]',30,30,'USD','2024-03-02',now()),
('moved','other','next','[]',40,40,'USD','2024-01-01',now()),
('lost','o','p','[]',55,55,'USD','2024-01-01',now()),
('capture','other','next','[]',50,50,'USD','2024-01-01',now()),
('cash','other','next','[]',50,50,'USD','2024-01-01',now());
UPDATE "InvoiceRevision" SET "parentId"=CASE WHEN "invoiceId"='early' THEN 'p' ELSE 'next' END,
    "recordedAt"='2024-03-02' WHERE "invoiceId" IN ('early','wrong');
INSERT INTO "Payment"(id,"invoiceId",provider,amount,currency,status,"paidAt","createdAt") VALUES
('e','early','MANUAL',3,'USD','SUCCEEDED','2024-03-01','2024-03-02'),
('w','wrong','MANUAL',4,'USD','SUCCEEDED','2024-02-05','2024-03-02'),
('c','cash','MANUAL',4,'USD','REFUNDED',null,'2024-01-01');
INSERT INTO "InvoiceRevision"(id,"invoiceId","organisationId","parentId","totalAmount",currency,status,"recordedAt","finalizedAt") VALUES
(9007199254740992,'moved','o','p',40,'USD','PENDING','2024-01-01','2024-01-01'),
(9007199254740993,'moved','other','next',40,'USD','PENDING','2024-02-01','2024-01-01'),
(9007199254740994,'moved','o','p',42,'USD','PENDING','2024-02-01','2024-01-01'),
(-20,'gone','o','p',20,'USD','PENDING','2024-02-02','2024-02-02'),
(-19,'gone','o','p',22,'USD','PENDING','2024-02-05','2024-02-02'),
(-18,'lost','o','p',55,'USD','PENDING','2024-01-01',null),
(-17,'lost','o','next',55,'USD','PENDING','2024-01-02',null),
(-16,'capture','o','p',50,'USD','PENDING','2024-01-01',null),
(-15,'capture','other','next',50,'USD','PENDING','2024-01-02',null),
(-14,'cash','o','p',50,'USD','PENDING','2024-01-01',null),
(-13,'cash','other','next',50,'USD','PENDING','2024-01-02',null);
INSERT INTO "CreditNote"(id,"invoiceId","creditNoteNumber",amount,status,"createdAt","updatedAt")
VALUES ('bad','lost','bad',1,'VOIDED','2024-02-01',now());
INSERT INTO "ProviderReceipt"(id,provider,"merchantAccountRef","paymentRef","organisationId","invoiceId",amount,currency,"capturedAt","updatedAt") VALUES
('cap','STRIPE','shop','r','o','capture',4,'USD','2024-01-01',now()),
('excluded','STRIPE','shop','x','o','lost',4,'USD','2024-02-01',now());
