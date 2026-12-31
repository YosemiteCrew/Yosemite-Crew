-- Synthetic projection for the room service. Unrelated user attributes omitted.
CREATE TYPE "RoomOccupancyStatus" AS ENUM ('VACANT','OCCUPIED');
CREATE TYPE "RoomAvailabilityMode" AS ENUM ('WORKING_HOURS','ALL_DAY','CUSTOM');
ALTER TABLE "OrganisationRoom"
 ADD name text NOT NULL, ADD code text NOT NULL, ADD description text,
 ADD "occupancyStatus" "RoomOccupancyStatus" NOT NULL DEFAULT 'VACANT',
 ADD "availableNow" boolean NOT NULL DEFAULT true,
 ADD "availabilityMode" "RoomAvailabilityMode" NOT NULL DEFAULT 'ALL_DAY',
 ADD "availabilityDays" text[] NOT NULL DEFAULT '{}',
 ADD "availabilityStartTime" text, ADD "availabilityEndTime" text,
 ADD capabilities text[] NOT NULL DEFAULT '{}', ADD "isActive" boolean NOT NULL DEFAULT true,
 ADD "createdAt" timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
 ADD "updatedAt" timestamp(3) NOT NULL, ADD UNIQUE ("organisationId",code);
CREATE TABLE "Speciality"(id text PRIMARY KEY,"organisationId" text NOT NULL,name text NOT NULL);
CREATE TABLE "User"("userId" text UNIQUE NOT NULL,"firstName" text,"lastName" text,id text PRIMARY KEY);
CREATE TABLE "UserOrganization"("practitionerReference" text NOT NULL,"organizationReference" text NOT NULL, active boolean NOT NULL,id text PRIMARY KEY,"roleCode" text NOT NULL, UNIQUE("practitionerReference","organizationReference","roleCode"));
ALTER TABLE "UserOrganization"
 ADD "extraPermissions" text[], ADD "revokedPermissions" text[],
 ADD "effectivePermissions" text[], ADD "updatedAt" timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP;
-- Store room assignments as proper mapping rows.
CREATE TABLE "OrganisationRoomSpeciality" (
  "id" TEXT NOT NULL,
  "organisationId" TEXT NOT NULL,
  "roomId" TEXT NOT NULL,
  "specialityId" TEXT NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL,

  CONSTRAINT "OrganisationRoomSpeciality_pkey" PRIMARY KEY ("id")
);

CREATE TABLE "OrganisationRoomStaff" (
  "id" TEXT NOT NULL,
  "organisationId" TEXT NOT NULL,
  "roomId" TEXT NOT NULL,
  "staffUserId" TEXT NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL,

  CONSTRAINT "OrganisationRoomStaff_pkey" PRIMARY KEY ("id")
);

CREATE UNIQUE INDEX "OrganisationRoomSpeciality_roomId_specialityId_key"
  ON "OrganisationRoomSpeciality"("roomId", "specialityId");
CREATE INDEX "OrganisationRoomSpeciality_organisationId_idx"
  ON "OrganisationRoomSpeciality"("organisationId");
CREATE INDEX "OrganisationRoomSpeciality_roomId_idx"
  ON "OrganisationRoomSpeciality"("roomId");
CREATE INDEX "OrganisationRoomSpeciality_specialityId_idx"
  ON "OrganisationRoomSpeciality"("specialityId");

CREATE UNIQUE INDEX "OrganisationRoomStaff_roomId_staffUserId_key"
  ON "OrganisationRoomStaff"("roomId", "staffUserId");
CREATE INDEX "OrganisationRoomStaff_organisationId_idx"
  ON "OrganisationRoomStaff"("organisationId");
CREATE INDEX "OrganisationRoomStaff_roomId_idx"
  ON "OrganisationRoomStaff"("roomId");
CREATE INDEX "OrganisationRoomStaff_staffUserId_idx"
  ON "OrganisationRoomStaff"("staffUserId");

ALTER TABLE "OrganisationRoomSpeciality"
ADD CONSTRAINT "OrganisationRoomSpeciality_roomId_fkey"
FOREIGN KEY ("roomId") REFERENCES "OrganisationRoom"("id")
ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "OrganisationRoomSpeciality"
ADD CONSTRAINT "OrganisationRoomSpeciality_specialityId_fkey"
FOREIGN KEY ("specialityId") REFERENCES "Speciality"("id")
ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "OrganisationRoomStaff"
ADD CONSTRAINT "OrganisationRoomStaff_roomId_fkey"
FOREIGN KEY ("roomId") REFERENCES "OrganisationRoom"("id")
ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "OrganisationRoomStaff"
ADD CONSTRAINT "OrganisationRoomStaff_staffUserId_fkey"
FOREIGN KEY ("staffUserId") REFERENCES "User"("userId")
ON DELETE CASCADE ON UPDATE CASCADE;
GRANT SELECT, UPDATE ON "Speciality","User","UserOrganization" TO test_app;
GRANT INSERT ON "Speciality","User","UserOrganization" TO test_app;
GRANT SELECT,INSERT,UPDATE,DELETE ON "OrganisationRoomStaff","OrganisationRoomSpeciality" TO test_app;
