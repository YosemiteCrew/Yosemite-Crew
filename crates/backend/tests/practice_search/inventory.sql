UPDATE "UserOrganization"
SET "effectivePermissions"=ARRAY['inventory:view:any'], "extraPermissions"=ARRAY['inventory:view:any']
WHERE id='staff';
CREATE TYPE "InventoryItemType" AS ENUM ('MEDICAL', 'NON_MEDICAL');
CREATE TYPE "InventoryItemStatus" AS ENUM ('ACTIVE', 'HIDDEN', 'DELETED');
CREATE TABLE "InventoryItem" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, name text NOT NULL, sku text, description text,
    "genericName" text, strength text, "dosageForm" text, "routeOfAdministration" text, "drugClass" text,
    "prescriptionRequired" boolean NOT NULL DEFAULT false, "controlledItem" boolean NOT NULL DEFAULT false,
    "expiryTrackingRequired" boolean NOT NULL DEFAULT false, "unitOfMeasure" text, "stockUnitType" text,
    "packageQuantity" int, "onHand" int NOT NULL DEFAULT 0, allocated int NOT NULL DEFAULT 0,
    "itemType" "InventoryItemType" NOT NULL DEFAULT 'NON_MEDICAL', category text NOT NULL, "subCategory" text,
    status "InventoryItemStatus" NOT NULL DEFAULT 'ACTIVE', "createdAt" timestamp(3) NOT NULL DEFAULT now()
);
CREATE TABLE "InventoryBatch" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, "itemId" text NOT NULL REFERENCES "InventoryItem",
    "batchNumber" text, "lotNumber" text, quantity int NOT NULL DEFAULT 0, allocated int NOT NULL DEFAULT 0,
    "expiryDate" timestamp(3)
);
GRANT SELECT ON "InventoryItem", "InventoryBatch" TO test_app;
INSERT INTO "InventoryItem" (id, "organisationId", name, category, "subCategory", status, "createdAt") VALUES
    ('away', 'other', 'Abroad', 'Medication', NULL, 'ACTIVE', '2022-01-01'),
    ('supply', 'practice', 'Bandage', 'Supplies', 'Cloth', 'ACTIVE', '2022-01-02'),
    ('pill', 'practice', 'alpha', 'Pharmacy', 'Pill', 'ACTIVE', '2022-01-03'),
    ('care', 'practice', 'care kit', 'Medication kits', 'Box', 'ACTIVE', '2022-01-04'),
    ('old', 'practice', 'Delta', 'Pharmacy', 'Label', 'HIDDEN', '2022-01-05'),
    ('gone', 'practice', 'Echo', 'Medication', NULL, 'DELETED', '2022-01-06'),
    ('fresh', 'practice', 'alpha', 'Other', NULL, 'ACTIVE', '2022-01-07');
UPDATE "InventoryItem" SET "prescriptionRequired"=true, sku='Kit+1', "unitOfMeasure"='set' WHERE id='fresh';
UPDATE "InventoryItem" SET description='Sterile (roll)' WHERE id='supply';
UPDATE "InventoryItem" SET "itemType"='MEDICAL', sku='A.2', "genericName"='Example', strength='Small',
    "dosageForm"='Pill', "routeOfAdministration"='Oral', "drugClass"='Group', "controlledItem"=true,
    "expiryTrackingRequired"=true, "unitOfMeasure"='unit', "stockUnitType"='pack',
    "packageQuantity"=12, "onHand"=21, allocated=2 WHERE id='pill';
INSERT INTO "InventoryBatch" (id,"organisationId","itemId","batchNumber","lotNumber",quantity,allocated,"expiryDate") VALUES
    ('one','practice','pill','B1',NULL,12,2,'2026-03-02 12:31:45.123'),
    ('two','practice','pill',NULL,'L1',9,0,'2026-02-01'),
    ('undated','practice','supply',NULL,NULL,3,0,NULL),
    ('elsewhere','other','away',NULL,NULL,9,0,'2021-01-01');
