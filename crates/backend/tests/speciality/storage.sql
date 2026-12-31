-- Isolated projection. isActive and its index reflect the current Prisma model.
CREATE TABLE "UserOrganization" (
    "id" TEXT NOT NULL,
    "fhirId" TEXT,
    "practitionerReference" TEXT NOT NULL,
    "organizationReference" TEXT NOT NULL,
    "roleCode" TEXT NOT NULL,
    "roleDisplay" TEXT,
    "active" BOOLEAN NOT NULL DEFAULT true,
    "extraPermissions" TEXT[],
    "revokedPermissions" TEXT[],
    "effectivePermissions" TEXT[],
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" TIMESTAMP(3) NOT NULL,

    CONSTRAINT "UserOrganization_pkey" PRIMARY KEY ("id")
);
CREATE TABLE "Speciality" (
    "id" TEXT NOT NULL,
    "fhirId" TEXT,
    "organisationId" TEXT NOT NULL,
    "departmentMasterId" TEXT,
    "name" TEXT NOT NULL,
    "description" TEXT,
    "headUserId" TEXT,
    "headName" TEXT,
    "headProfilePicUrl" TEXT,
    "services" TEXT[],
    "memberUserIds" TEXT[],
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" TIMESTAMP(3) NOT NULL,

    CONSTRAINT "Speciality_pkey" PRIMARY KEY ("id")
);
CREATE UNIQUE INDEX "unique_user_org_role" ON "UserOrganization"("practitionerReference", "organizationReference", "roleCode");
ALTER TABLE "Speciality" ADD COLUMN "isActive" boolean NOT NULL DEFAULT true;
CREATE INDEX ON "Speciality"("organisationId");
CREATE INDEX ON "Speciality"("organisationId","isActive");
CREATE TABLE "OrganisationRoom"(id text PRIMARY KEY,"organisationId" text NOT NULL);
CREATE TABLE "OrganisationRoomSpeciality" (
  "id" TEXT NOT NULL,
  "organisationId" TEXT NOT NULL,
  "roomId" TEXT NOT NULL,
  "specialityId" TEXT NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL,

  CONSTRAINT "OrganisationRoomSpeciality_pkey" PRIMARY KEY ("id")
);
CREATE UNIQUE INDEX "OrganisationRoomSpeciality_roomId_specialityId_key"
  ON "OrganisationRoomSpeciality"("roomId", "specialityId");
CREATE INDEX "OrganisationRoomSpeciality_organisationId_idx"
  ON "OrganisationRoomSpeciality"("organisationId");
CREATE INDEX "OrganisationRoomSpeciality_roomId_idx"
  ON "OrganisationRoomSpeciality"("roomId");
CREATE INDEX "OrganisationRoomSpeciality_specialityId_idx"
  ON "OrganisationRoomSpeciality"("specialityId");
ALTER TABLE "OrganisationRoomSpeciality"
ADD CONSTRAINT "OrganisationRoomSpeciality_roomId_fkey"
FOREIGN KEY ("roomId") REFERENCES "OrganisationRoom"("id")
ON DELETE CASCADE ON UPDATE CASCADE;
ALTER TABLE "OrganisationRoomSpeciality"
ADD CONSTRAINT "OrganisationRoomSpeciality_specialityId_fkey"
FOREIGN KEY ("specialityId") REFERENCES "Speciality"("id")
ON DELETE CASCADE ON UPDATE CASCADE;
GRANT SELECT,INSERT,UPDATE,DELETE ON "Speciality","OrganisationRoomSpeciality","OrganisationRoom","UserOrganization" TO test_app;
INSERT INTO "UserOrganization"(id,"practitionerReference","organizationReference","roleCode",active,"updatedAt") VALUES
 ('1','h','a','staff',true,now()),('2','x','Organization/a','staff',true,now()),('3','new','a','staff',true,now()),
 ('4','away','b','staff',true,now()),('5','off','a','staff',false,now());
INSERT INTO "OrganisationRoom" VALUES ('r','a'),('b','b');

-- Test-only failure injection. Disabled unless this connection requests a fault.
CREATE FUNCTION corrupt_returning() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  CASE current_setting('fixture.write_fault',true)
    WHEN 'malformed' THEN NEW.services := ARRAY[NULL]::text[];
    WHEN 'misrouted' THEN NEW."organisationId" := 'b';
    ELSE NULL;
  END CASE;
  RETURN NEW;
END
$$;
CREATE TRIGGER bad_return BEFORE INSERT OR UPDATE ON "Speciality"
FOR EACH ROW EXECUTE FUNCTION corrupt_returning();

CREATE FUNCTION reject_commit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF current_setting('fixture.write_fault',true) = 'deferred' THEN
    RAISE EXCEPTION 'fixture commit rejected' USING ERRCODE='23514';
  END IF;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER deferred_error AFTER INSERT OR UPDATE OR DELETE ON "Speciality"
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION reject_commit();
