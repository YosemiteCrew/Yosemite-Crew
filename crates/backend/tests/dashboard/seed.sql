UPDATE "UserOrganization" SET "effectivePermissions"=ARRAY['analytics:view:any'], "extraPermissions"=ARRAY['analytics:view:any'] WHERE id='staff';
CREATE TYPE "AppointmentStatus" AS ENUM ('REQUESTED','UPCOMING','CHECKED_IN','IN_PROGRESS','COMPLETED','CANCELLED','NO_SHOW');
CREATE TABLE "Appointment" (
 id text PRIMARY KEY, "organisationId" text NOT NULL, "startTime" timestamp(3) NOT NULL,
 lead jsonb, status "AppointmentStatus" NOT NULL);
CREATE TABLE "InventoryItem" (id text PRIMARY KEY, "organisationId" text NOT NULL, name text NOT NULL, "onHand" int NOT NULL);
CREATE TABLE "InventoryStockMovement" (id text PRIMARY KEY, "itemId" text, "change" int, "createdAt" timestamp(3) NOT NULL);
GRANT SELECT ON "Appointment","InventoryItem","InventoryStockMovement" TO test_app;
INSERT INTO "Appointment" VALUES
 ('first','practice','2024-02-28 23:00:00','{"id":"a"}','COMPLETED'),
 ('second','practice','2024-02-29 22:59:59.999','{"id":"b"}','COMPLETED'),
 ('third','practice','2024-03-30 23:00:00','{"id":"b"}','COMPLETED'),
 ('fourth','practice','2024-03-31 00:59:59.999','{"id":"a"}','COMPLETED'),
 ('fifth','practice','2024-03-31 01:00:00','{"id":"b"}','COMPLETED'),
 ('sixth','practice','2024-03-31 21:59:59.999',NULL,'CANCELLED'),
 ('seventh','practice','2024-03-31 22:00:00',NULL,'COMPLETED'),
 ('eighth','practice','2024-11-03 05:30:00','{"id":"c"}','COMPLETED'),
 ('ninth','practice','2024-11-03 06:30:00','{"id":"a"}','NO_SHOW'),
 ('tenth','practice','2024-11-04 04:59:59.999','{}','COMPLETED'),
 ('eleventh','practice','2024-11-04 05:00:00','{"id":"b"}','CANCELLED'),
 ('unrelated','other','2024-03-31 01:00:00','{"id":"elsewhere"}','COMPLETED');
INSERT INTO "InventoryItem" VALUES ('zero','practice','Box',0),('pack','practice','Pack',3),('tray','practice','Tray',2),('foreign','other','Away',10);
INSERT INTO "InventoryStockMovement" VALUES
 ('m0','zero',-4,'2024-02-29 22:59:59.999'),('m1','tray',-2,'2024-03-30 23:00:00'),
 ('m2','pack',-2,'2024-03-31 00:59:59.999'),('m3','pack',-1,'2024-03-31 01:00:00'),
 ('m4','zero',-3,'2024-03-31 21:59:59.999'),('m5','pack',5,'2024-03-31 01:00:00'),
 ('m6','tray',-5,'2024-11-03 05:30:00'),('m7','tray',NULL,'2024-11-03 06:30:00'),
 ('m8',NULL,-8,'2024-03-31 01:00:00'),('m9','foreign',-10,'2024-03-31 01:00:00');
