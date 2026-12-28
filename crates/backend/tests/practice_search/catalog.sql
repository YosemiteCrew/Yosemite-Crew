CREATE TYPE "ProductKind" AS ENUM ('CONSULTATION','PROCEDURE','DIAGNOSTIC','MEDICATION','INVENTORY_ITEM','LAB_TEST','PACKAGE');
CREATE TYPE "PackageItemPricingMode" AS ENUM ('INCLUDED','INHERITED_PRICE','OVERRIDE_PRICE');
CREATE TABLE "ProductItem" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, name text NOT NULL, description text, code text,
    kind "ProductKind" NOT NULL DEFAULT 'CONSULTATION', "specialityId" text, "legacyServiceId" text,
    "isActive" boolean NOT NULL DEFAULT true, version int NOT NULL DEFAULT 1,
    "createdAt" timestamp(3) NOT NULL DEFAULT now(), "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
CREATE TABLE "ProductPrice" (
    id text PRIMARY KEY, "productItemId" text NOT NULL REFERENCES "ProductItem",
    "unitPrice" double precision NOT NULL, currency text, "defaultDiscountPercent" double precision,
    "maxDiscountPercent" double precision, "isDefault" boolean NOT NULL DEFAULT true,
    "effectiveFrom" timestamp(3), "effectiveTo" timestamp(3),
    "createdAt" timestamp(3) NOT NULL DEFAULT now(), "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
CREATE TABLE "ProductBookable" (
    id text PRIMARY KEY, "productItemId" text UNIQUE NOT NULL REFERENCES "ProductItem",
    "durationMinutes" int NOT NULL, "supportsOutpatient" boolean NOT NULL DEFAULT true,
    "supportsInpatient" boolean NOT NULL DEFAULT false, "createdAt" timestamp(3) NOT NULL DEFAULT now(),
    "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
CREATE TABLE "ProductPackage" (
    id text PRIMARY KEY, "productItemId" text UNIQUE NOT NULL REFERENCES "ProductItem",
    "leadCount" int NOT NULL DEFAULT 1, "supportCount" int NOT NULL DEFAULT 0,
    "additionalDiscountPercent" double precision NOT NULL DEFAULT 0,
    "createdAt" timestamp(3) NOT NULL DEFAULT now(), "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
CREATE TABLE "InventoryItem" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, name text NOT NULL, sku text,
    "sellingPrice" double precision, currency text
);
CREATE TABLE "ProductPackageItem" (
    id text PRIMARY KEY, "packageId" text NOT NULL REFERENCES "ProductPackage",
    "childProductItemId" text REFERENCES "ProductItem", "inventoryItemId" text REFERENCES "InventoryItem",
    quantity int NOT NULL DEFAULT 1, "pricingMode" "PackageItemPricingMode" NOT NULL DEFAULT 'INCLUDED',
    "overridePrice" double precision, "discountPercent" double precision, "sortOrder" int NOT NULL DEFAULT 0,
    "isOptional" boolean NOT NULL DEFAULT false, "createdAt" timestamp(3) NOT NULL DEFAULT now(),
    "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
GRANT SELECT ON "ProductItem", "ProductPrice", "ProductPackage", "ProductPackageItem",
    "InventoryItem", "ProductBookable" TO test_app;
INSERT INTO "ProductItem" (id, "organisationId", name, description, code, kind, "isActive") VALUES
    ('visit','practice','Consult',NULL,'C1','CONSULTATION',true),
    ('lab','practice','Blood panel','Routine','P1','LAB_TEST',true),
    ('imaging','practice','Scan',NULL,'D1','DIAGNOSTIC',true),
    ('procedure','practice','Dress','Routine','P2','PROCEDURE',true),
    ('inactive','practice','Old visit',NULL,'C2','CONSULTATION',false),
    ('med','practice','Example',NULL,'M1','MEDICATION',true),
    ('supply','practice','Kit',NULL,'S1','INVENTORY_ITEM',true),
    ('other','elsewhere','Away',NULL,'A1','CONSULTATION',true),
    ('bundle','practice','Basic plan','Routine','B1','PACKAGE',true),
    ('plus','practice','Extra plan',NULL,'B2','PACKAGE',true),
    ('empty','practice','Unpriced',NULL,'B3','PACKAGE',true),
    ('archived','practice','Former plan',NULL,'B4','PACKAGE',false);
INSERT INTO "ProductPrice" (id, "productItemId", "unitPrice", currency, "defaultDiscountPercent", "isDefault") VALUES
    ('a','visit',99,'EUR',0,false), ('b','visit',25,'GBP',10,true),
    ('c','lab',12,'GBP',NULL,false), ('d','bundle',700,'CAD',0,true),
    ('e','other',10,'EUR',0,true), ('f','procedure',10.25,NULL,5,true);
INSERT INTO "InventoryItem" (id,"organisationId",name,sku,"sellingPrice",currency)
    VALUES ('bandage','practice','Bandage','INV',5,'USD');
INSERT INTO "ProductPackage" (id,"productItemId","additionalDiscountPercent") VALUES
    ('first','bundle',10), ('second','plus',0);
INSERT INTO "ProductPackageItem" (id,"packageId","childProductItemId","inventoryItemId",quantity,
    "pricingMode","overridePrice","discountPercent","sortOrder") VALUES
    ('one','first','visit',NULL,2,'INHERITED_PRICE',NULL,NULL,1),
    ('two','first','lab',NULL,1,'INCLUDED',NULL,NULL,2),
    ('three','first','procedure',NULL,2,'OVERRIDE_PRICE',10,25,3),
    ('four','second','lab',NULL,1,'INCLUDED',NULL,NULL,2),
    ('five','second',NULL,'bandage',3,'INHERITED_PRICE',NULL,10,1);
