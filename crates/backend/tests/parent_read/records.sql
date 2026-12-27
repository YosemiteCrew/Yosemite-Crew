CREATE TABLE "Parent" (
    id text PRIMARY KEY, "firstName" text NOT NULL, "lastName" text, email text NOT NULL,
    "birthDate" timestamp(3), "phoneNumber" text, timezone text, "profileImageUrl" text,
    "isProfileComplete" boolean NOT NULL DEFAULT false, alerts jsonb
);
CREATE TABLE "ParentAddress" (
    id text PRIMARY KEY, "parentId" text UNIQUE NOT NULL REFERENCES "Parent"(id),
    "addressLine" text, country text, city text, state text, "postalCode" text,
    latitude double precision, longitude double precision
);
CREATE TABLE "AuthUser" ("providerUserId" text NOT NULL, "parentId" text);
CREATE TABLE "ParentPatient" (
    "parentId" text NOT NULL, "patientId" text NOT NULL, status text NOT NULL,
    UNIQUE ("parentId", "patientId")
);
CREATE TABLE "PatientOrganisation" (
    "patientId" text NOT NULL, "organisationId" text NOT NULL, status text NOT NULL
);
INSERT INTO "Parent" VALUES
    ('one', 'Ari_', 'Lane', 'ari@example.invalid', '1969-12-31 23:59:59.999',
     '000', 'Pacific/Auckland', 'urn:fixture:image', true,
     '[{"title":"Example","severity":"high"}]'),
    ('two', 'Aria', 'Lee%', 'plus\literal@example.invalid', NULL, NULL, NULL, NULL, false, NULL),
    ('three', 'Ari_', 'Lane', 'ari@example.invalid', NULL, NULL, NULL, NULL, false, NULL),
    ('four', 'Ari_', 'Lane', 'ari@example.invalid', NULL, NULL, NULL, NULL, false, NULL),
    ('five', 'Ari_', 'Lane', 'ari@example.invalid', NULL, NULL, NULL, NULL, false, NULL),
    ('bad', 'Invalid', NULL, 'bad@example.invalid', NULL, NULL, NULL, NULL, false, '[null]'),
    ('ancient', 'Older', NULL, 'older@example.invalid', '10000-01-02', NULL, NULL, NULL, false, NULL);
INSERT INTO "ParentAddress" VALUES
    ('a', 'one', 'Apartment', NULL, 'Å', '', NULL, 0, -73.625),
    ('b', 'two', NULL, NULL, NULL, NULL, NULL, 0, NULL);
INSERT INTO "AuthUser" VALUES
    ('owner', 'one'), ('alias', 'one'), ('alias', 'one'), ('empty', NULL),
    ('multiple', 'one'), ('multiple', 'two'), ('mixed', NULL), ('mixed', 'one'),
    ('bad-owner', 'bad'), ('earlier', 'ancient');
INSERT INTO "ParentPatient" VALUES
    ('one', 'p1', 'ACTIVE'), ('one', 'p2', 'ACTIVE'), ('two', 'p2', 'ACTIVE'),
    ('three', 'p3', 'ACTIVE'), ('four', 'p1', 'REVOKED'),
    ('five', 'p4', 'ACTIVE'), ('five', 'p1', 'REVOKED'), ('bad', 'p5', 'ACTIVE');
INSERT INTO "PatientOrganisation" VALUES
    ('p1', 'north', 'ACTIVE'), ('p2', 'north', 'ACTIVE'), ('p3', 'south', 'ACTIVE'),
    ('p4', 'north', 'INACTIVE'), ('p4', 'south', 'ACTIVE'), ('p5', 'other', 'ACTIVE');
GRANT SELECT ON "Parent", "ParentAddress", "AuthUser", "ParentPatient", "PatientOrganisation" TO test_app;
