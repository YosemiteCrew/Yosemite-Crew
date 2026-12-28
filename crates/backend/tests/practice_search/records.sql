CREATE TABLE "UserOrganization" (
    id text PRIMARY KEY, "practitionerReference" text NOT NULL, "organizationReference" text NOT NULL,
    "fhirId" text, "roleDisplay" text, "createdAt" timestamp(3) NOT NULL DEFAULT now(),
    CONSTRAINT unique_user_org_role UNIQUE ("practitionerReference","organizationReference","roleCode"),
    active boolean NOT NULL, "roleCode" text NOT NULL,
    "effectivePermissions" text[], "extraPermissions" text[], "revokedPermissions" text[],
    "updatedAt" timestamp(3) NOT NULL DEFAULT now()
);
INSERT INTO "UserOrganization" (id,"practitionerReference","organizationReference",active,"roleCode","effectivePermissions","extraPermissions","revokedPermissions") VALUES
    ('staff','member','Organization/practice',true,'',ARRAY['specialities:view:any','tasks:view:any','document:view:any'],ARRAY['specialities:view:any','tasks:view:any','document:view:any'],'{}'),
    ('no-access','member','other',true,'','{}','{}','{}'),
    ('former','inactive','practice',false,'',ARRAY['specialities:view:any','tasks:view:any','document:view:any'],ARRAY['specialities:view:any','tasks:view:any','document:view:any'],'{}'),
    ('reader','reader','practice',true,'','{}','{}','{}');
GRANT SELECT ON "UserOrganization" TO test_app;
GRANT UPDATE ("effectivePermissions","updatedAt") ON "UserOrganization" TO test_app;
CREATE TYPE "TemplateOwnershipType" AS ENUM ('YC_LIBRARY', 'ORG_TEMPLATE', 'USER_TEMPLATE');
CREATE TYPE "TemplateKind" AS ENUM ('FORM', 'SOAP_NOTE', 'VITAL_RECORD', 'PRESCRIPTION', 'DISCHARGE_SUMMARY', 'TASK_TEMPLATE', 'CARE_PATHWAY', 'INVOICE', 'CONSENT');
CREATE TYPE "TemplateStatus" AS ENUM ('DRAFT', 'PUBLISHED', 'ARCHIVED');
CREATE TYPE "TemplateScope" AS ENUM ('ORGANISATION', 'SPECIALITY', 'SERVICE', 'APPOINTMENT_KIND', 'INPATIENT', 'OUTPATIENT');
CREATE TYPE "TaskAudience" AS ENUM ('EMPLOYEE_TASK', 'PARENT_TASK');
CREATE TYPE "TaskSource" AS ENUM ('YC_LIBRARY', 'ORG_TEMPLATE', 'CUSTOM');
CREATE TYPE "TaskStatus" AS ENUM ('PENDING', 'IN_PROGRESS', 'COMPLETED', 'CANCELLED');
CREATE TYPE "TaskPriority" AS ENUM ('LOW', 'MEDIUM', 'HIGH', 'URGENT');
CREATE TYPE "OrganisationType" AS ENUM ('HOSPITAL', 'BREEDER', 'BOARDER', 'GROOMER');
CREATE TYPE "PatientOrganisationRole" AS ENUM ('ORGANISATION');
CREATE TYPE "PatientOrganisationStatus" AS ENUM ('ACTIVE', 'PENDING', 'REVOKED', 'INVITED');
CREATE TABLE "Patient" (id text PRIMARY KEY);
CREATE TABLE "Template" (
    "id" text PRIMARY KEY,
    "organisationId" text,
    "ownerUserId" text,
    "ownership" "TemplateOwnershipType" NOT NULL,
    "kind" "TemplateKind" NOT NULL,
    "name" text NOT NULL,
    "description" text,
    "status" "TemplateStatus" NOT NULL,
    "scope" "TemplateScope" NOT NULL,
    "rules" jsonb,
    "latestVersion" integer NOT NULL,
    "publishedVersion" integer,
    "createdBy" text NOT NULL,
    "updatedBy" text NOT NULL,
    "createdAt" timestamp(3) NOT NULL,
    "updatedAt" timestamp(3) NOT NULL
);
CREATE TABLE "Task" (
    "id" text PRIMARY KEY,
    "organisationId" text,
    "appointmentId" text,
    "patientId" text,
    "createdBy" text NOT NULL,
    "assignedBy" text,
    "assignedTo" text NOT NULL,
    "assignedGroupId" text,
    "audience" "TaskAudience" NOT NULL,
    "source" "TaskSource" NOT NULL,
    "libraryTaskId" text,
    "templateId" text,
    "category" text NOT NULL,
    "subcategory" text,
    "name" text NOT NULL,
    "description" text,
    "additionalNotes" text,
    "medication" jsonb,
    "observationToolId" text,
    "dueAt" timestamp(3) NOT NULL,
    "timezone" text,
    "recurrence" jsonb,
    "reminder" jsonb,
    "syncWithCalendar" boolean,
    "calendarEventId" text,
    "attachments" jsonb,
    "status" "TaskStatus" NOT NULL,
    "priority" "TaskPriority",
    "completedAt" timestamp(3),
    "completedBy" text,
    "createdAt" timestamp(3) NOT NULL,
    "updatedAt" timestamp(3) NOT NULL
);
CREATE TABLE "Document" (
    "id" text PRIMARY KEY,
    "patientId" text NOT NULL,
    "appointmentId" text,
    "category" text NOT NULL,
    "subcategory" text,
    "visitType" text,
    "title" text NOT NULL,
    "issuingBusinessName" text,
    "issueDate" timestamp(3),
    "uploadedByParentId" text,
    "uploadedByPmsUserId" text,
    "pmsVisible" boolean NOT NULL,
    "syncedFromPms" boolean NOT NULL,
    "createdAt" timestamp(3) NOT NULL,
    "updatedAt" timestamp(3) NOT NULL
);
CREATE TABLE "PatientOrganisation" (
    "id" text PRIMARY KEY,
    "patientId" text NOT NULL,
    "organisationId" text,
    "linkedByParentId" text,
    "linkedByPmsUserId" text,
    "organisationType" "OrganisationType" NOT NULL,
    "role" "PatientOrganisationRole" NOT NULL,
    "status" "PatientOrganisationStatus" NOT NULL,
    "invitedViaEmail" text,
    "organisationName" text,
    "organisationPlacesId" text,
    "inviteToken" text,
    "acceptedAt" timestamp(3),
    "rejectedAt" timestamp(3),
    "createdAt" timestamp(3) NOT NULL,
    "updatedAt" timestamp(3) NOT NULL
);
GRANT SELECT ON "Template", "Task", "Patient", "Document", "PatientOrganisation" TO test_app;

