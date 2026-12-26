INSERT INTO "ProviderReceipt"(id,provider,"merchantAccountRef","paymentRef","organisationId","invoiceId",amount,currency,"capturedAt","updatedAt","allocatedAmount","refundedAmount") VALUES
('a','STRIPE','shop','ref','o','i',10.123456789012345,'USD','2024-02-03',now(),10.123456789012345,3),
('b','STRIPE','shop','next','o','i',5,'USD','2024-02-04',now(),0,0),
('c','STRIPE','shop2','ref','other','i',5,'USD','2024-02-04',now(),0,0),
('d','STRIPE','shop3','ref','o','i',5,'USD','2024-03-02',now(),0,0);
INSERT INTO "ProviderReceiptAllocation"(id,"receiptId","invoiceId",amount,"idempotencyKey","actorId","paymentId","appliedAt","updatedAt") VALUES
('a','a','i',10.123456789012345,'k','actor','p1','2024-02-04',now()),
('b','b','i',0,'k','actor',null,null,now()),
('c','c','i',1,'k','actor',null,null,now());
INSERT INTO "ProviderReceiptRefund"(id,"receiptId","providerEventId","cumulativeAmount",amount,currency,"occurredAt") VALUES
('refund','a','provider',3,3,'USD','2024-02-05'),
('later','b','provider',1,null,'USD','2024-04-05');
