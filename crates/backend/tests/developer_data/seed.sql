-- Project the current selected fields onto the initial synthetic schema.
ALTER TABLE "Appointment" RENAME COLUMN companion TO patient;
CREATE TYPE "AppointmentKind" AS ENUM ('OUTPATIENT','INPATIENT');
ALTER TABLE "Appointment" ADD "appointmentKind" "AppointmentKind" NOT NULL DEFAULT 'OUTPATIENT',
    ADD "caseId" text, ADD "encounterId" text;
INSERT INTO "Organization"(id,name,type,"taxId","phoneNo","updatedAt") VALUES
 ('a','Zulu','HOSPITAL','excluded','excluded',now()),
 ('b','Alpha','GROOMER','excluded','excluded',now()),
 ('c','Hidden','BREEDER','excluded','excluded',now());
INSERT INTO "UserOrganization"(id,"practitionerReference","organizationReference","roleCode","roleDisplay",active,"updatedAt") VALUES
 ('1','owner','Organization/a','vet',NULL,true,now()),
 ('2','owner','b','admin','Administrator',true,now()),
 ('3','owner','c','old',NULL,false,now()),
 ('4','other','c','new',NULL,true,now()),
 ('5','owner','missing','missing',NULL,true,now());
INSERT INTO "Appointment"(id,"organisationId",patient,lead,room,"appointmentType","appointmentKind",
 "appointmentDate","startTime","endTime","timeSlot","durationMinutes",status,"isEmergency",concern,
 "caseId","encounterId","createdAt","updatedAt",attachments)
SELECT '00000000-0000-4000-a000-00000000000'||n,org,jsonb_build_object('id',n),
 CASE WHEN n=1 THEN '{"name":"Vét"}'::jsonb END,'{"id":"room"}','["visit"]',
 (CASE WHEN n=1 THEN 'INPATIENT' ELSE 'OUTPATIENT' END)::"AppointmentKind",
 t,t,t+interval '15 minutes','slot',15,s::"AppointmentStatus",n=1,
 CASE WHEN n=1 THEN 'urgent' END,'case','encounter','1969-12-31 23:59:59.999',t,'["excluded"]'
FROM (VALUES (3,'a',timestamp '2025-01-02 00:00:00.123','COMPLETED'),
 (2,'a','2025-01-01 00:00','UPCOMING'),(1,'a','2025-01-01 00:00','UPCOMING'),
 (4,'b','2025-01-01 00:00','CANCELLED'),(5,'a','1969-12-31 23:59:59.999','NO_SHOW')) f(n,org,t,s);