INSERT INTO "Template"
    (id,"organisationId",ownership,"ownerUserId",kind,name,description,status,scope,"latestVersion","createdBy","updatedBy","createdAt","updatedAt")
SELECT id, org, ownership::"TemplateOwnershipType", owner, 'FORM', name, description, 'DRAFT', 'ORGANISATION', 3,
       'member', 'member', '2025-01-01', timestamp '2025-01-01 09:14:32.041' + seq*interval '1 second'
FROM (VALUES
    (1,'office','practice','ORG_TEMPLATE',NULL,'Annual Form',NULL),
    (2,'mine','practice','USER_TEMPLATE','member','My Notes','ANNUAL detail'),
    (3,'other','practice','USER_TEMPLATE','other','Annual for team',NULL),
    (4,'library','practice','YC_LIBRARY',NULL,'Annual library',NULL),
    (5,'away','another','ORG_TEMPLATE',NULL,'Annual away',NULL),
    (6,'draft','practice','ORG_TEMPLATE','other','Café Follow_Up','50% check')
) AS x(seq,id,org,ownership,owner,name,description);

INSERT INTO "Task"
    (id,"organisationId","createdBy","assignedTo",audience,source,category,subcategory,name,description,"additionalNotes","dueAt",status,"createdAt","updatedAt")
SELECT id, org, 'member', 'other', 'EMPLOYEE_TASK', 'CUSTOM', category, subcategory, name, description, notes, '2025-01-10', 'PENDING',
       '2025-01-01', timestamp '2025-01-04 04:00:00.002' + seq*interval '1 second'
FROM (VALUES
    (1,'call','practice','General','Annual','Call',NULL,'Notes only'),
    (2,'ask','practice','Annual',NULL,'Follow_Up','', 'Notes hidden'),
    (3,'due','practice','Review',NULL,'Café','Annual 50%',NULL),
    (4,'check','practice','Review',NULL,'ANNUAL check',NULL,NULL),
    (5,'notes','practice','Review',NULL,'Call again','Description wins','Annual'),
    (6,'other','elsewhere','Annual',NULL,'Annual elsewhere',NULL,NULL)
) AS x(seq,id,org,category,subcategory,name,description,notes);

INSERT INTO "Patient" VALUES ('p'), ('former'), ('foreign'), ('pending');
INSERT INTO "PatientOrganisation"
    (id,"patientId","organisationId","organisationType",role,status,"createdAt","updatedAt")
VALUES
    ('link','p','practice','HOSPITAL','ORGANISATION','ACTIVE',now(),now()),
    ('shared','p','other','HOSPITAL','ORGANISATION','ACTIVE',now(),now()),
    ('revoked','former','practice','HOSPITAL','ORGANISATION','REVOKED',now(),now()),
    ('pending','pending','practice','HOSPITAL','ORGANISATION','PENDING',now(),now()),
    ('foreign','foreign','other','HOSPITAL','ORGANISATION','ACTIVE',now(),now());
INSERT INTO "Document"
    (id,"patientId","appointmentId",category,subcategory,"visitType",title,"pmsVisible","syncedFromPms","createdAt","updatedAt")
SELECT id, patient, visit, category, subcategory, kind, title, visible, false, '2025-01-01',
       timestamp '2025-01-08 09:10:11.859' + seq*interval '1 second'
FROM (VALUES
    (1,'visit','p','apt','Notes',NULL,'Annual','Follow_Up',true),
    (2,'report','p',NULL,'Annual','Review','Follow up','Reports',true),
    (3,'form','p',NULL,'Form','Annual',NULL,'Café',true),
    (4,'copy','p',NULL,'Notes',NULL,NULL,'ANNUAL 50%',true),
    (5,'private','p',NULL,'Notes',NULL,NULL,'Annual parent',false),
    (6,'past','former',NULL,'Notes',NULL,NULL,'Annual revoked',true),
    (7,'away','foreign',NULL,'Notes',NULL,NULL,'Annual away',true),
    (8,'invite','pending',NULL,'Notes',NULL,NULL,'Annual pending',true)
) AS x(seq,id,patient,visit,category,subcategory,kind,title,visible);
