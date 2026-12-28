-- Minimal synthetic columns and constraints used by the mobile ratings queries.
CREATE TYPE "AuthProvider" AS ENUM ('cognito','firebase','supertokens');
CREATE TYPE "ParentPatientRole" AS ENUM ('PRIMARY','CO_PARENT');
CREATE TYPE "ParentPatientStatus" AS ENUM ('ACTIVE','PENDING','REVOKED');
CREATE TYPE "AppointmentStatus" AS ENUM ('REQUESTED','UPCOMING','CHECKED_IN','IN_PROGRESS','COMPLETED','CANCELLED','NO_SHOW');
CREATE TYPE "AuditEventType" AS ENUM ('PRACTITIONER_FEEDBACK_SUBMITTED','PRACTITIONER_FEEDBACK_UPDATED');
CREATE TYPE "AuditActorType" AS ENUM ('PARENT');
CREATE TYPE "AuditEntityType" AS ENUM ('APPOINTMENT');

CREATE TABLE "AuthUser"(
  id text PRIMARY KEY, "authProvider" "AuthProvider" NOT NULL, "providerUserId" text NOT NULL, "parentId" text
);
CREATE TABLE "Parent"(id text PRIMARY KEY, "firstName" text NOT NULL, "lastName" text);
CREATE TABLE "ParentPatient"(
  "parentId" text NOT NULL, "patientId" text NOT NULL, role "ParentPatientRole" NOT NULL,
  status "ParentPatientStatus" NOT NULL, permissions jsonb NOT NULL,
  UNIQUE ("parentId","patientId")
);
CREATE TABLE "Appointment"(
  id text PRIMARY KEY,"organisationId" text NOT NULL,"startTime" timestamp(3) NOT NULL,
  status "AppointmentStatus" NOT NULL, patient jsonb NOT NULL, lead jsonb
);
CREATE TABLE "Organization"(
  id text PRIMARY KEY, "fhirId" text, "averageRating" double precision NOT NULL DEFAULT 0,
  "ratingCount" integer NOT NULL DEFAULT 0, "updatedAt" timestamp(3) NOT NULL
);
CREATE TABLE "OrganisationRating"(
  id text PRIMARY KEY, "organizationId" text, "userId" text NOT NULL,
  "appointmentId" text, "practitionerId" text, "practitionerName" text,
  rating integer NOT NULL, review text DEFAULT '', "createdAt" timestamp(3) NOT NULL DEFAULT now(),
  "updatedAt" timestamp(3) NOT NULL, UNIQUE ("organizationId","userId"), UNIQUE ("appointmentId","userId")
);
CREATE TABLE "AuditTrail"(
  id text PRIMARY KEY,"organisationId" text NOT NULL,"patientId" text NOT NULL,
  "eventType" "AuditEventType" NOT NULL, "actorType" "AuditActorType",
  "actorId" text,"actorName" text,"entityType" "AuditEntityType","entityId" text,metadata jsonb,
  "occurredAt" timestamp(3) NOT NULL DEFAULT now(), "createdAt" timestamp(3) NOT NULL DEFAULT now(),
  "updatedAt" timestamp(3) NOT NULL
);

INSERT INTO "AuthUser" VALUES
 ('u','cognito','mobile','primary'), ('v','firebase','mobile','other'),
 ('c','cognito','family','coparent'), ('n','cognito','unlinked',NULL),
 ('d','cognito','ambiguous','primary'), ('e','cognito','ambiguous','other');
INSERT INTO "Parent" VALUES ('primary','First','Parent'), ('coparent','Second',NULL), ('other','Other',NULL);
INSERT INTO "ParentPatient" VALUES
 ('primary','pet','PRIMARY','ACTIVE','{"appointments":false}'),
 ('coparent','pet','CO_PARENT','ACTIVE','{"appointments":true}'),
 ('primary','inactive','PRIMARY','REVOKED','{"appointments":true}'),
 ('primary','pending','PRIMARY','PENDING','{"appointments":true}'),
 ('primary','restricted','CO_PARENT','ACTIVE','{"appointments":"true"}'),
 ('other','elsewhere','PRIMARY','ACTIVE','{}');
INSERT INTO "Appointment"
 SELECT id,'clinic', stamp::timestamp, stage::"AppointmentStatus",
        jsonb_build_object('id',patient,'parent',jsonb_build_object('id',owner)),
        jsonb_build_object('id',practitioner,'name','  Clinician  ')
 FROM (VALUES
   ('visit','2026-03-01','COMPLETED','pet','primary','practitioner'),
   ('next','2026-03-02','COMPLETED','pet','primary','practitioner'),
   ('future','2026-04-03','UPCOMING','pet','primary','practitioner'),
   ('unknown','2026-03-04','COMPLETED','pet','primary','undefined'),
   ('removed','2026-03-05','COMPLETED','inactive','primary','practitioner'),
   ('invitation','2026-03-06','COMPLETED','pending','primary','practitioner'),
   ('limited','2026-03-07','COMPLETED','restricted','primary','practitioner'),
   ('foreign','2026-03-08','COMPLETED','elsewhere','other','practitioner')
 ) AS seed(id, stamp, stage, patient, owner, practitioner);
INSERT INTO "Organization"(id,"fhirId","updatedAt") VALUES
 ('clinic','alias',now()), ('unrelated',NULL,now()), ('one','ambiguous',now()), ('two','ambiguous',now());
INSERT INTO "OrganisationRating"(id,"organizationId","userId",rating,review,"updatedAt") VALUES
 ('a','alias','other',4,'other',now()), ('u','unrelated','primary',1,'unrelated',now());

GRANT SELECT ON ALL TABLES IN SCHEMA public TO test_app;
GRANT UPDATE (id) ON "AuthUser" TO test_app;
GRANT UPDATE (lead) ON "Appointment" TO test_app;
GRANT UPDATE (status) ON "ParentPatient" TO test_app;
GRANT UPDATE ("averageRating","ratingCount","updatedAt") ON "Organization" TO test_app;
GRANT INSERT, UPDATE (rating, review, "updatedAt") ON "OrganisationRating" TO test_app;
GRANT INSERT ON "AuditTrail" TO test_app;
