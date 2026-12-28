CREATE TYPE "ParentPatientRole" AS ENUM ('PRIMARY', 'CO_PARENT');
CREATE TYPE "ParentPatientStatus" AS ENUM ('ACTIVE', 'PENDING', 'REVOKED');
CREATE TABLE "Patient" (id text PRIMARY KEY, name text NOT NULL);
CREATE TABLE "ParentPatient" (
  id text PRIMARY KEY, "parentId" text NOT NULL, "patientId" text NOT NULL REFERENCES "Patient",
  role "ParentPatientRole" NOT NULL, status "ParentPatientStatus" NOT NULL, permissions jsonb NOT NULL,
  UNIQUE ("parentId", "patientId")
);
CREATE TYPE "CareReminderType" AS ENUM (
  'VACCINATION_BOOSTER', 'ANNUAL_CHECKUP', 'PARASITE_TREATMENT', 'DENTAL_CLEANING', 'FOLLOW_UP', 'CUSTOM'
);
CREATE TYPE "CareReminderStatus" AS ENUM ('PENDING','SENT','RESPONDED','EXPIRED','CANCELLED');
CREATE TABLE "CareReminder" (
  id text PRIMARY KEY, "patientId" text NOT NULL, "organisationId" text NOT NULL,
  "reminderType" "CareReminderType" NOT NULL, "customMessage" text,
  "dueDate" timestamp(3) NOT NULL, status "CareReminderStatus" NOT NULL,
  "sentAt" timestamp(3), notes text, "createdBy" text
);
INSERT INTO "Patient" VALUES ('p','Milo'),('c','Léo'),('n','No'),('v','Revoked'),('q','Pending'),('f','Other');
INSERT INTO "ParentPatient" VALUES
('one','first','p','PRIMARY','ACTIVE','{}'),
('two','first','c','CO_PARENT','ACTIVE','{"medicalRecords":true}'),
('three','first','n','CO_PARENT','ACTIVE','{"medicalRecords":"true"}'),
('four','first','v','PRIMARY','REVOKED','{}'),
('five','first','q','PRIMARY','PENDING','{}'),
('six','second','f','PRIMARY','ACTIVE','{}');
INSERT INTO "CareReminder" VALUES
('00000000-0000-4000-8000-000000000002','c','east','CUSTOM','', '2024-02-29 00:00:00.123',
 'SENT','1969-12-31 23:59:59.999','staff text','sample'),
('00000000-0000-4000-8000-000000000001','p','west','ANNUAL_CHECKUP',NULL, '2024-02-29 00:00:00.123',
 'PENDING',NULL,'not public','sample');
INSERT INTO "CareReminder" (id,"patientId","organisationId","reminderType","dueDate",status)
 SELECT 'closed-' || value, 'p','east','CUSTOM','2020-01-01',value::"CareReminderStatus"
 FROM unnest(ARRAY['RESPONDED','EXPIRED','CANCELLED']) value;
INSERT INTO "CareReminder" (id,"patientId","organisationId","reminderType","dueDate",status)
 SELECT 'restricted-' || id,id,'east','CUSTOM','2020-01-01','PENDING'
 FROM "Patient" WHERE id IN ('n','v','q','f');
GRANT SELECT ON "ParentPatient","Patient","CareReminder" TO test_app;
