CREATE TABLE "UserOrganization" (
    id text PRIMARY KEY, "practitionerReference" text, "organizationReference" text,
    active boolean NOT NULL, "roleCode" text NOT NULL,
    "effectivePermissions" text[], "extraPermissions" text[], "revokedPermissions" text[],
    "updatedAt" timestamp(3) NOT NULL DEFAULT now(),
    "fhirId" text, "roleDisplay" text, "createdAt" timestamp(3) NOT NULL DEFAULT now(),
    CONSTRAINT unique_user_org_role UNIQUE ("practitionerReference","organizationReference","roleCode")
);
INSERT INTO "UserOrganization" VALUES
    ('staff','member','Organization/org',true,'',ARRAY['companions:view:any','companions:edit:any'],ARRAY['companions:view:any','companions:edit:any'],'{}'),
    ('read','reader','org',true,'',ARRAY['companions:view:any'],ARRAY['companions:view:any'],'{}'),
    ('edit','editor','org',true,'',ARRAY['companions:edit:any'],ARRAY['companions:edit:any'],'{}'),
    ('former','inactive','org',false,'',ARRAY['companions:view:any'],ARRAY['companions:view:any'],'{}'),
    ('other','member','other',true,'',ARRAY['companions:view:any'],ARRAY['companions:view:any'],'{}');
CREATE TYPE "PatientOrganisationStatus" AS ENUM ('ACTIVE', 'PENDING', 'REVOKED', 'INVITED');
CREATE TABLE "PatientOrganisation" (
    id text PRIMARY KEY, "patientId" text NOT NULL, "organisationId" text, status "PatientOrganisationStatus" NOT NULL
);
INSERT INTO "PatientOrganisation" VALUES
    ('a','p','org','ACTIVE'),('b','p2','org','ACTIVE'),('c','pending','org','PENDING'),('d','away','other','ACTIVE');
CREATE TABLE "User" (id text PRIMARY KEY, "userId" text UNIQUE NOT NULL, "firstName" text, "lastName" text);
INSERT INTO "User" VALUES ('example','member','Sample','Staff');
CREATE TYPE "AuditActorType" AS ENUM ('PMS_USER');
CREATE TYPE "AuditEntityType" AS ENUM ('COMPANION');
CREATE TABLE "AuditTrail" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, "patientId" text NOT NULL,
    "eventType" "AuditEventType" NOT NULL, "actorType" "AuditActorType",
    "actorId" text, "actorName" text, "entityType" "AuditEntityType", "entityId" text,
    metadata jsonb, "occurredAt" timestamp(3) NOT NULL, "createdAt" timestamp(3) NOT NULL, "updatedAt" timestamp(3) NOT NULL
);
INSERT INTO "PatientFlag"
 (id,"organisationId","patientId","flagType",severity,title,description,"isActive","createdAt","updatedAt")
 VALUES
 ('old','org','p','OTHER','MEDIUM','Existing',null,true,'2024-01-03','2024-01-03'),
 ('new','org','p','VIP','MEDIUM','Recent','Short note',true,'2024-01-05','2024-01-05'),
 ('high','org','p2','OTHER','HIGH','Urgent',null,true,'2024-01-01 01:02:03.004','2024-01-01 01:02:03.004'),
 ('done','org','p2','OTHER','LOW','Closed',null,false,'2024-01-01','2024-01-01'),
 ('outside','other','away','VIP','CRITICAL','Elsewhere',null,true,'2024-01-01','2024-01-01');
GRANT SELECT ON "UserOrganization","PatientOrganisation","User" TO test_app;
GRANT UPDATE ("effectivePermissions","updatedAt") ON "UserOrganization" TO test_app;
GRANT UPDATE (status) ON "PatientOrganisation" TO test_app;
GRANT SELECT, INSERT, UPDATE ON "PatientFlag" TO test_app;
GRANT SELECT, INSERT ON "AuditTrail" TO test_app;
