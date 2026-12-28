CREATE TABLE "UserOrganization" (
    id text PRIMARY KEY, "practitionerReference" text NOT NULL, "organizationReference" text NOT NULL,
    "fhirId" text, "roleDisplay" text, "createdAt" timestamp(3) NOT NULL DEFAULT now(),
    CONSTRAINT unique_user_org_role UNIQUE ("practitionerReference","organizationReference","roleCode"),
    active boolean NOT NULL, "roleCode" text NOT NULL,
    "effectivePermissions" text[], "extraPermissions" text[], "revokedPermissions" text[],
    "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
INSERT INTO "UserOrganization" (id,"practitionerReference","organizationReference",active,"roleCode","effectivePermissions","extraPermissions","revokedPermissions") VALUES
    ('staff','member','Organization/practice',true,'',ARRAY['audit:view:any'],ARRAY['audit:view:any'],'{}'),
    ('no-access','member','other',true,'','{}','{}','{}'),
    ('former','inactive','practice',false,'',ARRAY['audit:view:any'],ARRAY['audit:view:any'],'{}'),
    ('reader','reader','practice',true,'','{}','{}','{}');
GRANT SELECT ON "UserOrganization" TO test_app;
GRANT UPDATE ("effectivePermissions","updatedAt") ON "UserOrganization" TO test_app;
CREATE TYPE "AuditActorType" AS ENUM ('PMS_USER', 'SYSTEM');
CREATE TYPE "AuditEntityType" AS ENUM ('PATIENT_ORGANISATION','APPOINTMENT','TASK');
CREATE TYPE "AuditEventType" AS ENUM ('PATIENT_ORG_LINK_CREATED','APPOINTMENT_CREATED','APPOINTMENT_APPROVED','APPOINTMENT_REQUESTED');
CREATE TABLE "AuditTrail" (
    id text PRIMARY KEY, "organisationId" text NOT NULL, "patientId" text NOT NULL,
    "eventType" "AuditEventType" NOT NULL, "actorType" "AuditActorType",
    "actorId" text, "actorName" text, "entityType" "AuditEntityType", "entityId" text,
    metadata jsonb, "occurredAt" timestamp(3) NOT NULL, "createdAt" timestamp(3) NOT NULL, "updatedAt" timestamp(3) NOT NULL
);
INSERT INTO "AuditTrail" (id, "organisationId", "patientId", "eventType", "actorType", "actorId", "actorName", "entityType", "entityId", metadata, "occurredAt", "createdAt", "updatedAt") VALUES
('00000000-0000-4000-8000-000000000001','practice','p','PATIENT_ORG_LINK_CREATED','SYSTEM',null,null,'PATIENT_ORGANISATION','on-file',null,'1969-12-31 23:59:59.999','1969-12-31','1970-01-01'),
('00000000-0000-4000-8000-000000000002','practice','p','APPOINTMENT_CREATED','PMS_USER','person','Sample','APPOINTMENT','a','{"sample":true}','1970-01-01','1970-01-01','1970-01-01'),
('00000000-0000-4000-8000-000000000003','practice','p2','APPOINTMENT_APPROVED',null,null,null,'TASK','step','{"appointmentId":"a"}','1970-01-01','1970-01-01','1970-01-01'),
('00000000-0000-4000-8000-000000000004','practice','p','APPOINTMENT_REQUESTED','SYSTEM',null,null,'APPOINTMENT','b','{"appointmentId":"b"}','2024-12-25 01:23:45.678','2024-12-25','2024-12-25'),
('00000000-0000-4000-8000-000000000005','different','p','APPOINTMENT_CREATED','SYSTEM',null,'out-of-scope','APPOINTMENT','a','{"appointmentId":"a"}','2025-01-01','2025-01-01','2025-01-01');
GRANT SELECT ON "AuditTrail" TO test_app;
