CREATE TABLE "ProductItem"(
  "specialityId" text, "organisationId" text NOT NULL, kind text NOT NULL,
  "isActive" boolean NOT NULL, name text NOT NULL, code text, description text
);
GRANT SELECT ON "ProductItem" TO test_app;

INSERT INTO "Speciality" (id,name,"organisationId","isActive","headUserId","headName","memberUserIds","createdAt","updatedAt")
VALUES
('z','Zulu','a',true,'h','TÍM',ARRAY['x','x'],'1970-01-01','1970-01-01 00:00:00.123'),
('a','alpha','a',true,NULL,NULL,ARRAY[]::text[],'1970-01-01','1970-01-01 00:00:00.123'),
('b','Beta','a',false,NULL,NULL,ARRAY[]::text[],'1970-01-01','1970-01-01 00:00:00.123'),
('x','Foreign','b',true,NULL,NULL,ARRAY[]::text[],'1970-01-01','1970-01-01 00:00:00.123');

INSERT INTO "ProductItem" VALUES
('z','a','PACKAGE',true,'Wrap','D6',NULL),
('z','a','CONSULTATION',true,'Exam',NULL,'Urgent'),
('z','a','LAB_TEST',false,'Retired',NULL,NULL),
('z','b','PACKAGE',true,'Foreign',NULL,NULL),
('b','a','PACKAGE',false,'Winter',NULL,'Snow'),
('b','a','PROCEDURE',true,'Alpha',NULL,NULL),
('a','a','INVENTORY_ITEM',true,'Shelf',NULL,NULL),
(NULL,'a','LAB_TEST',true,'Lost',NULL,NULL);
