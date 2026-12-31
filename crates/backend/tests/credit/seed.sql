INSERT INTO "Organization"(id,name,"taxId",type,"phoneNo","stripeAccountId","updatedAt")
VALUES ('o','Clinic','fixture','HOSPITAL','0','merchant',now());
INSERT INTO "Invoice"(id,"organisationId","parentId",items,subtotal,"totalAmount","depositCollectedAmount",currency,status,"dueAt","finalizedAt","createdAt","updatedAt")
VALUES
('z','o','p','[]',40,40,8,'USD','PENDING','2024-01-02',null,'2024-01-01',now()),
('ä','o','p','[]',20,20,2,' usd ','PAID',null,'2024-01-02','2024-01-03',now()),
('old','o','p','[]',5,5,0,'usd','FAILED',null,null,'1960-01-01',now()),
('closed','o','p','[]',70,70,0,'usd','REFUNDED',null,null,'1950-01-01',now()),
('cancel','o','p','[]',80,80,0,'usd','CANCELLED',null,null,'1950-01-01',now()),
('j','o','p','[]',95.5,95.5,0,'JPY','AWAITING_PAYMENT',null,null,'2024-02-01',now()),
('k','o','p','[]',3.4565,3.4565,0,'kwd','PENDING',null,null,'2024-02-01',now()),
('foreign','x','p','[]',50,50,0,'usd','PENDING',null,null,now(),now()),
('other','o','q','[]',50,50,0,'usd','PENDING',null,null,now(),now()),
('orphan','missing','p','[]',4,4,0,'usd','PENDING',null,null,now(),now()),
('none',null,'p','[]',50,50,0,'usd','PENDING',null,null,now(),now()),
('empty','o',null,'[]',50,50,0,'usd','PENDING',null,null,now(),now());
INSERT INTO "Payment"(id,"invoiceId",provider,amount,currency,status) VALUES
('a','ä','MANUAL',10.005,'USD','PARTIALLY_REFUNDED'),
('b','ä','MANUAL',2,'USD','SUCCEEDED'),
('c','ä','MANUAL',50,'USD','FAILED'),
('d','z','MANUAL',1,'USD','SUCCEEDED'),
('e','j','MANUAL',9.5,'JPY','REFUNDED'),
('f','k','MANUAL',1.2345,'KWD','PARTIALLY_REFUNDED');
INSERT INTO "Refund"(id,"paymentId",provider,amount,currency,status) VALUES
('ra','a','MANUAL',2.005,'USD','SUCCEEDED'),('rb','a','MANUAL',30,'USD','PENDING'),
('rc','e','MANUAL',5.5,'JPY','SUCCEEDED'),('rd','f','MANUAL',0.1005,'KWD','SUCCEEDED');
INSERT INTO "CreditNote"(id,"invoiceId","creditNoteNumber",amount,status,"updatedAt") VALUES
('n','ä','n',1.005,'ISSUED',now()),('v','ä','v',40,'VOIDED',now()),('u','z','u',10,'DRAFT',now());
INSERT INTO "ProviderReceipt"(id,provider,"paymentRef","organisationId","invoiceId","merchantAccountRef",currency,amount,"allocatedAmount","refundedAmount",version,"capturedAt","updatedAt",status)
SELECT id,'STRIPE',id,org,inv,merchant,currency,amount,used,refunded,version,at_time::timestamp,now(),'ALLOCATED' FROM (VALUES
('z','o','closed','PLATFORM','USD',30,2,3,1,'2024-01-01 00:00:00.123'),
('ä','o','cancel','merchant','USD',10,1,0,2,'2024-01-01 00:00:00.123'),
('later','o','z','merchant','usd',4.005,0,0,3,'2024-01-02'),
('extra','o','z','wrong','USD',10,0,0,4,'2024-02-01'),
('spent','o','z','PLATFORM','usd',2,1,1,5,'2024-02-01'),
('yen','o','j','PLATFORM','jpy',100.5,0,0,6,'2024-01-01'),
('dinar','o','k','merchant',' KWD ',6.0005,0,0,7,'2024-01-01'),
('unused','o','z','merchant','EUR',9,0,0,8,'2024-01-01'),
('badOrg','x','z','PLATFORM','USD',50,0,0,9,'2024-01-01'),
('badInvoice','o','foreign','PLATFORM','USD',50,0,0,10,'2024-01-01'),
('wrongParent','o','other','wrong','USD',50,0,0,11,'2024-01-01'),
('nullOrg','o','none','PLATFORM','USD',50,0,0,12,'2024-01-01'),
('nullParent','o','empty','PLATFORM','USD',50,0,0,13,'2024-01-01'),
('unassigned','o',null,'PLATFORM','USD',50,0,0,14,'2024-01-01'),
('platform','missing','orphan','PLATFORM','usd',8,0,0,15,'2024-01-01'),
('notMine','missing','orphan','merchant','usd',8,0,0,16,'2024-01-01')
) AS r(id,org,inv,merchant,currency,amount,used,refunded,version,at_time);
INSERT INTO "ProviderReceiptAllocation"(id,"receiptId","invoiceId",amount,"idempotencyKey","actorId","updatedAt")
VALUES ('pair','ä','old',1,'allocated','fixture',now());
