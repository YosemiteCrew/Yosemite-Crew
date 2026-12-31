CREATE TABLE "UserOrganization" (
    id text PRIMARY KEY, "practitionerReference" text, "organizationReference" text,
    active boolean NOT NULL, "roleCode" text NOT NULL,
    "effectivePermissions" text[], "extraPermissions" text[], "revokedPermissions" text[],
    "updatedAt" timestamp(3)
);
INSERT INTO "UserOrganization" VALUES
    ('staff','member','Organization/org',true,'',ARRAY['inventory:view:any'],ARRAY['inventory:view:any'],'{}',null),
    ('former','inactive','org',false,'',ARRAY['inventory:view:any'],ARRAY['inventory:view:any'],'{}',null),
    ('writer','editor','org',true,'',ARRAY['inventory:edit:any'],ARRAY['inventory:edit:any'],'{}',null),
    ('stale','removed','org',true,'',ARRAY['inventory:view:any'],'{}','{}',null),
    ('other','member','other',true,'',ARRAY['inventory:view:any'],ARRAY['inventory:view:any'],'{}',null);

INSERT INTO "InventoryCount"
    (id,"organisationId","inventoryItemId","inventoryBatchId","countedBy","countedAt",
    "systemCount","physicalCount",discrepancy,notes,resolution,"resolutionNotes",reconciled,
    "reconciledAt","reconciledBy","createdAt","updatedAt")
VALUES
    ('current','org','supply','a','member','2024-02-29 12:00:00.123',7,4,-3,'Recount',null,null,false,null,null,
     '2024-02-29 12:01:00','2024-02-29 12:01:01'),
    ('closed','org','supply','b','member','2024-02-29 00:00:00',5,5,0,null,'NO_CHANGE',null,true,
     '2024-02-29 00:01:02.345',null,'2024-02-29 00:01:02.345','2024-02-29 00:01:02.345'),
    ('earlier','org','second',null,null,'2024-02-28 23:59:59.999',1,2,1,null,null,null,false,null,null,
     '2024-02-29 01:00:00','2024-02-29 01:00:00'),
    ('outside','other','supply','a','member','2024-03-01 05:00:00',2,3,1,null,null,null,false,null,null,
     '2024-03-01 05:00:00','2024-03-01 05:00:00');

GRANT SELECT ON "InventoryCount", "UserOrganization" TO test_app;
GRANT UPDATE ("effectivePermissions","updatedAt") ON "UserOrganization" TO test_app;
